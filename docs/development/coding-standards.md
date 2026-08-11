# Coding standards

Run rustfmt and Clippy with warnings denied. Keep dependencies directed toward the portable core.
Only `src/windows/` may allow unsafe code; every unsafe block must be limited to one documented Win32
operation with explicit ownership. Never log clipboard bytes, matches or hashes. New transformations
must return the original format on ambiguity and include negative/failure tests.
