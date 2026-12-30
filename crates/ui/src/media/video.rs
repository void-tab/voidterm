//! Video files: metadata, playback frames, frame export and clip export.
//!
//! Decoding is delegated to the `ffmpeg` and `ffprobe` tools on PATH. Video playback is
//! a stream of raw frames decoded on a worker thread at a pane-sized resolution and
//! uploaded as GPUI textures; the audio stream, when there is one, is played by the
//! sibling audio module.

use std::fs::{self, OpenOptions};
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{Receiver, SyncSender, TryRecvError, sync_channel};
use std::sync::{Arc, LazyLock, Mutex};
use std::thread;

use gpui_kit::RenderImage;
use image::RgbaImage;

/// Largest decoded frame dimensions used for playback.
const MAX_FRAME_WIDTH: u32 = 1280;
const MAX_FRAME_HEIGHT: u32 = 720;
/// Playback frames per second are capped here: above this the files are mostly noise to
/// the eye, and every frame is another full-size allocation.
const MAX_FPS: f64 = 30.0;
const DEFAULT_FPS: f64 = 30.0;
/// How many frames the decoder may run ahead of the UI.
const FRAME_BUFFER: usize = 3;
/// Shortest clip the editor exports.
const MIN_CLIP_SECONDS: f64 = 0.05;

/// What probe knows about a video.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct VideoMeta {
    pub width: u32,
    pub height: u32,
    pub duration: f64,
    pub fps: f64,
    /// Whether the file has an audio stream to play alongside the frames.
    pub has_audio: bool,
}

impl VideoMeta {
    /// The resolution playback frames are decoded at.
    pub(crate) fn frame_size(&self) -> (u32, u32) {
        scaled_dimensions(self.width, self.height, MAX_FRAME_WIDTH, MAX_FRAME_HEIGHT)
    }

    /// The output frame rate of the playback stream.
    pub(crate) fn stream_fps(&self) -> f64 {
        if self.fps.is_finite() && self.fps > 0.0 {
            self.fps.min(MAX_FPS)
        } else {
            DEFAULT_FPS
        }
    }
}

/// One decoded playback frame, already in the BGRA order GPUI uploads.
pub(crate) struct DecodedFrame {
    pub index: u64,
    pub pixels: Vec<u8>,
}

/// A running `ffmpeg` decoder and its frame channel.
pub(crate) struct FrameStream {
    pub width: u32,
    pub height: u32,
    pub fps: f64,
    pub start_time: f64,
    receiver: Receiver<DecodedFrame>,
    child: Arc<Mutex<Option<Child>>>,
}

impl FrameStream {
    /// Start decoding `path` from `start` seconds.
    pub(crate) fn start(path: &Path, start: f64, meta: &VideoMeta) -> Result<Self, String> {
        let (width, height) = meta.frame_size();
        let fps = meta.stream_fps();
        let start = start.max(0.0);
        let mut command = Command::new("ffmpeg");
        command
            .args([
                "-v",
                "error",
                "-nostdin",
                "-ss",
                &format!("{start:.3}"),
                "-i",
            ])
            .arg(path)
            .args([
                "-vf",
                &format!("fps={fps},scale={width}:{height}:flags=bilinear"),
                "-an",
                "-sn",
                "-dn",
                "-f",
                "rawvideo",
                "-pix_fmt",
                "rgba",
                "pipe:1",
            ])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        let mut child = command
            .spawn()
            .map_err(|error| command_error("ffmpeg", error))?;
        let Some(mut stdout) = child.stdout.take() else {
            let _ = child.kill();
            return Err("Could not read frames from ffmpeg".to_owned());
        };
        let child = Arc::new(Mutex::new(Some(child)));
        let (sender, receiver) = sync_channel::<DecodedFrame>(FRAME_BUFFER);
        let frame_len = width as usize * height as usize * 4;
        thread::Builder::new()
            .name("media-video-decode".to_owned())
            .spawn(move || decoder_thread(&mut stdout, sender, frame_len))
            .map_err(|error| format!("Could not start the video decoder: {error}"))?;
        Ok(Self {
            width,
            height,
            fps,
            start_time: start,
            receiver,
            child,
        })
    }

    /// Take up to `limit` queued frames and say whether the decoder has ended.
    pub(crate) fn drain(&self, limit: usize) -> (Vec<DecodedFrame>, bool) {
        let mut frames = Vec::new();
        for _ in 0..limit {
            match self.receiver.try_recv() {
                Ok(frame) => frames.push(frame),
                Err(TryRecvError::Empty) => return (frames, false),
                Err(TryRecvError::Disconnected) => return (frames, true),
            }
        }
        (frames, false)
    }
}

