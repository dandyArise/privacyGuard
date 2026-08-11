# Component view

| Component | Responsibility | Source |
|---|---|---|
| Configuration | YAML decoding, defaults and startup validation | `src/config.rs` |
| Detectors | Secret and PII category counts | `src/detection/` |
| Format handlers | Text and CF_HTML/HTML transformations; defensive RTF validation | `src/formats/` |
| Pipeline | All-or-nothing preparation policy | `src/pipeline.rs` |
| Engine | Anti-loop, conditional commit, pause and Undo | `src/engine.rs` |
| Clipboard port | Platform-neutral capture/write contracts | `src/ports.rs` |
| Win32 adapter | Clipboard handles, retries, rollback and owner lookup | `src/windows/clipboard.rs` |
| Windows host | Message loop, mailbox, worker, tray and CLI integration | `src/windows/app.rs` |
