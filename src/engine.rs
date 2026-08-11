use crate::{
    domain::{ClipboardSnapshot, ProcessingReport, hash_formats},
    pipeline::{PipelineOutcome, PreserveReason, SanitizationPipeline},
    ports::{ClipboardBackend, ClipboardError, WriteOutcome},
};

#[derive(Debug)]
pub struct Engine<B> {
    backend: B,
    pipeline: SanitizationPipeline,
    paused: bool,
    last_written_sequence: Option<u32>,
    last_written_hash: Option<[u8; 32]>,
    undo: Option<UndoState>,
}

#[derive(Debug, Clone)]
struct UndoState {
    original: ClipboardSnapshot,
    sanitized_sequence: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EngineOutcome {
    Paused,
    OwnWriteIgnored,
    IgnoredApplication,
    NoChange(ProcessingReport),
    Preserved {
        reason: PreserveReason,
        report: ProcessingReport,
    },
    Written {
        sequence: u32,
        report: ProcessingReport,
    },
    WriteRestored {
        sequence: u32,
        error: String,
    },
    UndoRestored {
        sequence: u32,
        error: String,
    },
    Stale,
    UndoWritten {
        sequence: u32,
    },
    UndoUnavailable,
}

impl<B: ClipboardBackend> Engine<B> {
    #[must_use]
    pub fn new(backend: B, pipeline: SanitizationPipeline) -> Self {
        Self {
            backend,
            pipeline,
            paused: false,
            last_written_sequence: None,
            last_written_hash: None,
            undo: None,
        }
    }

    pub fn process_latest(&mut self) -> Result<EngineOutcome, ClipboardError> {
        if self.paused {
            return Ok(EngineOutcome::Paused);
        }
        let snapshot = self
            .backend
            .read_snapshot(self.pipeline.config().max_clipboard_bytes)?;
        if self.last_written_sequence == Some(snapshot.sequence) {
            if self.last_written_hash == Some(snapshot.content_hash()) {
                return Ok(EngineOutcome::OwnWriteIgnored);
            }
            self.last_written_sequence = None;
            self.last_written_hash = None;
            self.undo = None;
        }
        if self
            .undo
            .as_ref()
            .is_some_and(|undo| undo.sanitized_sequence != snapshot.sequence)
        {
            self.undo = None;
        }
        match self.pipeline.prepare(&snapshot) {
            PipelineOutcome::Ignored => Ok(EngineOutcome::IgnoredApplication),
            PipelineOutcome::NoChange { report } => Ok(EngineOutcome::NoChange(report)),
            PipelineOutcome::Preserve { reason, report } => {
                Ok(EngineOutcome::Preserved { reason, report })
            }
            PipelineOutcome::Prepared(prepared) => {
                match self
                    .backend
                    .write_if_current(prepared.expected_sequence, &prepared.formats)?
                {
                    WriteOutcome::Stale { .. } => Ok(EngineOutcome::Stale),
                    WriteOutcome::RestoredAfterFailure {
                        new_sequence,
                        error,
                    } => {
                        self.last_written_sequence = Some(new_sequence);
                        self.last_written_hash = Some(snapshot.content_hash());
                        self.undo = None;
                        Ok(EngineOutcome::WriteRestored {
                            sequence: new_sequence,
                            error,
                        })
                    }
                    WriteOutcome::Written { new_sequence } => {
                        self.last_written_sequence = Some(new_sequence);
                        self.last_written_hash = Some(hash_formats(&prepared.formats));
                        self.undo = Some(UndoState {
                            original: snapshot,
                            sanitized_sequence: new_sequence,
                        });
                        Ok(EngineOutcome::Written {
                            sequence: new_sequence,
                            report: prepared.report,
                        })
                    }
                }
            }
        }
    }

    pub fn undo(&mut self) -> Result<EngineOutcome, ClipboardError> {
        let Some(undo) = self.undo.clone() else {
            return Ok(EngineOutcome::UndoUnavailable);
        };
        match self
            .backend
            .write_if_current(undo.sanitized_sequence, &undo.original.formats)?
        {
            WriteOutcome::Stale { .. } => {
                self.undo = None;
                Ok(EngineOutcome::UndoUnavailable)
            }
            WriteOutcome::RestoredAfterFailure {
                new_sequence,
                error,
            } => {
                self.last_written_sequence = Some(new_sequence);
                if let Some(current_undo) = self.undo.as_mut() {
                    current_undo.sanitized_sequence = new_sequence;
                }
                Ok(EngineOutcome::UndoRestored {
                    sequence: new_sequence,
                    error,
                })
            }
            WriteOutcome::Written { new_sequence } => {
                self.last_written_sequence = Some(new_sequence);
                self.last_written_hash = Some(undo.original.content_hash());
                self.undo = None;
                Ok(EngineOutcome::UndoWritten {
                    sequence: new_sequence,
                })
            }
        }
    }

