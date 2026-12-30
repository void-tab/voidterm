//! Audio files and playback.
//!
//! Metadata comes from `ffprobe` and sound is played by `ffplay` on PATH. The player keeps
//! the current position from a monotonic clock anchored when the process started, and
//! pause/seek/volume changes restart the process at that position.

use std::io::Read;
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::thread::{self, JoinHandle};
use std::time::Instant;

/// What `ffprobe` knows about an audio file.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct AudioMeta {
    pub duration: f64,
    pub title: Option<String>,
    pub artist: Option<String>,
    pub album: Option<String>,
    pub codec: Option<String>,
    pub sample_rate: Option<u32>,
    pub channels: Option<u32>,
    pub bit_rate: Option<u32>,
}

impl AudioMeta {
    /// A compact description of the stream: codec, sample rate, channels and bitrate.
    pub(crate) fn summary(&self) -> String {
        let mut parts = Vec::new();
        if let Some(codec) = &self.codec {
            parts.push(codec.to_ascii_uppercase());
        }
        if let Some(rate) = self.sample_rate {
            let khz = rate as f64 / 1000.0;
            if (khz - khz.round()).abs() < 0.05 {
                parts.push(format!("{khz:.0} kHz"));
            } else {
                parts.push(format!("{khz:.1} kHz"));
            }
        }
        if let Some(channels) = self.channels {
            parts.push(match channels {
                1 => "Mono".to_owned(),
                2 => "Stereo".to_owned(),
                other => format!("{other} channels"),
            });
        }
        if let Some(bit_rate) = self.bit_rate
            && bit_rate > 0
        {
            parts.push(format!("{} kbps", bit_rate / 1000));
        }
        if parts.is_empty() {
            "Audio file".to_owned()
        } else {
            parts.join(" · ")
        }
    }

    /// Title/artist/album text, when the file has tags.
    pub(crate) fn byline(&self) -> Option<String> {
        match (&self.artist, &self.album) {
            (Some(artist), Some(album)) => Some(format!("{artist} — {album}")),
            (Some(artist), None) => Some(artist.clone()),
            (None, Some(album)) => Some(album.clone()),
            (None, None) => None,
        }
    }
}

/// Probe an audio file's first audio stream and format duration.
pub(crate) fn probe(path: &Path) -> Result<AudioMeta, String> {
    let output = Command::new("ffprobe")
        .args([
            "-v",
            "error",
            "-select_streams",
            "a:0",
            "-show_entries",
            "format=duration,bit_rate:format_tags=title,artist,album:stream=codec_name,sample_rate,channels,duration",
            "-of",
            "json",
        ])
        .arg(path)
        .output()
        .map_err(|error| command_error("ffprobe", error))?;
    if !output.status.success() {
        return Err(format!(
            "Could not read {}: {}",
            path.display(),
            stderr_summary(&output.stderr)
        ));
    }
    parse_probe(&String::from_utf8_lossy(&output.stdout))
}

