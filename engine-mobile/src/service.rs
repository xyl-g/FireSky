//! In-process host for the native desktop JSON-lines service (blueprint MN1).
//!
//! The wire loop, orchestration, sessions, cooperative cancellation and task
//! history are the desktop `desktop` subcommand itself
//! (`firesky_engine::desktop_runtime::serve_runtime`) running over the
//! in-memory duplex instead of stdin/stdout — frame parity with the macOS
//! native baseline holds by construction. This module only adapts framing
//! (newline-delimited writes → one callback per complete frame) and mirrors
//! in-flight request ids so `fsm_cancel` keeps its synchronous 0/1 contract.

use crate::pipe::{self, PipeWriter};
use serde_json::json;
use std::borrow::Cow;
use std::collections::BTreeMap;
use std::io::{self, Write};
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;

/// Scan a top-level JSON object for up to two string fields without building a
/// `serde_json::Value` DOM tree, stopping as soon as both fields are found so
/// multi-MB `"result"` payloads are never allocated or even traversed when
/// `"id"` and `"type"` appear before `"result"`.
fn extract_top_level_str_fields<'a>(
    input: &'a str,
    key_a: &str,
    key_b: &str,
) -> (Option<Cow<'a, str>>, Option<Cow<'a, str>>) {
    let bytes = input.as_bytes();
    let mut pos = skip_ws(bytes, 0);
    if bytes.get(pos) != Some(&b'{') {
        return (None, None);
    }
    pos += 1;
    let mut val_a: Option<Cow<'a, str>> = None;
    let mut val_b: Option<Cow<'a, str>> = None;

    loop {
        pos = skip_ws(bytes, pos);
        match bytes.get(pos) {
            Some(&b'}') | None => break,
            Some(&b'"') => {}
            Some(_) => return (None, None),
        }
        let Some((key, next_pos)) = parse_json_string(input, bytes, pos) else {
            return (None, None);
        };
        pos = skip_ws(bytes, next_pos);
        if bytes.get(pos) != Some(&b':') {
            return (None, None);
        }
        pos = skip_ws(bytes, pos + 1);

        let match_a = val_a.is_none() && key.as_ref() == key_a;
        let match_b = val_b.is_none() && key.as_ref() == key_b;
        if (match_a || match_b) && bytes.get(pos) == Some(&b'"') {
            let Some((val, after_val)) = parse_json_string(input, bytes, pos) else {
                return (None, None);
            };
            if match_a {
                val_a = Some(val);
            } else {
                val_b = Some(val);
            }
            pos = after_val;
            if val_a.is_some() && val_b.is_some() {
                break;
            }
        } else {
            let Some(after_val) = skip_json_value(bytes, pos) else {
                return (None, None);
            };
            pos = after_val;
        }

        pos = skip_ws(bytes, pos);
        match bytes.get(pos) {
            Some(&b',') => pos += 1,
            Some(&b'}') => break,
            _ => return (None, None),
        }
    }
    (val_a, val_b)
}

fn skip_ws(bytes: &[u8], mut pos: usize) -> usize {
    while let Some(&b) = bytes.get(pos) {
        if matches!(b, b' ' | b'\t' | b'\r' | b'\n') {
            pos += 1;
        } else {
            break;
        }
    }
    pos
}

fn parse_json_string<'a>(
    input: &'a str,
    bytes: &[u8],
    start: usize,
) -> Option<(Cow<'a, str>, usize)> {
    debug_assert_eq!(bytes.get(start), Some(&b'"'));
    let mut pos = start + 1;
    let mut has_escape = false;
    while let Some(&b) = bytes.get(pos) {
        match b {
            b'"' => {
                let raw = &input[start..=pos];
                let decoded = if has_escape {
                    Cow::Owned(serde_json::from_str::<String>(raw).ok()?)
                } else {
                    Cow::Borrowed(&input[start + 1..pos])
                };
                return Some((decoded, pos + 1));
            }
            b'\\' => {
                has_escape = true;
                pos += 2;
            }
            _ => pos += 1,
        }
    }
    None
}

fn skip_json_value(bytes: &[u8], start: usize) -> Option<usize> {
    let first = *bytes.get(start)?;
    match first {
        b'"' => {
            let mut pos = start + 1;
            while let Some(&b) = bytes.get(pos) {
                match b {
                    b'"' => return Some(pos + 1),
                    b'\\' => pos += 2,
                    _ => pos += 1,
                }
            }
            None
        }
        b'{' | b'[' => {
            let mut depth = 0usize;
            let mut pos = start;
            let mut in_string = false;
            while let Some(&b) = bytes.get(pos) {
                if in_string {
                    match b {
                        b'"' => in_string = false,
                        b'\\' => pos += 1,
                        _ => {}
                    }
                } else {
                    match b {
                        b'"' => in_string = true,
                        b'{' | b'[' => depth += 1,
                        b'}' | b']' => {
                            depth -= 1;
                            if depth == 0 {
                                return Some(pos + 1);
                            }
                        }
                        _ => {}
                    }
                }
                pos += 1;
            }
            None
        }
        _ => {
            let mut pos = start;
            while let Some(&b) = bytes.get(pos) {
                if matches!(b, b',' | b'}' | b']' | b' ' | b'\t' | b'\r' | b'\n') {
                    break;
                }
                pos += 1;
            }
            (pos > start).then_some(pos)
        }
    }
}

