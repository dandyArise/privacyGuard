# Data flow

1. Windows posts `WM_CLIPBOARDUPDATE`; the message thread marks one pending work item.
2. The worker opens the clipboard with bounded retry, captures safely cloneable formats and the
   sequence, closes it, then resolves the owner process.
3. The pipeline audits the preferred text representation and prepares every supported format. Any
   RTF presence declines the entire mutation in V1.
4. Any unsupported handle type, malformed rich format or size limit preserves the clipboard.
5. Output and rollback HGLOBAL handles are allocated before mutation.
6. Under one open session, the backend compares the current sequence with the snapshot sequence.
7. A mismatch discards the result. A match permits `EmptyClipboard` and publication.
8. The resulting sequence becomes the loop guard. The original snapshot becomes the one-level Undo.

Shutdown is two-phase: the UI keeps its HWND/listener alive while the worker finishes any in-flight
clipboard operation; only the worker-stopped message destroys the window and tray resources.

Clipboard bytes are held in `Zeroizing<Vec<u8>>` in the portable domain. Temporary Win32 and parser
allocations are process-local and short-lived, but all third-party and intermediate string copies
cannot be guaranteed to be zeroized. No content is persisted or logged. Clipboard history
and synchronization remain Windows/user policy; PrivacyGuard does not silently disable them.
