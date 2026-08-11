# Runbook

- Start: `privacyguard start [--config <path>]`.
- Health: `privacyguard status` returns zero only when the per-user mutex and worker-ready marker exist.
- Pause/resume: `privacyguard pause` and `privacyguard resume`.
- Stop: `privacyguard stop` or choose **Quitter** from the tray menu.
- Startup: `privacyguard enable-autostart` / `privacyguard disable-autostart`.
- Logs: the CLI writes to stderr. The GUI agent writes metadata-only records to
  `%APPDATA%\PrivacyGuard\privacyguard.log`, rotating one 1 MiB backup; set `RUST_LOG=debug` before
  startup for additional metadata.
- Recovery: if a write fails, PrivacyGuard attempts an immediate preallocated rollback. Verify the
  clipboard and stop the process if a rollback failure is reported.

There are no migrations, database backups or remote dependencies.

Shutdown waits for an in-flight bounded clipboard operation before removing the listener and tray;
the UI may therefore remain visible briefly during clipboard contention.
