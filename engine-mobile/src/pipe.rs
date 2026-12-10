//! In-memory duplex standing in for desktop stdin/stdout (blueprint §1.1:
//! "stdin/stdout 参数化为 impl Read + impl Write，内存 duplex 承载").

use std::collections::VecDeque;
use std::io::{BufRead, Error, ErrorKind, Read, Result};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex};

struct Shared {
    chunks: Mutex<VecDeque<Vec<u8>>>,
    signal: Condvar,
    closed: AtomicBool,
    writers: AtomicUsize,
}

/// Input side of the duplex; clone-safe, closes the stream only when the last writer drops (or on explicit `close()`).
pub struct PipeWriter {
    shared: Arc<Shared>,
}

impl Clone for PipeWriter {
    fn clone(&self) -> Self {
        self.shared.writers.fetch_add(1, Ordering::Relaxed);
        Self {
            shared: self.shared.clone(),
        }
    }
}

/// Output side implementing [`BufRead`] for the service framing loop.
pub struct PipeReader {
    shared: Arc<Shared>,
    staging: Vec<u8>,
    position: usize,
}

/// Create one in-memory duplex channel.
pub fn channel() -> (PipeWriter, PipeReader) {
    let shared = Arc::new(Shared {
        chunks: Mutex::new(VecDeque::new()),
        signal: Condvar::new(),
        closed: AtomicBool::new(false),
        writers: AtomicUsize::new(1),
    });
    let reader = PipeReader {
        shared: shared.clone(),
        staging: Vec::new(),
        position: 0,
    };
    (PipeWriter { shared }, reader)
}

impl PipeWriter {
    /// Push one raw chunk; the service loop applies the 1 MiB line contract.
    pub fn push(&self, bytes: &[u8]) -> Result<()> {
        if bytes.is_empty() {
            return Ok(());
        }
        let mut chunks = self
            .shared
            .chunks
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if self.shared.closed.load(Ordering::Acquire) {
            return Err(Error::new(ErrorKind::BrokenPipe, "service input closed"));
        }
        chunks.push_back(bytes.to_vec());
        drop(chunks);
        self.shared.signal.notify_one();
        Ok(())
    }

    /// Close the input side; a blocked reader observes EOF (desktop stdin EOF).
    pub fn close(&self) {
        let _chunks = self
            .shared
            .chunks
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        self.shared.closed.store(true, Ordering::Release);
        drop(_chunks);
        self.shared.signal.notify_all();
    }
}

impl Drop for PipeWriter {
    fn drop(&mut self) {
        if self.shared.writers.fetch_sub(1, Ordering::AcqRel) == 1 {
            self.close();
        }
    }
}

impl Read for PipeReader {
    fn read(&mut self, out: &mut [u8]) -> Result<usize> {
        let available = self.fill_buf()?;
        let take = available.len().min(out.len());
        out[..take].copy_from_slice(&available[..take]);
        self.consume(take);
        Ok(take)
    }
}

impl BufRead for PipeReader {
    fn fill_buf(&mut self) -> Result<&[u8]> {
        if self.position == self.staging.len() {
            self.staging.clear();
            self.position = 0;
            let mut chunks = self
                .shared
                .chunks
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            loop {
                match chunks.pop_front() {
                    Some(chunk) => {
                        self.staging = chunk;
                        break;
                    }
                    None if self.shared.closed.load(Ordering::Acquire) => break,
                    None => {
                        chunks = self
                            .shared
                            .signal
                            .wait(chunks)
                            .unwrap_or_else(|poisoned| poisoned.into_inner());
                    }
                }
            }
        }
        Ok(&self.staging[self.position..])
    }

    fn consume(&mut self, amount: usize) {
        self.position = (self.position + amount).min(self.staging.len());
        if self.position == self.staging.len() {
            self.staging.clear();
            self.position = 0;
        } else if self.position > 1 << 16 {
            self.staging.drain(..self.position);
            self.position = 0;
        }
    }
}

impl Drop for PipeReader {
    fn drop(&mut self) {
        let mut chunks = self
            .shared
            .chunks
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        self.shared.closed.store(true, Ordering::Release);
        chunks.clear();
        drop(chunks);
        self.shared.signal.notify_all();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pushes_survive_across_chunk_boundaries() {
        let (writer, mut reader) = channel();
        writer.push(b"he").unwrap();
        writer.push(b"llo\nwor").unwrap();
        // Drop closes the stream: the reader observes EOF after the bytes.
        drop(writer);
        let mut text = String::new();
        reader.read_to_string(&mut text).unwrap();
        assert_eq!(text, "hello\nwor");
    }

    #[test]
    fn dropping_reader_closes_pipe_and_rejects_further_pushes() {
        let (writer, reader) = channel();
        writer.push(b"queued\n").unwrap();
        drop(reader);
        let err = writer.push(b"after-reader-drop\n").unwrap_err();
        assert_eq!(err.kind(), ErrorKind::BrokenPipe);
    }
}
