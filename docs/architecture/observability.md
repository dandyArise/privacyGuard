# Observability

Structured `tracing` events report lifecycle, pause changes, finding category counts, transformations,
stale-result discards, preservation reasons and platform failures. The CLI writes to stderr. The
console-free agent writes `%APPDATA%\PrivacyGuard\privacyguard.log` and keeps one 1 MiB rotated
backup. Clipboard content, matched values, content hashes and full process paths are never logged.
Sensitive findings also produce a category-count-only tray notification. `RUST_LOG` controls
verbosity; default is `info`. `privacyguard status` checks both process and worker readiness.
