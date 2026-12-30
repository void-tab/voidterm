//! HTTP/1.1 request parsing, authorization, path scoping, and file responses.

use std::fs::File;
use std::io::{self, Read, Write};
use std::net::TcpStream;

use plugin::hash::hex_value;

use super::{IO_TIMEOUT, MAX_HEADER_BYTES, ServerState};
use crate::NetError;

struct Request {
    method: String,
    target: String,
    headers: Vec<(String, String)>,
}

#[derive(Clone, Copy)]
enum Status {
    BadRequest,
    Forbidden,
    NotFound,
    MethodNotAllowed,
    Gone,
}

impl Status {
    fn code(self) -> u16 {
        match self {
            Self::BadRequest => 400,
            Self::Forbidden => 403,
            Self::NotFound => 404,
            Self::MethodNotAllowed => 405,
            Self::Gone => 410,
        }
    }

    fn reason(self) -> &'static str {
        match self {
            Self::BadRequest => "Bad Request",
            Self::Forbidden => "Forbidden",
            Self::NotFound => "Not Found",
            Self::MethodNotAllowed => "Method Not Allowed",
            Self::Gone => "Gone",
        }
    }
}

pub(super) fn handle_connection(mut stream: TcpStream, state: &ServerState) {
    let _ = stream.set_read_timeout(Some(IO_TIMEOUT));
    let _ = stream.set_write_timeout(Some(IO_TIMEOUT));
    let request = match read_request(&mut stream) {
        Ok(request) => request,
        Err(status) => {
            write_status(&mut stream, status, false);
            return;
        }
    };
    let head = request.method == "HEAD";
    match serve_request(&request, head, state) {
        Ok((file, length)) => write_file(&mut stream, file, length, head),
        Err(status) => write_status(&mut stream, status, head),
    }
}

/// Validate the request and open the file it names, claiming a download when it is a GET.
fn serve_request(
    request: &Request,
    head: bool,
    state: &ServerState,
) -> Result<(File, u64), Status> {
    if request.method != "GET" && !head {
        return Err(Status::MethodNotAllowed);
    }
    if state.expired() {
        return Err(Status::Gone);
    }
    let (path, query) = split_target(&request.target).ok_or(Status::BadRequest)?;
    let path = percent_decode(path).map_err(|()| Status::BadRequest)?;
    let path = String::from_utf8(path).map_err(|_| Status::BadRequest)?;
    if path.contains('\0') {
        return Err(Status::BadRequest);
    }
    if let Some(expected) = &state.token
        && !authorized(request, query, expected)
    {
        return Err(Status::Forbidden);
    }
    let relative = resolve_relative(state, &path)?;
    if head {
        if state.exhausted() {
            return Err(Status::Gone);
        }
    } else if !state.claim_download() {
        return Err(Status::Gone);
    }
    let file = open_contained(state, &relative)?;
    let length = file
        .metadata()
        .ok()
        .filter(|metadata| metadata.is_file())
        .map(|metadata| metadata.len())
        .ok_or(Status::NotFound)?;
    Ok((file, length))
}

/// Write the 200 header and, for a GET, stream the file body.
fn write_file(stream: &mut TcpStream, mut file: File, length: u64, head: bool) {
    let header = format!(
        "HTTP/1.1 200 OK\r\nContent-Length: {length}\r\nContent-Type: application/octet-stream\r\nConnection: close\r\n\r\n"
    );
    if stream.write_all(header.as_bytes()).is_err() {
        return;
    }
    if !head {
        let _ = io::copy(&mut file, stream);
    }
    let _ = stream.flush();
}

fn read_request(stream: &mut TcpStream) -> Result<Request, Status> {
    let mut buffer = Vec::with_capacity(1024);
    let mut chunk = [0u8; 1024];
    let header_end = loop {
        if let Some(position) = find_header_end(&buffer) {
            break position;
        }
        if buffer.len() > MAX_HEADER_BYTES {
            return Err(Status::BadRequest);
        }
        let read = stream.read(&mut chunk).map_err(|_| Status::BadRequest)?;
        if read == 0 {
            return Err(Status::BadRequest);
        }
        buffer.extend_from_slice(&chunk[..read]);
    };
    let text = std::str::from_utf8(&buffer[..header_end]).map_err(|_| Status::BadRequest)?;
    let mut lines = text.split("\r\n");
    let request_line = lines.next().ok_or(Status::BadRequest)?;
    let mut parts = request_line.split_whitespace();
    let method = parts.next().ok_or(Status::BadRequest)?.to_string();
    let target = parts.next().ok_or(Status::BadRequest)?.to_string();
    let version = parts.next().ok_or(Status::BadRequest)?;
    if parts.next().is_some() || !version.starts_with("HTTP/1.") {
        return Err(Status::BadRequest);
    }
    let mut headers = Vec::new();
    for line in lines {
        if line.is_empty() {
            continue;
        }
        let Some((name, value)) = line.split_once(':') else {
            return Err(Status::BadRequest);
        };
        headers.push((name.trim().to_string(), value.trim().to_string()));
    }
    Ok(Request {
        method,
        target,
        headers,
    })
}

