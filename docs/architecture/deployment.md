# Deployment

Build a locked release with `cargo build --release --locked` and distribute both
`target\release\privacyguard.exe` and `target\release\privacyguard-agent.exe` plus an optional YAML
file. The first is the console CLI; the second is the console-free interactive-session host.
No administrator rights, service, port, database or network rule is required.

Enable or remove per-user startup explicitly with `privacyguard enable-autostart` and
`privacyguard disable-autostart`. Enabling `start_with_windows` in YAML also installs the current
agent executable and configuration path in `HKCU\Software\Microsoft\Windows\CurrentVersion\Run`.
