# Troubleshooting

| Symptom | Check | Action |
|---|---|---|
| `status` says stopped | Process or startup error | Start from a terminal and inspect stderr |
| Copy is not changed | Pause state, audit mode, ignored app or unsupported format | Resume; enable `remove`; inspect metadata logs |
| Rich copy is preserved | Parser ambiguity or unknown handle format | This is intentional fail-closed behavior |
| Tray missing | Explorer restarted after launch | Restart PrivacyGuard |
| Clipboard busy | Another process holds it beyond bounded retries | Retry the copy; identify clipboard managers |
| Undo refused | Clipboard sequence changed after sanitization | Expected safety behavior; current copy is preserved |
