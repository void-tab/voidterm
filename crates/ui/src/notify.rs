//! Desktop toasts for commands that finish while the user is elsewhere.
//!
//! Linux desktops ship `notify-send` (libnotify); it is invoked directly with argv, never
//! through a shell. A missing program or a desktop without a notification service is logged
//! at debug level and does not affect the window.

use std::process::{Command, Stdio};

/// Deliver one desktop notification through `program`.
pub(crate) fn desktop_notification(program: &str, summary: &str, body: &str) {
    if program.trim().is_empty() {
        return;
    }
    if std::env::var("VOIDTERM_NOTIFY")
        .is_ok_and(|value| matches!(value.as_str(), "0" | "off" | "false"))
    {
        return;
    }
    let program = program.to_owned();
    let summary = summary.to_owned();
    let body = body.to_owned();
    let spawned = std::thread::Builder::new()
        .name("voidterm-notify".to_owned())
        .spawn(move || {
            let result = Command::new(&program)
                .arg("--app-name")
                .arg("voidterm")
                .arg("--icon")
                // The icon theme name the RPM installs for the desktop entry.
                .arg("voidterm")
                .arg(&summary)
                .arg(&body)
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status();
            if let Err(error) = result {
                tracing::debug!(%error, %program, "notify: could not show a desktop toast");
            }
        });
    if let Err(error) = spawned {
        tracing::debug!(%error, "notify: could not start the toast thread");
    }
}
