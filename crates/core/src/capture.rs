use crate::error::Result;
use crate::geometry::Size;
use crate::monitor::Monitor;

/// A full-resolution capture of one monitor, before any downscaling.
#[derive(Clone, Debug)]
pub struct Capture {
    pub monitor: Monitor,
    /// PNG bytes. Its pixel size is `size` and normally equals `monitor.rect`.
    pub png: Vec<u8>,
    pub size: Size,
}

/// Source of screenshots. Implementations may block (spawning a process,
/// waiting for a portal); the server calls them from a blocking task.
pub trait CaptureBackend: Send + Sync {
    fn monitors(&self) -> Result<Vec<Monitor>>;

    /// Capture the monitor with the given index (as returned by [`Self::monitors`]).
    fn capture(&self, monitor: usize) -> Result<Capture>;
}
