//! The last log lines in memory, for the bug report. Nothing is written to disk.

use std::collections::VecDeque;
use std::io::Write;
use std::sync::Mutex;

const LINES: usize = 200;
const LINE_BYTES: usize = 400;

static BUFFER: Mutex<VecDeque<String>> = Mutex::new(VecDeque::new());

/// Standard output that also remembers what passed. Use with `with_ansi(false)`.
pub struct Tee;

impl Write for Tee {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        push(&String::from_utf8_lossy(bytes));
        std::io::stdout().write_all(bytes)?;
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        std::io::stdout().flush()
    }
}

pub fn push(text: &str) {
    let mut buffer = BUFFER.lock().unwrap_or_else(|e| e.into_inner());
    for line in text.lines() {
        let mut end = line.len().min(LINE_BYTES);
        while !line.is_char_boundary(end) {
            end -= 1;
        }
        if buffer.len() == LINES {
            buffer.pop_front();
        }
        buffer.push_back(line[..end].to_owned());
    }
}

/// Oldest first.
pub fn lines() -> Vec<String> {
    let buffer = BUFFER.lock().unwrap_or_else(|e| e.into_inner());
    buffer.iter().cloned().collect()
}
