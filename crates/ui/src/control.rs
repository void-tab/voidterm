//! The local control socket: JSON requests to the running window.
//!
//! The same per-user Unix socket that forwards a second launch to the first process also
//! answers control requests. A client greets the server, writes one JSON line
//! `{"method": "...", "params": {...}}`, and reads one JSON line
//! `{"ok": true, "result": ...}` or `{"ok": false, "error": "..."}`. Launch requests keep
//! their old shape (a serialized `Launch`) and remain one-way.

use std::{
    io::{BufRead, BufReader, Write as _},
    os::unix::net::UnixStream,
    path::PathBuf,
    time::Duration,
};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::settings::data_dir;

/// The greeting line the server writes first.
pub(crate) const HELLO: &str = "voidterm-ipc 1";

/// How long a control client waits for the app's answer.
pub const CONTROL_TIMEOUT: Duration = Duration::from_secs(10);

/// A control request.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Request {
    /// The method name, for example `session.list`.
    pub method: String,
    /// The method's parameters.
    #[serde(default)]
    pub params: Value,
}

/// A control response.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Response {
    /// Whether the method succeeded.
    pub ok: bool,
    /// The result on success.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub result: Option<Value>,
    /// Why it failed.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

impl Response {
    /// A successful response.
    pub fn ok(result: Value) -> Self {
        Self {
            ok: true,
            result: Some(result),
            error: None,
        }
    }

    /// A failed response.
    pub fn err(message: impl Into<String>) -> Self {
        Self {
            ok: false,
            result: None,
            error: Some(message.into()),
        }
    }
}

/// The socket the running app listens on.
pub(crate) fn socket_path() -> PathBuf {
    let dir = std::env::var_os("XDG_RUNTIME_DIR")
        .map(PathBuf::from)
        .filter(|dir| dir.is_dir())
        .unwrap_or_else(data_dir);
    let _ = plugin::install::private_dir(&dir);
    dir.join("voidterm.sock")
}

/// Send one control request to the running app and wait for its answer.
pub fn call(method: &str, params: Value) -> Result<Value, String> {
    call_to(&socket_path(), method, params)
}

pub(crate) fn call_to(
    path: &std::path::Path,
    method: &str,
    params: Value,
) -> Result<Value, String> {
    let stream = UnixStream::connect(path).map_err(|_| "voidterm is not running".to_owned())?;
    stream
        .set_read_timeout(Some(CONTROL_TIMEOUT))
        .map_err(|error| error.to_string())?;
    let mut reader = BufReader::new(stream.try_clone().map_err(|error| error.to_string())?);
    let mut greeting = String::new();
    reader
        .read_line(&mut greeting)
        .map_err(|error| error.to_string())?;
    if greeting.trim_end() != HELLO {
        return Err("the socket is not a voidterm control socket".to_owned());
    }
    let request = Request {
        method: method.to_owned(),
        params,
    };
    let mut stream = stream;
    let mut line = serde_json::to_vec(&request).map_err(|error| error.to_string())?;
    line.push(b'\n');
    stream
        .write_all(&line)
        .and_then(|()| stream.flush())
        .map_err(|error| error.to_string())?;
    let mut response = String::new();
    reader
        .read_line(&mut response)
        .map_err(|error| error.to_string())?;
    if response.trim().is_empty() {
        return Err("voidterm closed the control connection".to_owned());
    }
    let response: Response = serde_json::from_str(&response)
        .map_err(|error| format!("invalid control response: {error}"))?;
    if response.ok {
        Ok(response.result.unwrap_or(Value::Null))
    } else {
        Err(response
            .error
            .unwrap_or_else(|| "the control request failed".to_owned()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_request_round_trips_over_the_socket() {
        let dir = tempfile::tempdir().expect("temp dir");
        let path = dir.path().join("voidterm.sock");
        let listener = std::os::unix::net::UnixListener::bind(&path).expect("bind");
        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().expect("accept");
            stream
                .write_all(format!("{HELLO}\n").as_bytes())
                .expect("hello");
            let mut reader = BufReader::new(stream.try_clone().expect("clone"));
            let mut line = String::new();
            reader.read_line(&mut line).expect("request");
            let request: Request = serde_json::from_str(&line).expect("request json");
            assert_eq!(request.method, "session.list");
            assert_eq!(request.params["x"], 1);
            let response = Response::ok(serde_json::json!({ "sessions": [] }));
            stream
                .write_all(serde_json::to_string(&response).expect("encode").as_bytes())
                .and_then(|()| stream.write_all(b"\n"))
                .expect("response");
            stream.flush().expect("flush");
        });
        let result =
            call_to(&path, "session.list", serde_json::json!({ "x": 1 })).expect("the response");
        assert_eq!(result["sessions"], serde_json::json!([]));
        server.join().expect("server thread");
    }

    #[test]
    fn a_failed_response_carries_its_error() {
        let dir = tempfile::tempdir().expect("temp dir");
        let path = dir.path().join("voidterm.sock");
        let listener = std::os::unix::net::UnixListener::bind(&path).expect("bind");
        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().expect("accept");
            stream
                .write_all(format!("{HELLO}\n").as_bytes())
                .expect("hello");
            let mut reader = BufReader::new(stream.try_clone().expect("clone"));
            let mut line = String::new();
            reader.read_line(&mut line).expect("request");
            let response = Response::err("no such session");
            stream
                .write_all(serde_json::to_string(&response).expect("encode").as_bytes())
                .and_then(|()| stream.write_all(b"\n"))
                .expect("response");
        });
        let error = call_to(&path, "session.run", Value::Null).expect_err("an error");
        assert!(error.contains("no such session"), "{error}");
        server.join().expect("server thread");
    }
}
