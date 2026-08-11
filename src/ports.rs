use thiserror::Error;

use crate::domain::{ClipboardFormat, ClipboardSnapshot};

pub trait ClipboardReader {
    fn read_snapshot(&mut self, max_bytes: usize) -> Result<ClipboardSnapshot, ClipboardError>;
}

pub trait ClipboardWriter {
    fn write_if_current(
        &mut self,
        expected_sequence: u32,
        formats: &[ClipboardFormat],
    ) -> Result<WriteOutcome, ClipboardError>;
}

pub trait ClipboardBackend: ClipboardReader + ClipboardWriter {}

impl<T> ClipboardBackend for T where T: ClipboardReader + ClipboardWriter {}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WriteOutcome {
    Written { new_sequence: u32 },
    RestoredAfterFailure { new_sequence: u32, error: String },
    Stale { current_sequence: u32 },
}

#[derive(Debug, Error)]
pub enum ClipboardError {
    #[error("clipboard is busy after bounded retries")]
    Busy,
    #[error("clipboard content exceeds the configured {limit}-byte limit")]
    TooLarge { limit: usize },
    #[error("clipboard format {format_id} cannot be copied safely")]
    UnsupportedFormat { format_id: u32 },
    #[error("clipboard data is invalid: {0}")]
    InvalidData(String),
    #[error("clipboard platform operation failed: {0}")]
    Platform(String),
    #[error("clipboard rollback failed after a partial write: {0}")]
    RollbackFailed(String),
}