/// Frame sink: one serialized JSON frame per call, without trailing newline.
pub type FrameSink = Arc<dyn Fn(&str) + Send + Sync>;

/// Running service handle; `stop` mirrors desktop EOF semantics.
pub struct Started {
    pub writer: PipeWriter,
    /// Reference-counted mirror of in-flight request ids for the synchronous
    /// cancel contract. Using a count ensures a duplicate-id error frame only
    /// decrements the extra entry and never evicts a live in-flight request.
    active: Arc<Mutex<BTreeMap<String, usize>>>,
    cancel_sequence: AtomicU64,
    thread: Option<JoinHandle<()>>,
}

/// Write adapter: desktop `send()` writes one JSON line + '\n' + flush per
/// frame. Buffer until newline, then deliver the complete line to the sink;
/// result/error frames also retire one in-flight entry from the cancel mirror.
struct FrameWriter {
    sink: FrameSink,
    active: Arc<Mutex<BTreeMap<String, usize>>>,
    buffer: Vec<u8>,
    read_pos: usize,
}

impl Write for FrameWriter {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.buffer.extend_from_slice(bytes);
        while let Some(rel_pos) = self.buffer[self.read_pos..]
            .iter()
            .position(|&byte| byte == b'\n')
        {
            let line_end = self.read_pos + rel_pos;
            let text = String::from_utf8_lossy(&self.buffer[self.read_pos..line_end]);
            let (kind, id) = extract_top_level_str_fields(&text, "type", "id");
            if matches!(kind.as_deref(), Some("result" | "error")) {
                if let Some(id) = id.as_deref() {
                    let mut active = self
                        .active
                        .lock()
                        .unwrap_or_else(|poisoned| poisoned.into_inner());
                    if let Some(count) = active.get_mut(id) {
                        if *count <= 1 {
                            active.remove(id);
                        } else {
                            *count -= 1;
                        }
                    }
                }
            }
            (self.sink)(&text);
            self.read_pos = line_end + 1;
        }
        if self.read_pos == self.buffer.len() {
            self.buffer.clear();
            self.read_pos = 0;
            if self.buffer.capacity() > 256 * 1024 {
                self.buffer.shrink_to(64 * 1024);
            }
        } else if self.read_pos > 64 * 1024 {
            self.buffer.drain(..self.read_pos);
            self.read_pos = 0;
        }
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        // Frames are newline-terminated by the desktop wire loop; a partial
        // buffer is never a complete frame and must not be delivered early.
        Ok(())
    }
}

/// Start the in-process desktop service (wire reader + 4 bounded workers).
///
/// The runtime is constructed here so workspace/resource failures surface
/// synchronously to `fsm_start` instead of dying silently on the thread.
pub fn start(workspace: &Path, sink: FrameSink) -> Result<Started, String> {
    let runtime = firesky_engine::desktop_runtime::Runtime::new(workspace)?;
    let (writer, reader) = pipe::channel();
    let active = Arc::new(Mutex::new(BTreeMap::new()));
    let output = FrameWriter {
        sink,
        active: active.clone(),
        buffer: Vec::new(),
        read_pos: 0,
    };
    let active_for_exit = active.clone();
    let thread = std::thread::Builder::new()
        .name("fsmobile-desktop".into())
        .spawn(move || {
            struct ActiveCleanup(Arc<Mutex<BTreeMap<String, usize>>>);
            impl Drop for ActiveCleanup {
                fn drop(&mut self) {
                    self.0
                        .lock()
                        .unwrap_or_else(|poisoned| poisoned.into_inner())
                        .clear();
                }
            }
            let _cleanup = ActiveCleanup(active_for_exit);
            if let Err(error) =
                firesky_engine::desktop_runtime::serve_runtime(reader, output, runtime)
            {
                eprintln!("engine-mobile: desktop service exited: {error}");
            }
        })
        .map_err(|error| format!("spawn engine-mobile service thread: {error}"))?;
    Ok(Started {
        writer,
        active,
        cancel_sequence: AtomicU64::new(0),
        thread: Some(thread),
    })
}

