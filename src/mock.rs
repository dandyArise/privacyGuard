use crate::{
    domain::{ClipboardFormat, ClipboardSnapshot},
    ports::{ClipboardError, ClipboardReader, ClipboardWriter, WriteOutcome},
};

#[derive(Debug, Clone)]
pub struct MemoryClipboard {
    sequence: u32,
    source_process: Option<String>,
    formats: Vec<ClipboardFormat>,
    can_rewrite_safely: bool,
    write_count: usize,
}

impl MemoryClipboard {
    #[must_use]
    pub fn new(formats: Vec<ClipboardFormat>) -> Self {
        Self {
            sequence: 1,
            source_process: Some("test.exe".to_owned()),
            formats,
            can_rewrite_safely: true,
            write_count: 0,
        }
    }

    pub fn external_copy(&mut self, formats: Vec<ClipboardFormat>, source_process: Option<String>) {
        self.sequence = self.sequence.wrapping_add(1);
        self.formats = formats;
        self.source_process = source_process;
    }

    pub fn set_can_rewrite_safely(&mut self, value: bool) {
        self.can_rewrite_safely = value;
    }

    #[must_use]
    pub fn formats(&self) -> &[ClipboardFormat] {
        &self.formats
    }

    #[must_use]
    pub fn sequence(&self) -> u32 {
        self.sequence
    }

    #[must_use]
    pub fn write_count(&self) -> usize {
        self.write_count
    }
}

impl ClipboardReader for MemoryClipboard {
    fn read_snapshot(&mut self, max_bytes: usize) -> Result<ClipboardSnapshot, ClipboardError> {
        let total: usize = self.formats.iter().map(|format| format.bytes.len()).sum();
        if total > max_bytes {
            return Err(ClipboardError::TooLarge { limit: max_bytes });
        }
        Ok(ClipboardSnapshot {
            sequence: self.sequence,
            source_process: self.source_process.clone(),
            formats: self.formats.clone(),
            can_rewrite_safely: self.can_rewrite_safely,
        })
    }
}

impl ClipboardWriter for MemoryClipboard {
    fn write_if_current(
        &mut self,
        expected_sequence: u32,
        formats: &[ClipboardFormat],
    ) -> Result<WriteOutcome, ClipboardError> {
        if self.sequence != expected_sequence {
            return Ok(WriteOutcome::Stale {
                current_sequence: self.sequence,
            });
        }
        self.formats = formats.to_vec();
        self.sequence = self.sequence.wrapping_add(1);
        self.write_count += 1;
        Ok(WriteOutcome::Written {
            new_sequence: self.sequence,
        })
    }
}

#[cfg(test)]
mod tests {
    use crate::{
        config::{Config, InvisibleMode},
        domain::ClipboardFormat,
        engine::{Engine, EngineOutcome},
        pipeline::SanitizationPipeline,
    };

    use super::*;

    #[test]
    fn engine_writes_once_and_ignores_its_notification() {
        let backend = MemoryClipboard::new(vec![ClipboardFormat::unicode_text("a\u{200b}b")]);
        let config = Config {
            invisible_characters: InvisibleMode::Remove,
            ..Config::default()
        };
        let mut engine = Engine::new(backend, SanitizationPipeline::new(config));
        assert!(matches!(
            engine.process_latest().unwrap(),
            EngineOutcome::Written { .. }
        ));
        assert_eq!(
            engine.process_latest().unwrap(),
            EngineOutcome::OwnWriteIgnored
        );
        assert_eq!(engine.into_backend().formats()[0].text().unwrap(), "ab");
    }

    #[test]
    fn undo_is_conditional_on_the_sanitized_sequence() {
        let backend = MemoryClipboard::new(vec![ClipboardFormat::unicode_text("a\u{200b}b")]);
        let config = Config {
            invisible_characters: InvisibleMode::Remove,
            ..Config::default()
        };
        let mut engine = Engine::new(backend, SanitizationPipeline::new(config));
        engine.process_latest().unwrap();
        assert!(matches!(
            engine.undo().unwrap(),
            EngineOutcome::UndoWritten { .. }
        ));
        assert_eq!(
            engine.into_backend().formats()[0].text().unwrap(),
            "a\u{200b}b"
        );
    }

    #[test]
    fn undo_refuses_to_overwrite_a_new_external_copy() {
        let backend = MemoryClipboard::new(vec![ClipboardFormat::unicode_text("a\u{200b}b")]);
        let config = Config {
            invisible_characters: InvisibleMode::Remove,
            ..Config::default()
        };
        let mut engine = Engine::new(backend, SanitizationPipeline::new(config));
        engine.process_latest().unwrap();
        engine.backend_mut().external_copy(
            vec![ClipboardFormat::unicode_text("new content")],
            Some("editor.exe".to_owned()),
        );
        assert_eq!(engine.undo().unwrap(), EngineOutcome::UndoUnavailable);
        assert_eq!(
            engine.into_backend().formats()[0].text().unwrap(),
            "new content"
        );
    }

    #[test]
    fn own_sequence_requires_the_expected_content_fingerprint() {
        let backend = MemoryClipboard::new(vec![ClipboardFormat::unicode_text("a\u{200b}b")]);
        let config = Config {
            invisible_characters: InvisibleMode::Remove,
            ..Config::default()
        };
        let mut engine = Engine::new(backend, SanitizationPipeline::new(config));
        engine.process_latest().unwrap();
        engine.backend_mut().formats = vec![ClipboardFormat::unicode_text("different")];
        assert!(matches!(
            engine.process_latest().unwrap(),
            EngineOutcome::NoChange(_)
        ));
        assert_eq!(engine.undo().unwrap(), EngineOutcome::UndoUnavailable);
    }
}