/// Parse the JSON `ffprobe` prints for an audio file.
pub(crate) fn parse_probe(json: &str) -> Result<AudioMeta, String> {
    let value: serde_json::Value =
        serde_json::from_str(json).map_err(|error| format!("Invalid audio metadata: {error}"))?;
    let stream = value
        .get("streams")
        .and_then(|streams| streams.get(0))
        .filter(|stream| stream.is_object())
        .ok_or_else(|| "The file has no audio stream".to_owned())?;
    let format = value.get("format").filter(|format| format.is_object());
    let duration = format
        .and_then(|format| format.get("duration"))
        .and_then(number)
        .or_else(|| stream.get("duration").and_then(number))
        .unwrap_or(0.0);
    let stream_keys = stream.as_object();
    let tag = |name: &str| {
        format
            .and_then(|format| format.get("tags"))
            .and_then(serde_json::Value::as_object)
            .and_then(|tags| {
                tags.iter()
                    .find(|(key, _)| key.eq_ignore_ascii_case(name))
                    .and_then(|(_, value)| value.as_str())
            })
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(str::to_owned)
    };
    let codec = stream_keys
        .and_then(|stream| stream.get("codec_name"))
        .and_then(serde_json::Value::as_str)
        .map(str::to_owned);
    let sample_rate = stream_keys
        .and_then(|stream| stream.get("sample_rate"))
        .and_then(|value| integer_or_text(value).map(|value| value as u32));
    let channels = stream_keys
        .and_then(|stream| stream.get("channels"))
        .and_then(|value| integer_or_text(value).map(|value| value as u32));
    let bit_rate = format
        .and_then(|format| format.get("bit_rate"))
        .and_then(|value| integer_or_text(value).map(|value| value as u32));
    Ok(AudioMeta {
        duration: if duration.is_finite() {
            duration.max(0.0)
        } else {
            0.0
        },
        title: tag("title"),
        artist: tag("artist"),
        album: tag("album"),
        codec,
        sample_rate,
        channels,
        bit_rate,
    })
}

fn number(value: &serde_json::Value) -> Option<f64> {
    value
        .as_str()
        .and_then(|text| text.parse::<f64>().ok())
        .or_else(|| value.as_f64())
}

fn integer_or_text(value: &serde_json::Value) -> Option<u64> {
    value
        .as_u64()
        .or_else(|| value.as_str().and_then(|text| text.parse::<u64>().ok()))
}

/// What polling the playing process found.
#[derive(Debug, PartialEq)]
pub(crate) enum PlaybackStatus {
    Playing,
    Ended,
    Failed(String),
}

/// A running `ffplay` audio process and its position clock.
pub(crate) struct Playback {
    child: Child,
    stderr: Option<JoinHandle<String>>,
    started: Instant,
    offset: f64,
}

impl Playback {
    /// Start playing `path` from `from` seconds at `volume` percent.
    pub(crate) fn start(path: &Path, from: f64, volume: f32) -> Result<Self, String> {
        let from = if from.is_finite() { from.max(0.0) } else { 0.0 };
        let mut command = Command::new("ffplay");
        command
            .args([
                "-hide_banner",
                "-loglevel",
                "error",
                "-nodisp",
                "-autoexit",
                "-vn",
                "-ss",
                &format!("{from:.3}"),
                "-volume",
                &format!("{}", volume.clamp(0.0, 100.0).round() as u8),
                "-i",
            ])
            .arg(path)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::piped());
        // Tests have no audio session to play into, and must not make noise on the
        // developer's machine; SDL's dummy driver exercises the whole process path.
        #[cfg(test)]
        command.env("SDL_AUDIODRIVER", "dummy");
        let mut child = command
            .spawn()
            .map_err(|error| command_error("ffplay", error))?;
        let stderr = child.stderr.take().map(|mut stderr| {
            thread::Builder::new()
                .name("media-audio-stderr".to_owned())
                .spawn(move || {
                    let mut text = String::new();
                    let _ = stderr.read_to_string(&mut text);
                    text
                })
                .ok()
        });
        Ok(Self {
            child,
            stderr: stderr.flatten(),
            started: Instant::now(),
            offset: from,
        })
    }

    /// Seconds played since playback began.
    pub(crate) fn position(&self) -> f64 {
        self.offset + self.started.elapsed().as_secs_f64()
    }

    /// Check whether the process is still running, finished or failed.
    pub(crate) fn poll(&mut self) -> PlaybackStatus {
        match self.child.try_wait() {
            Ok(Some(status)) => {
                let stderr = self
                    .stderr
                    .take()
                    .and_then(|handle| handle.join().ok())
                    .unwrap_or_default();
                if status.success() {
                    PlaybackStatus::Ended
                } else {
                    let message = stderr
                        .lines()
                        .map(str::trim)
                        .find(|line| !line.is_empty())
                        .map(str::to_owned)
                        .unwrap_or_else(|| format!("Audio playback failed ({status})"));
                    PlaybackStatus::Failed(message)
                }
            }
            Ok(None) => PlaybackStatus::Playing,
            Err(error) => {
                PlaybackStatus::Failed(format!("Could not check audio playback: {error}"))
            }
        }
    }
}

