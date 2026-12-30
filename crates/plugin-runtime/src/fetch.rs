//! A small HTTPS fetcher for manifest-bound tool downloads.
//!
//! The trust boundary is the manifest's pinned SHA-256; this fetcher only moves bytes. It uses
//! the system `curl`, so certificate trust follows the user's CA store and no TLS stack is
//! linked into the app. A missing `curl` is reported as an I/O error and the tool install fails
//! closed; it never falls back to plain HTTP.

use std::{
    io::{self, Read},
    process::{Command, Stdio},
};

use net::{NetError, tools::Fetcher};

/// How long the download may take.
const TIMEOUT_SECONDS: &str = "60";

/// How many redirects the fetcher follows.
const MAX_REDIRECTS: &str = "5";

/// Fetch bytes with `curl -fsSL`, bounded by `--max-filesize` and the caller's cap.
#[derive(Clone, Copy, Debug, Default)]
pub struct CurlFetcher;

impl Fetcher for CurlFetcher {
    fn fetch(&self, url: &str, max_bytes: u64) -> Result<Vec<u8>, NetError> {
        if !url.starts_with("https://") {
            return Err(NetError::Invalid(format!(
                "tool downloads require https, got `{url}`"
            )));
        }
        let max = max_bytes.to_string();
        let mut child = Command::new("curl")
            .args([
                "-fsSL",
                // Only https, before and after a redirect: a manifest URL may not be used to
                // reach a plaintext or a local service.
                "--proto",
                "=https",
                "--proto-redir",
                "=https",
                "--max-redirs",
                MAX_REDIRECTS,
                "--max-time",
                TIMEOUT_SECONDS,
                "--max-filesize",
                &max,
                "--",
                url,
            ])
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|error| {
                NetError::Io(io::Error::new(
                    error.kind(),
                    format!("curl is required for tool downloads: {error}"),
                ))
            })?;

        // `--max-filesize` only applies when the server sends a length, so the body is read
        // through a hard cap: one byte more than the limit means the download is refused.
        let mut stdout = child
            .stdout
            .take()
            .ok_or_else(|| NetError::Io(io::Error::other("curl produced no output stream")))?;
        let mut body = Vec::new();
        let limit = usize::try_from(max_bytes)
            .map_err(|_| NetError::Invalid(format!("the size cap {max_bytes} is too large")))?;
        let mut chunk = vec![0u8; 64 * 1024];
        loop {
            let read = stdout
                .read(&mut chunk)
                .map_err(|error| NetError::Io(io::Error::new(error.kind(), error.to_string())))?;
            if read == 0 {
                break;
            }
            if body.len() + read > limit {
                let _ = child.kill();
                let _ = child.wait();
                return Err(NetError::Invalid(format!(
                    "tool download is over the {max_bytes} byte cap"
                )));
            }
            body.extend_from_slice(&chunk[..read]);
        }

        let status = child
            .wait()
            .map_err(|error| NetError::Io(io::Error::new(error.kind(), error.to_string())))?;
        if !status.success() {
            return Err(NetError::Io(io::Error::other(format!(
                "curl failed for {url}: {status}"
            ))));
        }
        Ok(body)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_plain_http_before_spawning_curl() {
        let error = CurlFetcher
            .fetch("http://example.com/tool", 1024)
            .expect_err("must reject");
        assert!(matches!(error, NetError::Invalid(_)));
    }

    #[test]
    fn rejects_an_empty_url() {
        assert!(CurlFetcher.fetch("", 1024).is_err());
    }
}
