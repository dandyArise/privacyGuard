# Testing strategy

Portable unit tests cover configuration, detection, formats, conservative fallbacks, the pipeline,
loop prevention and sequence-protected Undo. `MemoryClipboard` makes sequence changes deterministic.
Windows release validation additionally exercises the real listener, CLI status/pause/resume, plain
text mutation, startup readiness, pause/resume and process shutdown. HTML acceptance should be
repeated with current Chrome before a release; Word/Outlook RTF copies must remain unmodified.

Run the automated real-clipboard smoke check from an STA PowerShell process with
`powershell.exe -NoProfile -Sta -File .\scripts\runtime-smoke.ps1`; it restores the original clipboard
in a `finally` block.