impl Drop for Playback {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        if let Some(handle) = self.stderr.take() {
            let _ = handle.join();
        }
    }
}

fn command_error(tool: &str, error: std::io::Error) -> String {
    if error.kind() == std::io::ErrorKind::NotFound {
        format!("Audio playback needs {tool} on PATH (install ffmpeg)")
    } else {
        format!("Could not run {tool}: {error}")
    }
}

fn stderr_summary(stderr: &[u8]) -> String {
    let text = String::from_utf8_lossy(stderr);
    text.lines()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .unwrap_or("ffprobe failed without a message")
        .to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::path::PathBuf;
    use std::time::Duration;

    #[test]
    fn audio_probe_json_reads_tags_stream_info_and_duration() {
        let meta = parse_probe(
            r#"{
                "streams": [{
                    "codec_name": "flac",
                    "sample_rate": "48000",
                    "channels": 2,
                    "duration": "2.5"
                }],
                "format": {
                    "duration": "180.250000",
                    "bit_rate": "1411200",
                    "tags": {"TITLE": "  Song  ", "ARTIST": "Band", "album": "Record"}
                }
            }"#,
        )
        .expect("metadata");
        assert_eq!(meta.duration, 180.25);
        assert_eq!(meta.title.as_deref(), Some("Song"));
        assert_eq!(meta.artist.as_deref(), Some("Band"));
        assert_eq!(meta.album.as_deref(), Some("Record"));
        assert_eq!(meta.codec.as_deref(), Some("flac"));
        assert_eq!(meta.sample_rate, Some(48000));
        assert_eq!(meta.channels, Some(2));
        assert_eq!(meta.bit_rate, Some(1_411_200));
        assert_eq!(meta.summary(), "FLAC · 48 kHz · Stereo · 1411 kbps");
        assert_eq!(meta.byline().as_deref(), Some("Band — Record"));
    }

    #[test]
    fn missing_audio_streams_are_errors() {
        assert!(parse_probe(r#"{"streams":[],"format":{}}"#).is_err());
        let meta = parse_probe(r#"{"streams":[{"codec_name":"mp3"}],"format":{}}"#)
            .expect("format fallback");
        assert_eq!(meta.duration, 0.0);
    }

    #[test]
    fn ffplay_plays_a_generated_tone_to_its_end() {
        if Command::new("ffplay").arg("-version").output().is_err() {
            eprintln!("ffplay is not installed; skipping the playback test");
            return;
        }
        let directory = tempfile::tempdir().expect("temp dir");
        let path: PathBuf = directory.path().join("tone.wav");
        let status = Command::new("ffmpeg")
            .args([
                "-v",
                "error",
                "-f",
                "lavfi",
                "-i",
                "sine=frequency=440:duration=0.4",
                "-y",
            ])
            .arg(&path)
            .status()
            .expect("run ffmpeg");
        if !status.success() {
            eprintln!("ffmpeg could not generate the tone; skipping the playback test");
            return;
        }
        let meta = probe(&path).expect("probe tone");
        assert!(meta.duration > 0.3, "duration {}", meta.duration);
        let mut playback = Playback::start(&path, 0.0, 50.0).expect("start playback");
        thread::sleep(Duration::from_millis(120));
        assert!(playback.position() > 0.05, "{}", playback.position());
        let mut ended = false;
        for _ in 0..200 {
            match playback.poll() {
                PlaybackStatus::Playing => thread::sleep(Duration::from_millis(10)),
                PlaybackStatus::Ended => {
                    ended = true;
                    break;
                }
                PlaybackStatus::Failed(error) => panic!("audio playback failed: {error}"),
            }
        }
        assert!(ended, "the tone did not finish");
        let _ = fs::remove_file(path);
    }
}
