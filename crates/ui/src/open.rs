//! Opening a link outside the window.
//!
//! The terminal's links and the notes' links both end up here: the desktop opens them, the
//! way every application does. Nothing in the window follows a link itself.

use std::process::Command;

/// Hand `uri` to the desktop.
///
/// The schemes that reach here are the ones the app recognises: a web address, a file, an
/// ssh host, or a mail address. Anything else is not launched.
pub(crate) fn open_uri(uri: &str) {
    if !is_openable(uri) {
        tracing::debug!(uri, "open: the link is not opened");
        return;
    }
    tracing::info!(uri, "open: opening a link");
    if let Err(error) = Command::new("xdg-open").arg(uri).spawn() {
        tracing::error!(%error, uri, "open: could not open a link");
    }
}

/// Whether `uri` names something the desktop opens.
///
/// The scheme decides: a link in a note must not be able to launch whatever it names.
fn is_openable(uri: &str) -> bool {
    let Some((scheme, _)) = uri.split_once(':') else {
        return false;
    };
    matches!(
        scheme.to_ascii_lowercase().as_str(),
        "http" | "https" | "file" | "ssh" | "ftp" | "mailto"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_schemes_the_desktop_opens_are_launched() {
        assert!(is_openable("https://example.com"));
        assert!(is_openable("http://example.com"));
        assert!(is_openable("file:///tmp/notes.md"));
        assert!(is_openable("ssh://host/tmp"));
        assert!(is_openable("mailto:someone@example.com"));
        // The scheme is what decides, and it does not care about its case.
        assert!(is_openable("HTTPS://example.com"));

        assert!(!is_openable("javascript:alert(1)"));
        assert!(!is_openable("data:text/html;base64,PHNjcmlwdD4="));
        assert!(!is_openable("sh -c rm"));
        assert!(!is_openable(""));
    }
}