impl Drop for FrameStream {
    fn drop(&mut self) {
        if let Ok(mut child) = self.child.lock()
            && let Some(mut child) = child.take()
        {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

fn decoder_thread(stdout: &mut impl Read, sender: SyncSender<DecodedFrame>, frame_len: usize) {
    let mut index = 0u64;
    loop {
        let mut pixels = vec![0u8; frame_len];
        if stdout.read_exact(&mut pixels).is_err() {
            break;
        }
        swap_red_blue(&mut pixels);
        if sender.send(DecodedFrame { index, pixels }).is_err() {
            break;
        }
        index += 1;
    }
}

/// Ask `ffprobe` for the first video stream's size, frame rate and duration, and whether
/// any audio stream is present.
pub(crate) fn probe(path: &Path) -> Result<VideoMeta, String> {
    let output = Command::new("ffprobe")
        .args([
            "-v",
            "error",
            "-show_entries",
            "stream=codec_type,width,height,avg_frame_rate,r_frame_rate,duration:format=duration",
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

/// Parse the JSON `ffprobe` prints.
pub(crate) fn parse_probe(json: &str) -> Result<VideoMeta, String> {
    let value: serde_json::Value =
        serde_json::from_str(json).map_err(|error| format!("Invalid video metadata: {error}"))?;
    let streams = value
        .get("streams")
        .and_then(|streams| streams.as_array())
        .ok_or_else(|| "The file has no video stream".to_owned())?;
    let stream = streams
        .iter()
        .find(|stream| stream.get("codec_type").and_then(|kind| kind.as_str()) == Some("video"))
        .or_else(|| streams.first())
        .ok_or_else(|| "The file has no video stream".to_owned())?;
    let has_audio = streams
        .iter()
        .any(|stream| stream.get("codec_type").and_then(|kind| kind.as_str()) == Some("audio"));
    let width = stream
        .get("width")
        .and_then(|value| value.as_u64())
        .and_then(|value| u32::try_from(value).ok())
        .filter(|value| *value > 0)
        .ok_or_else(|| "The video stream has no width".to_owned())?;
    let height = stream
        .get("height")
        .and_then(|value| value.as_u64())
        .and_then(|value| u32::try_from(value).ok())
        .filter(|value| *value > 0)
        .ok_or_else(|| "The video stream has no height".to_owned())?;
    let format_duration = value
        .get("format")
        .and_then(|format| format.get("duration"))
        .and_then(number);
    let stream_duration = stream.get("duration").and_then(number);
    let duration = format_duration.or(stream_duration).unwrap_or(0.0).max(0.0);
    let fps = stream
        .get("avg_frame_rate")
        .and_then(|value| value.as_str())
        .and_then(parse_frame_rate)
        .or_else(|| {
            stream
                .get("r_frame_rate")
                .and_then(|value| value.as_str())
                .and_then(parse_frame_rate)
        })
        .unwrap_or(DEFAULT_FPS);
    Ok(VideoMeta {
        width,
        height,
        duration,
        fps,
        has_audio,
    })
}

fn number(value: &serde_json::Value) -> Option<f64> {
    value
        .as_str()
        .and_then(|text| text.parse::<f64>().ok())
        .or_else(|| value.as_f64())
}

fn parse_frame_rate(text: &str) -> Option<f64> {
    let (numerator, denominator) = text.split_once('/')?;
    let numerator = numerator.parse::<f64>().ok()?;
    let denominator = denominator.parse::<f64>().ok()?;
    (denominator > 0.0 && numerator > 0.0 && numerator.is_finite() && denominator.is_finite())
        .then_some(numerator / denominator)
}

/// Decode one frame, scaled for display, in BGRA order.
pub(crate) fn extract_frame(
    path: &Path,
    time: f64,
    meta: &VideoMeta,
) -> Result<Arc<RenderImage>, String> {
    let (width, height) = meta.frame_size();
    let output = Command::new("ffmpeg")
        .args([
            "-v",
            "error",
            "-nostdin",
            "-ss",
            &format!("{:.3}", time.max(0.0)),
            "-i",
        ])
        .arg(path)
        .args([
            "-frames:v",
            "1",
            "-an",
            "-vf",
            &format!("scale={width}:{height}:flags=bilinear"),
            "-f",
            "rawvideo",
            "-pix_fmt",
            "rgba",
            "pipe:1",
        ])
        .output()
        .map_err(|error| command_error("ffmpeg", error))?;
    if !output.status.success() {
        return Err(format!(
            "Could not decode the video frame: {}",
            stderr_summary(&output.stderr)
        ));
    }
    let expected = width as usize * height as usize * 4;
    if output.stdout.len() != expected {
        return Err(format!(
            "ffmpeg returned {} bytes for a frame, expected {expected}",
            output.stdout.len()
        ));
    }
    let mut pixels = output.stdout;
    swap_red_blue(&mut pixels);
    frame_texture(width, height, pixels)
        .ok_or_else(|| "Could not build the video frame texture".to_owned())
}

/// Turn already-BGRA pixels into a GPUI texture.
pub(crate) fn frame_texture(width: u32, height: u32, pixels: Vec<u8>) -> Option<Arc<RenderImage>> {
    let image = RgbaImage::from_raw(width, height, pixels)?;
    Some(Arc::new(RenderImage::new(vec![image::Frame::new(image)])))
}

/// Save the full-resolution frame at `position` beside the video as a PNG.
pub(crate) fn export_frame(path: &Path, position: f64) -> Result<PathBuf, String> {
    let directory = path.parent().unwrap_or(Path::new("."));
    let stem = file_stem(path);
    let label = timestamp_label(position);
    let output_path = reserve_output(directory, &format!("{stem}-frame-{label}"), "png")?;
    let output = Command::new("ffmpeg")
        .args([
            "-v",
            "error",
            "-nostdin",
            "-ss",
            &format!("{:.3}", position.max(0.0)),
            "-i",
        ])
        .arg(path)
        .args(["-frames:v", "1", "-y"])
        .arg(&output_path)
        .output()
        .map_err(|error| command_error("ffmpeg", error))?;
    if !output.status.success() {
        let _ = fs::remove_file(&output_path);
        return Err(format!(
            "Could not save the frame: {}",
            stderr_summary(&output.stderr)
        ));
    }
    Ok(output_path)
}

/// Export the inclusive trim range as an H.264/AAC MP4 beside the video.
pub(crate) fn export_clip(path: &Path, start: f64, end: f64) -> Result<PathBuf, String> {
    let duration = end - start;
    if !duration.is_finite() || duration < MIN_CLIP_SECONDS {
        return Err("The clip needs an end after its start".to_owned());
    }
    let directory = path.parent().unwrap_or(Path::new("."));
    let stem = file_stem(path);
    let output_path = reserve_output(directory, &format!("{stem}-clip"), "mp4")?;
    let mut command = Command::new("ffmpeg");
    command
        .args([
            "-v",
            "error",
            "-nostdin",
            "-ss",
            &format!("{:.3}", start.max(0.0)),
            "-i",
        ])
        .arg(path)
        .args([
            "-t",
            &format!("{duration:.3}"),
            "-map",
            "0:v:0",
            "-map",
            "0:a?",
        ])
        .args(video_encoder_args())
        .args([
            "-vf",
            "scale=trunc(iw/2)*2:trunc(ih/2)*2",
            "-pix_fmt",
            "yuv420p",
            "-c:a",
            "aac",
            "-movflags",
            "+faststart",
            "-y",
        ]);
    let output = command
        .arg(&output_path)
        .output()
        .map_err(|error| command_error("ffmpeg", error))?;
    if !output.status.success() {
        let _ = fs::remove_file(&output_path);
        return Err(format!(
            "Could not export the clip: {}",
            stderr_summary(&output.stderr)
        ));
    }
    Ok(output_path)
}

/// The H.264 encoder options this ffmpeg build offers.
///
/// Fedora's ffmpeg ships OpenH264 instead of x264; x264 is still preferred when present
/// because its constant-quality mode gives smaller clips. A build with neither falls back
/// to the always-available MPEG-4 Part 2 encoder in an MP4 container.
fn video_encoder_args() -> &'static [&'static str] {
    static ENCODER: LazyLock<&'static [&'static str]> = LazyLock::new(|| {
        let output = Command::new("ffmpeg")
            .args(["-hide_banner", "-encoders"])
            .output();
        let text = output
            .map(|output| String::from_utf8_lossy(&output.stdout).into_owned())
            .unwrap_or_default();
        if text.contains("libx264") {
            &["-c:v", "libx264", "-preset", "veryfast", "-crf", "23"]
        } else if text.contains("libopenh264") {
            &["-c:v", "libopenh264", "-b:v", "4M"]
        } else {
            &["-c:v", "mpeg4", "-q:v", "5"]
        }
    });
    &ENCODER
}

fn swap_red_blue(pixels: &mut [u8]) {
    for pixel in pixels.as_chunks_mut::<4>().0 {
        pixel.swap(0, 2);
    }
}

fn scaled_dimensions(width: u32, height: u32, max_width: u32, max_height: u32) -> (u32, u32) {
    if width == 0 || height == 0 {
        return (2, 2);
    }
    let scale = (max_width as f64 / f64::from(width))
        .min(max_height as f64 / f64::from(height))
        .min(1.0);
    let even = |value: u32| (value.max(2)) & !1;
    (
        even((f64::from(width) * scale).round() as u32),
        even((f64::from(height) * scale).round() as u32),
    )
}

fn file_stem(path: &Path) -> String {
    path.file_stem()
        .map(|stem| stem.to_string_lossy().into_owned())
        .filter(|stem| !stem.is_empty())
        .unwrap_or_else(|| "video".to_owned())
}

/// Reserve an exclusive output path beside the source. `create_new` fails on any existing
/// entry, including a dangling symlink, so a repository-committed symlink can never redirect
/// ffmpeg's output.
fn reserve_output(directory: &Path, stem: &str, extension: &str) -> Result<PathBuf, String> {
    for index in 1u32.. {
        let name = if index == 1 {
            format!("{stem}.{extension}")
        } else {
            format!("{stem}-{index}.{extension}")
        };
        let candidate = directory.join(name);
        match OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&candidate)
        {
            Ok(file) => {
                drop(file);
                return Ok(candidate);
            }
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(error) => {
                return Err(format!("Could not reserve the output file: {error}"));
            }
        }
    }
    unreachable!("the counter is unbounded")
}

fn command_error(tool: &str, error: io::Error) -> String {
    if error.kind() == io::ErrorKind::NotFound {
        format!("Video support needs {tool} on PATH (install ffmpeg)")
    } else {
        format!("Could not run {tool}: {error}")
    }
}

fn stderr_summary(stderr: &[u8]) -> String {
    let text = String::from_utf8_lossy(stderr);
    let line = text
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .unwrap_or("ffmpeg failed without a message");
    line.to_owned()
}

/// A time as `m:ss.s`, or `h:mm:ss.s` past an hour, for editing readouts.
pub(crate) fn format_time_precise(seconds: f64) -> String {
    let total = if seconds.is_finite() {
        (seconds.max(0.0) * 10.0).round() as u64
    } else {
        0
    };
    let hours = total / 36_000;
    let minutes = (total % 36_000) / 600;
    let seconds = (total % 600) / 10;
    let tenths = total % 10;
    if hours > 0 {
        format!("{hours}:{minutes:02}:{seconds:02}.{tenths}")
    } else {
        format!("{minutes}:{seconds:02}.{tenths}")
    }
}

/// A filename-safe timestamp label.
pub(crate) fn timestamp_label(seconds: f64) -> String {
    let total = if seconds.is_finite() {
        seconds.max(0.0).floor() as u64
    } else {
        0
    };
    format!(
        "{:02}-{:02}-{:02}",
        total / 3600,
        (total % 3600) / 60,
        total % 60
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn probe_json_is_parsed_into_playback_metadata() {
        let meta = parse_probe(
            r#"{
                "streams": [{
                    "width": 1920,
                    "height": 1080,
                    "avg_frame_rate": "30000/1001",
                    "r_frame_rate": "60/1"
                }],
                "format": { "duration": "12.500000" }
            }"#,
        )
        .expect("metadata");
        assert_eq!(meta.width, 1920);
        assert_eq!(meta.height, 1080);
        assert_eq!(meta.duration, 12.5);
        assert!((meta.fps - 29.970_03).abs() < 0.001, "{}", meta.fps);
        assert_eq!(meta.stream_fps(), meta.fps);
        assert_eq!(meta.frame_size(), (1280, 720));
        assert!(!meta.has_audio);

        let with_audio = parse_probe(
            r#"{
                "streams": [
                    {"codec_type": "audio", "codec_name": "aac"},
                    {"codec_type": "video", "width": 320, "height": 180, "avg_frame_rate": "25/1"}
                ],
                "format": {"duration": "4.0"}
            }"#,
        )
        .expect("muxed metadata");
        assert!(with_audio.has_audio);
        assert_eq!((with_audio.width, with_audio.height), (320, 180));
    }

    #[test]
    fn a_bad_frame_rate_falls_back_to_thirty_and_a_missing_stream_is_an_error() {
        let meta = parse_probe(
            r#"{"streams":[{"width":640,"height":360,"avg_frame_rate":"0/0"}],"format":{"duration":"N/A"}}"#,
        )
        .expect("metadata");
        assert_eq!(meta.fps, 30.0);
        assert_eq!(meta.duration, 0.0);
        assert!(parse_probe(r#"{"streams":[],"format":{}}"#).is_err());
    }

    #[test]
    fn frame_size_keeps_aspect_and_even_dimensions() {
        assert_eq!(scaled_dimensions(640, 360, 1280, 720), (640, 360));
        assert_eq!(scaled_dimensions(3840, 2160, 1280, 720), (1280, 720));
        assert_eq!(scaled_dimensions(1001, 1001, 1280, 720), (720, 720));
        assert_eq!(scaled_dimensions(1, 1, 1280, 720), (0b10, 0b10));
    }

    #[test]
    fn times_are_displayed_and_named_consistently() {
        assert_eq!(format_time_precise(0.0), "0:00.0");
        assert_eq!(format_time_precise(65.94), "1:05.9");
        assert_eq!(format_time_precise(3661.25), "1:01:01.3");
        assert_eq!(timestamp_label(3661.0), "01-01-01");
    }

    #[test]
    fn exports_get_unique_names_beside_the_source() {
        let directory = tempfile::tempdir().expect("temp dir");
        let first = reserve_output(directory.path(), "clip-clip", "mp4").expect("first");
        assert_eq!(first.file_name().unwrap(), "clip-clip.mp4");
        fs::write(&first, b"taken").unwrap();
        let second = reserve_output(directory.path(), "clip-clip", "mp4").expect("second");
        assert_eq!(second.file_name().unwrap(), "clip-clip-2.mp4");

        // A committed dangling symlink is skipped, never followed.
        let outside = directory.path().join("outside.mp4");
        std::os::unix::fs::symlink(&outside, directory.path().join("clip-clip-3.mp4"))
            .expect("symlink");
        let third = reserve_output(directory.path(), "clip-clip", "mp4").expect("third");
        assert_eq!(third.file_name().unwrap(), "clip-clip-4.mp4");
        assert!(
            !outside.exists(),
            "reserve_output followed a dangling symlink"
        );
    }

    #[test]
    fn ffmpeg_decodes_a_generated_video_when_it_is_installed() {
        if Command::new("ffmpeg").arg("-version").output().is_err() {
            eprintln!("ffmpeg is not installed; skipping the decoder test");
            return;
        }
        let directory = tempfile::tempdir().expect("temp dir");
        let path = directory.path().join("sample.mp4");
        let generated = Command::new("ffmpeg")
            .args([
                "-v",
                "error",
                "-f",
                "lavfi",
                "-i",
                "testsrc=size=160x90:rate=10:duration=1",
                "-pix_fmt",
                "yuv420p",
                "-y",
            ])
            .arg(&path)
            .status()
            .expect("run ffmpeg");
        if !generated.success() {
            eprintln!("ffmpeg could not generate the sample; skipping the decoder test");
            return;
        }
        let meta = probe(&path).expect("probe sample");
        assert_eq!((meta.width, meta.height), (160, 90));
        assert!(meta.duration > 0.5, "duration {}", meta.duration);
        let frame = extract_frame(&path, 0.2, &meta).expect("extract frame");
        assert_eq!(frame.frame_count(), 1);

        let stream = FrameStream::start(&path, 0.0, &meta).expect("start decoder");
        let mut decoded = Vec::new();
        for _ in 0..200 {
            let (frames, _ended) = stream.drain(8);
            if !frames.is_empty() {
                decoded = frames;
                break;
            }
            thread::sleep(Duration::from_millis(10));
        }
        assert!(!decoded.is_empty(), "the decoder produced no frames");
        assert_eq!(decoded[0].index, 0);
        assert_eq!(
            decoded[0].pixels.len(),
            (stream.width * stream.height * 4) as usize
        );

        let png = export_frame(&path, 0.3).expect("export frame");
        assert!(png.exists(), "the frame file was not written");
        assert!(
            fs::metadata(&png).expect("frame metadata").len() > 0,
            "the exported frame is empty"
        );

        let clip = export_clip(&path, 0.1, 0.8).expect("export clip");
        let clip_meta = probe(&clip).expect("probe clip");
        assert!(
            clip_meta.duration > 0.3,
            "clip duration {}",
            clip_meta.duration
        );
        assert_eq!(clip_meta.width, 160);
    }
}
