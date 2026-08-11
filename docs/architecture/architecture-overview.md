# Architecture overview

PrivacyGuard protects clipboard workflows in the current interactive Windows session. Its
primary invariant is that it must not overwrite data copied after the snapshot it processed.

The project uses a functional-core/imperative-shell structure:

- `config`, `domain`, `detection`, `formats`, `pipeline` and `engine` contain portable logic;
- `ports` defines the conditional clipboard contracts;
- `mock` provides deterministic in-memory verification;
- `windows` owns HWND/HGLOBAL lifetimes, the message loop, tray, retries and process lookup.

The UI thread coalesces clipboard notifications into a single pending signal. The worker captures
the latest snapshot, prepares every output in memory and asks the backend to commit only if the
sequence is unchanged. Unsupported formats or parser ambiguity preserve the entire clipboard.

Quality priorities are correctness, format fidelity, confidentiality, bounded resource usage and
diagnosability without content logging. Deployment assumes one process per interactive user
session and no network connectivity.

Main risks are application-specific registered formats, best-effort rollback after a Win32 write
failure, and reduced cleanup coverage because RTF snapshots are preserved intact.