    pub fn set_paused(&mut self, paused: bool) {
        self.paused = paused;
    }

    #[must_use]
    pub fn is_paused(&self) -> bool {
        self.paused
    }

    #[must_use]
    pub fn last_written_hash(&self) -> Option<[u8; 32]> {
        self.last_written_hash
    }

    pub fn into_backend(self) -> B {
        self.backend
    }

    pub fn backend_mut(&mut self) -> &mut B {
        &mut self.backend
    }
}

#[cfg(test)]
mod tests {
    use crate::{
        config::{Config, InvisibleMode},
        domain::ClipboardFormat,
        ports::{ClipboardReader, ClipboardWriter},
    };

    use super::*;

    #[derive(Debug)]
    struct RestoringBackend {
        snapshot: ClipboardSnapshot,
    }

    impl ClipboardReader for RestoringBackend {
        fn read_snapshot(
            &mut self,
            _max_bytes: usize,
        ) -> Result<ClipboardSnapshot, ClipboardError> {
            Ok(self.snapshot.clone())
        }
    }

    impl ClipboardWriter for RestoringBackend {
        fn write_if_current(
            &mut self,
            _expected_sequence: u32,
            _formats: &[ClipboardFormat],
        ) -> Result<WriteOutcome, ClipboardError> {
            self.snapshot.sequence = self.snapshot.sequence.wrapping_add(1);
            Ok(WriteOutcome::RestoredAfterFailure {
                new_sequence: self.snapshot.sequence,
                error: "simulated SetClipboardData failure".to_owned(),
            })
        }
    }

    #[test]
    fn restored_write_sequence_is_loop_guarded() {
        let backend = RestoringBackend {
            snapshot: ClipboardSnapshot {
                sequence: 4,
                source_process: Some("test.exe".to_owned()),
                formats: vec![ClipboardFormat::unicode_text("a\u{200b}b")],
                can_rewrite_safely: true,
            },
        };
        let config = Config {
            invisible_characters: InvisibleMode::Remove,
            ..Config::default()
        };
        let mut engine = Engine::new(backend, SanitizationPipeline::new(config));
        assert!(matches!(
            engine.process_latest().unwrap(),
            EngineOutcome::WriteRestored { sequence: 5, .. }
        ));
        assert_eq!(
            engine.process_latest().unwrap(),
            EngineOutcome::OwnWriteIgnored
        );
    }

    #[derive(Debug)]
    struct UndoRetryBackend {
        snapshot: ClipboardSnapshot,
        write_count: usize,
    }

    impl ClipboardReader for UndoRetryBackend {
        fn read_snapshot(
            &mut self,
            _max_bytes: usize,
        ) -> Result<ClipboardSnapshot, ClipboardError> {
            Ok(self.snapshot.clone())
        }
    }

    impl ClipboardWriter for UndoRetryBackend {
        fn write_if_current(
            &mut self,
            expected_sequence: u32,
            formats: &[ClipboardFormat],
        ) -> Result<WriteOutcome, ClipboardError> {
            assert_eq!(self.snapshot.sequence, expected_sequence);
            self.snapshot.sequence = self.snapshot.sequence.wrapping_add(1);
            self.write_count += 1;
            if self.write_count == 2 {
                return Ok(WriteOutcome::RestoredAfterFailure {
                    new_sequence: self.snapshot.sequence,
                    error: "transient simulated failure".to_owned(),
                });
            }
            self.snapshot.formats = formats.to_vec();
            Ok(WriteOutcome::Written {
                new_sequence: self.snapshot.sequence,
            })
        }
    }

    #[test]
    fn undo_can_retry_after_a_successful_rollback() {
        let backend = UndoRetryBackend {
            snapshot: ClipboardSnapshot {
                sequence: 10,
                source_process: Some("test.exe".to_owned()),
                formats: vec![ClipboardFormat::unicode_text("a\u{200b}b")],
                can_rewrite_safely: true,
            },
            write_count: 0,
        };
        let config = Config {
            invisible_characters: InvisibleMode::Remove,
            ..Config::default()
        };
        let mut engine = Engine::new(backend, SanitizationPipeline::new(config));
        assert!(matches!(
            engine.process_latest().unwrap(),
            EngineOutcome::Written { sequence: 11, .. }
        ));
        assert!(matches!(
            engine.undo().unwrap(),
            EngineOutcome::UndoRestored { sequence: 12, .. }
        ));
        assert!(matches!(
            engine.undo().unwrap(),
            EngineOutcome::UndoWritten { sequence: 13 }
        ));
    }
}
