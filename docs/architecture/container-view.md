# Container view

PrivacyGuard is one native executable with two threads:

- **Message thread:** invisible top-level HWND, clipboard listener, tray and bounded work mailbox.
- **Worker thread:** Win32 snapshot/commit adapter plus the portable sanitization engine.

Configuration is read once from YAML. Pause control is represented by
`%APPDATA%\PrivacyGuard\control.pause`. Undo data and loop-guard state exist only in memory.
