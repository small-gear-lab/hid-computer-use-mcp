use heapless::Vec;

pub const MAX_LINE_BYTES: usize = 512;

/// What [`LineReader::push`] found.
#[derive(Debug, PartialEq, Eq)]
pub enum Line<'a> {
    /// A complete line, without its line ending.
    Complete(&'a [u8]),
    /// A line longer than [`MAX_LINE_BYTES`] ended; it was dropped.
    TooLong,
}

/// Assembles lines from bytes arriving in arbitrary pieces.
pub struct LineReader {
    buffer: Vec<u8, MAX_LINE_BYTES>,
    overflowed: bool,
    /// The line returned by the last `push` is dropped on the next one.
    done: bool,
}

impl Default for LineReader {
    fn default() -> Self {
        Self::new()
    }
}

impl LineReader {
    pub const fn new() -> Self {
        Self {
            buffer: Vec::new(),
            overflowed: false,
            done: false,
        }
    }

    /// Feeds one byte. A line ending (`\n`, with an optional `\r` before it) completes the
    /// line; empty lines are skipped.
    pub fn push(&mut self, byte: u8) -> Option<Line<'_>> {
        if core::mem::take(&mut self.done) {
            self.buffer.clear();
        }
        if byte != b'\n' {
            if self.buffer.push(byte).is_err() {
                self.overflowed = true;
            }
            return None;
        }
        if core::mem::take(&mut self.overflowed) {
            self.buffer.clear();
            return Some(Line::TooLong);
        }
        if self.buffer.last() == Some(&b'\r') {
            self.buffer.pop();
        }
        if self.buffer.is_empty() {
            return None;
        }
        self.done = true;
        Some(Line::Complete(&self.buffer))
    }
}