fn tracked_inbound_request_id(bytes: &[u8]) -> Option<String> {
    firesky_engine::desktop_runtime::tracked_request_id(bytes)
}

impl Started {
    /// Feed one request frame (newline-terminated), mirroring its id for the
    /// synchronous cancel contract before the wire loop admits it.
    pub fn send(&self, bytes: &[u8]) -> io::Result<()> {
        let tracked_id = tracked_inbound_request_id(bytes);
        if let Some(ref id) = tracked_id {
            let mut active = self
                .active
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            *active.entry(id.clone()).or_insert(0) += 1;
        }
        if let Err(error) = self.writer.push(bytes) {
            if let Some(ref id) = tracked_id {
                let mut active = self
                    .active
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner());
                if let Some(count) = active.get_mut(id) {
                    if *count <= 1 {
                        active.remove(id);
                    } else {
                        *count -= 1;
                    }
                }
            }
            return Err(error);
        }
        Ok(())
    }

    /// Cooperative cancel by request id: 0 set, 1 unknown, -1 input closed.
    /// Implemented as the wire `cancel` method (fsmobile.h contract), so the
    /// desktop flag + task-history cancellation path is reused verbatim; the
    /// synthetic request's result frame carries an id the host never issued.
    pub fn cancel(&self, request_id: &str) -> i32 {
        if !self
            .active
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .contains_key(request_id)
        {
            return 1;
        }
        let sequence = self.cancel_sequence.fetch_add(1, Ordering::Relaxed);
        let mut frame = json!({
            "id": format!("__fsmobile_cancel_{sequence}"),
            "method": "cancel",
            "params": {"request_id": request_id},
        })
        .to_string();
        frame.push('\n');
        match self.writer.push(frame.as_bytes()) {
            Ok(()) => 0,
            Err(_) => -1,
        }
    }

    /// Close the input (desktop EOF): the service cancels in-flight requests,
    /// drains queued work and joins its workers; then join the service thread.
    pub fn stop(&mut self) {
        self.writer.close();
        if let Some(thread) = self.thread.take() {
            if thread.thread().id() != std::thread::current().id() {
                if let Err(error) = thread.join() {
                    eprintln!("engine-mobile: service thread join failed: {error:?}");
                }
            }
        }
        self.active
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clear();
    }
}

impl Drop for Started {
    fn drop(&mut self) {
        // EOF unblocks the wire loop and joins worker threads deterministically.
        self.stop();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extract_top_level_fields_ignores_nested_keys_and_handles_escapes() {
        let frame = r#"{"result":{"type":"nested","id":"wrong"},"type":"result","id":"req\"1"}"#;
        let (kind, id) = extract_top_level_str_fields(frame, "type", "id");
        assert_eq!(kind.as_deref(), Some("result"));
        assert_eq!(id.as_deref(), Some(r#"req"1"#));
    }

    #[test]
    fn tracked_inbound_request_id_rejects_malformed_or_unknown_field_frames() {
        assert_eq!(
            tracked_inbound_request_id(br#"{"id":"req-1","method":"search","params":{"query":"hz"}}"#),
            Some("req-1".to_owned())
        );
        for rejected in [
            &b"{\"id\":\"req-bad\",\"method\":\"search\",\"params\":{broken}}"[..],
            &b"{\"id\":\"req-missing-method\",\"params\":{}}"[..],
            &b"{\"id\":\"req-extra\",\"method\":\"search\",\"unknown\":1}"[..],
            &b"{\"id\":\"req-bad-params\",\"method\":\"search\",\"params\":[]}"[..],
            &b"{\"id\":\"req-hello\",\"method\":\"hello\"}"[..],
            &b"{\"id\":\"req-1\",\"id\":\"req-2\",\"method\":\"search\"}"[..],
        ] {
            assert_eq!(tracked_inbound_request_id(rejected), None);
        }
    }

    #[test]
    fn frame_writer_cursor_retires_active_ids_across_chunks() {
        let active = Arc::new(Mutex::new(BTreeMap::from([("req-1".to_string(), 1usize)])));
        let frames = Arc::new(Mutex::new(Vec::<String>::new()));
        let sink_frames = frames.clone();
        let mut writer = FrameWriter {
            sink: Arc::new(move |line| sink_frames.lock().unwrap().push(line.to_string())),
            active: active.clone(),
            buffer: Vec::new(),
            read_pos: 0,
        };
        writer.write_all(br#"{"id":"req-1","type":"#).unwrap();
        assert_eq!(frames.lock().unwrap().len(), 0);
        writer
            .write_all(b"\"result\",\"result\":{\"ok\":true}}\n")
            .unwrap();
        assert_eq!(frames.lock().unwrap().len(), 1);
        assert!(!active.lock().unwrap().contains_key("req-1"));
    }
}
