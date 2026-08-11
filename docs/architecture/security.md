# Security

## Assets

Clipboard content, detected secrets/PII, process identity and the user's expected copy/paste order.

## Actors

The local user, source/target applications, malformed clipboard producers and other processes racing
for clipboard ownership.

## Trust boundaries

All clipboard bytes, YAML configuration and process handles cross into the PrivacyGuard process.
Only `src/windows/` crosses the Win32 FFI boundary.

## Threats and controls

- **Stale overwrite:** sequence compared under the open clipboard lock immediately before mutation.
- **Parser corruption:** conservative validation and whole-snapshot fail-closed policy.
- **Resource exhaustion:** total clipboard bytes limited to 8 MiB by default and 64 MiB maximum.
- **Secret disclosure:** findings contain category/count only; logs contain no clipboard data or hash.
- **Privilege escalation:** per-user process, no service, UAC or network listener.
- **Unsafe memory:** all unsafe code is isolated in the Win32 adapter and reviewed around handle
  ownership; Rust content buffers use `zeroize`.

## Residual risks

Win32 has no clipboard transaction, so rollback after a partial `SetClipboardData` failure is
best-effort. Third-party registered formats can still use undocumented handle semantics; a zero-sized
or known non-memory handle causes the complete operation to be skipped. Zeroization cannot guarantee
removal of copies made by Windows, third-party allocators, regex/URL libraries, or every temporary
`String` created during parsing. Domain buffers, captured raw bytes and UTF-16 decode buffers are
zeroized on drop; this is data minimization, not a proof of complete memory erasure.
