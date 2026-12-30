use std::io::{Read, Write};

use sha2::{Digest, Sha256};

use super::base64::{base64_encode, decode_quad};
use super::frame::{hex, parse_sha256, read_frame, shell_quote};
use super::*;

#[allow(clippy::too_many_arguments)]
pub(super) fn run_upload(
    id: TransferId,
    mut file: File,
    remote: &str,
    mut io: impl TransferIo,
    config: &TransferConfig,
    cancel: &AtomicBool,
    events: &Sender<TransferEvent>,
    inner: &ServiceInner,
) -> Result<String, Failure> {
    let total = file.metadata().map_err(io_failure)?.len();
    let limit = super::effective_max_bytes(config.max_bytes);
    let temp = format!(".vt_up_{}", config.nonce);
    let quote_temp = shell_quote(&temp);
    let quote_remote = shell_quote(remote);
    let mut hasher = Sha256::new();
    let mut buffer = vec![0u8; config.chunk];
    let mut sent = 0u64;
    loop {
        check_cancel(cancel)?;
        let read = file.read(&mut buffer).map_err(io_failure)?;
        if read == 0 {
            break;
        }
        sent += read as u64;
        if sent > limit {
            return Err(Failure::error(format!(
                "upload exceeded the {limit} byte limit"
            )));
        }
        hasher.update(&buffer[..read]);
        let encoded = base64_encode(&buffer[..read]);
        let command = format!("printf '%s' {} >> {}\n", shell_quote(&encoded), quote_temp);
        check_cancel(cancel)?;
        io.write(command.as_bytes()).map_err(net_failure)?;
        inner.update(id, |info| info.bytes = sent);
        emit_progress(events, id, TransferDirection::Upload, sent, total);
    }
    let local_hash = hex(&hasher.finalize());
    let begin = format!("__VT_BEGIN_{}__", config.nonce);
    let end = format!("__VT_END_{}__", config.nonce);
    let frame = format!(
        "printf '%s\\n' {}\nbase64 -d {quote_temp} > {quote_remote}\nsha256sum {quote_remote}\nprintf '%s\\n' {}\n",
        shell_quote(&begin),
        shell_quote(&end),
    );
    check_cancel(cancel)?;
    io.write(frame.as_bytes()).map_err(net_failure)?;
    let payload = read_frame(&mut io, &config.nonce, 64 * 1024 * 1024, cancel)?;
    if config.verify {
        let remote_hash = parse_sha256(&payload).ok_or_else(|| {
            Failure::error(format!("remote hash missing; temp file retained at {temp}"))
        })?;
        if !remote_hash.eq_ignore_ascii_case(&local_hash) {
            return Err(Failure::error(format!(
                "hash mismatch: local {local_hash}, remote {remote_hash}; temp file retained at {temp}"
            )));
        }
    }
    check_cancel(cancel)?;
    let cleanup = format!("rm -f {quote_temp}\n");
    io.write(cleanup.as_bytes()).map_err(net_failure)?;
    Ok(local_hash)
}

#[allow(clippy::too_many_arguments)]
pub(super) fn run_download(
    id: TransferId,
    mut file: File,
    remote: &str,
    mut io: impl TransferIo,
    config: &TransferConfig,
    cancel: &AtomicBool,
    events: &Sender<TransferEvent>,
    inner: &ServiceInner,
) -> Result<String, Failure> {
    let begin = format!("__VT_BEGIN_{}__", config.nonce);
    let end = format!("__VT_END_{}__", config.nonce);
    let command = format!(
        "printf '%s\\n' {}\nbase64 -w0 {}\nprintf '\\n%s\\n' {}\n",
        shell_quote(&begin),
        shell_quote(remote),
        shell_quote(&end),
    );
    check_cancel(cancel)?;
    io.write(command.as_bytes()).map_err(net_failure)?;
    let limit = super::effective_max_bytes(config.max_bytes);
    // The payload travels base64 encoded, so the bytes on the wire outgrow the file; the cap on
    // the wire is twice the decoded cap plus a small allowance for the framing markers.
    let raw_cap = (limit as usize).saturating_mul(2).saturating_add(64 * 1024);
    let payload = read_frame(&mut io, &config.nonce, raw_cap, cancel)?;
    decode_into(&payload, &mut file, limit, id, cancel, events, inner)
}
fn decode_into(
    payload: &[u8],
    file: &mut File,
    max_bytes: u64,
    id: TransferId,
    cancel: &AtomicBool,
    events: &Sender<TransferEvent>,
    inner: &ServiceInner,
) -> Result<String, Failure> {
    // The payload may carry whitespace; it is skipped while decoding so the payload is never
    // copied into a second buffer. Its length is counted first so a malformed payload is
    // rejected before anything reaches the file.
    let mut clean_len = 0usize;
    for byte in payload {
        if !byte.is_ascii_whitespace() {
            clean_len += 1;
        }
    }
    if !clean_len.is_multiple_of(4) {
        return Err(Failure::error(format!(
            "invalid base64 payload length {clean_len}"
        )));
    }
    let mut hasher = Sha256::new();
    let mut total = 0u64;
    let mut out = Vec::with_capacity(48 * 1024);
    let mut quad = [0u8; 4];
    let mut consumed = 0usize;
    for byte in payload {
        if byte.is_ascii_whitespace() {
            continue;
        }
        quad[consumed % 4] = *byte;
        consumed += 1;
        if !consumed.is_multiple_of(4) {
            continue;
        }
        check_cancel(cancel)?;
        let last = consumed == clean_len;
        let (decoded, produced) = decode_quad(&quad, last)?;
        out.extend_from_slice(&decoded[..produced]);
        total += produced as u64;
        if total > max_bytes {
            return Err(Failure::error(format!(
                "download exceeded the {max_bytes} byte limit"
            )));
        }
        if out.len() >= 48 * 1024 {
            hasher.update(&out);
            file.write_all(&out).map_err(io_failure)?;
            out.clear();
            inner.update(id, |info| info.bytes = total);
            emit_progress(events, id, TransferDirection::Download, total, 0);
        }
    }
    if !out.is_empty() {
        hasher.update(&out);
        file.write_all(&out).map_err(io_failure)?;
    }
    file.flush().map_err(io_failure)?;
    inner.update(id, |info| info.bytes = total);
    emit_progress(events, id, TransferDirection::Download, total, 0);
    Ok(hex(&hasher.finalize()))
}