fn find_header_end(buffer: &[u8]) -> Option<usize> {
    buffer.windows(4).position(|window| window == b"\r\n\r\n")
}

fn write_status(stream: &mut TcpStream, status: Status, head: bool) {
    let body = format!("{}\n", status.reason());
    let mut header = format!(
        "HTTP/1.1 {} {}\r\nContent-Length: {}\r\nContent-Type: text/plain; charset=utf-8\r\nConnection: close\r\n",
        status.code(),
        status.reason(),
        body.len()
    );
    if matches!(status, Status::MethodNotAllowed) {
        header.push_str("Allow: GET, HEAD\r\n");
    }
    header.push_str("\r\n");
    if stream.write_all(header.as_bytes()).is_ok() && !head {
        let _ = stream.write_all(body.as_bytes());
    }
    let _ = stream.flush();
}

fn split_target(target: &str) -> Option<(&str, &str)> {
    if !target.starts_with('/') {
        return None;
    }
    match target.split_once('?') {
        Some((path, query)) => Some((path, query)),
        None => Some((target, "")),
    }
}

fn percent_decode(input: &str) -> Result<Vec<u8>, ()> {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        match bytes[index] {
            b'%' => {
                if index + 2 >= bytes.len() {
                    return Err(());
                }
                let high = hex_value(bytes[index + 1]).ok_or(())?;
                let low = hex_value(bytes[index + 2]).ok_or(())?;
                out.push((high << 4) | low);
                index += 3;
            }
            byte => {
                out.push(byte);
                index += 1;
            }
        }
    }
    Ok(out)
}

/// Validate the request path and turn it into a relative path below the route.
fn resolve_relative(state: &ServerState, path: &str) -> Result<String, Status> {
    let relative = if state.route == "/" {
        path.trim_start_matches('/')
    } else if path == state.route {
        ""
    } else if let Some(rest) = path.strip_prefix(state.route.as_str()) {
        rest.strip_prefix('/').ok_or(Status::NotFound)?
    } else {
        return Err(Status::NotFound);
    };
    let mut segments = Vec::new();
    for segment in relative.split('/') {
        if segment.is_empty() || segment == "." {
            continue;
        }
        if segment == ".." || segment.contains('\\') {
            return Err(Status::Forbidden);
        }
        segments.push(segment);
    }
    if segments.is_empty() {
        return Err(Status::NotFound);
    }
    Ok(segments.join("/"))
}

/// Open the file at `relative` beneath the served root without following any symlink or
/// escaping the root descriptor. The descriptor returned is the exact object whose metadata
/// and bytes are served, closing the canonicalize-then-open race.
fn open_contained(state: &ServerState, relative: &str) -> Result<File, Status> {
    use rustix::fs::{Mode, OFlags, ResolveFlags, openat2};
    let fd = openat2(
        &state.root_dir,
        relative,
        OFlags::RDONLY | OFlags::CLOEXEC,
        Mode::empty(),
        ResolveFlags::BENEATH | ResolveFlags::NO_SYMLINKS | ResolveFlags::NO_MAGICLINKS,
    )
    .map_err(|error| {
        if error == rustix::io::Errno::LOOP || error == rustix::io::Errno::XDEV {
            Status::Forbidden
        } else {
            Status::NotFound
        }
    })?;
    let file = File::from(fd);
    let metadata = file.metadata().map_err(|_| Status::NotFound)?;
    if !metadata.is_file() {
        return Err(Status::NotFound);
    }
    Ok(file)
}

fn authorized(request: &Request, query: &str, expected: &str) -> bool {
    for (name, value) in &request.headers {
        if !name.eq_ignore_ascii_case("authorization") {
            continue;
        }
        if let Some(token) = value
            .strip_prefix("Bearer ")
            .or_else(|| value.strip_prefix("bearer "))
        {
            return constant_time_eq(token.trim().as_bytes(), expected.as_bytes());
        }
    }
    for pair in query.split('&') {
        let Some((name, value)) = pair.split_once('=') else {
            continue;
        };
        if name != "token" {
            continue;
        }
        if let Ok(decoded) = percent_decode(value)
            && constant_time_eq(&decoded, expected.as_bytes())
        {
            return true;
        }
    }
    false
}

fn constant_time_eq(left: &[u8], right: &[u8]) -> bool {
    if left.len() != right.len() {
        return false;
    }
    let mut difference = 0u8;
    for (a, b) in left.iter().zip(right) {
        difference |= a ^ b;
    }
    difference == 0
}

pub(super) fn normalize_route(route: &str) -> Result<String, NetError> {
    let mut route = route.trim();
    if route.is_empty() {
        route = "/";
    }
    if !route.starts_with('/') {
        return Err(NetError::Invalid("HTTP route must start with '/'".into()));
    }
    if route.contains('?') || route.contains('#') || route.contains('\0') {
        return Err(NetError::Invalid(
            "HTTP route contains invalid characters".into(),
        ));
    }
    if route.split('/').any(|segment| segment == "..") {
        return Err(NetError::Invalid("HTTP route contains '..'".into()));
    }
    if route != "/" {
        route = route.trim_end_matches('/');
        if route.is_empty() {
            route = "/";
        }
    }
    Ok(route.to_string())
}
