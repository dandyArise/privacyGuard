# PrivacyGuard

<p align="center">
  <a href="https://github.com/dandyArise/privacyGuard/stargazers"><img src="https://img.shields.io/github/stars/dandyArise/privacyGuard?style=flat-square" alt="GitHub stars"></a>
  <img src="https://img.shields.io/github/languages/top/dandyArise/privacyGuard?style=flat-square" alt="Primary language">
  <img src="https://img.shields.io/github/last-commit/dandyArise/privacyGuard?style=flat-square" alt="Last commit">
  <a href="https://github.com/dandyArise/privacyGuard/blob/main/LICENSE"><img src="https://img.shields.io/github/license/dandyArise/privacyGuard?style=flat-square" alt="License"></a>
</p>

<p align="center">
  <a href="#main-capabilities">Main capabilities</a> ·
  <a href="#installation">Installation</a> ·
  <a href="#troubleshooting">Troubleshooting</a>
</p>

## Purpose

PrivacyGuard is a local Windows clipboard watcher written in Rust. It detects sensitive
content, removes configured URL tracking parameters, optionally removes invisible Unicode
characters, preserves supported rich formats, and never uploads clipboard content.

## Main capabilities

- Event-driven `WM_CLIPBOARDUPDATE` watcher with a bounded latest-value mailbox.
- Conditional writes that discard stale processing results before `EmptyClipboard`.
- Plain text and validated `HTML Format` (`CF_HTML`) cleanup; RTF snapshots are preserved intact.
- Non-destructive secret and PII audit; no secret or PII value is written to logs.
- Tray controls for pause, safe Undo and quit.
- CLI commands: `start`, `status`, `pause`, `resume`.
- Graceful operational shutdown with `privacyguard stop`.
- Fail-closed behavior when any clipboard format cannot be cloned safely.

## Architecture summary

The portable library owns configuration, detection, transformation, policy and state-machine
logic. `src/windows/` is the only Win32 adapter and the only module permitted to contain
`unsafe` code. The UI thread only handles Windows messages; a single worker performs clipboard
I/O and CPU work. See [architecture overview](docs/architecture/architecture-overview.md).

## Requirements

- Windows 10 or later for the runtime.
- Rust 1.97 or later with the MSVC Windows target for development.

## Installation

```powershell
cargo build --release
```

The build produces `target\release\privacyguard.exe` for the CLI and
`target\release\privacyguard-agent.exe` for console-free startup.

## Configuration

Copy `privacyguard.example.yaml` to `%APPDATA%\PrivacyGuard\privacyguard.yaml`, or pass a
different file with `privacyguard start --config <path>`. Missing configuration uses the safe
defaults embedded in the application.

## Local development

```powershell
cargo run -- start --config .\privacyguard.example.yaml
cargo run -- status
cargo run -- pause
cargo run -- resume
cargo run -- stop
.\target\release\privacyguard.exe enable-autostart
.\target\release\privacyguard.exe disable-autostart
```

## Testing

```powershell
cargo fmt --all -- --check
cargo clippy --all-targets -- -D warnings
cargo test --all-targets
```

## Build

```powershell
cargo build --release --locked
```

## Deployment

PrivacyGuard is a per-user desktop executable. It requires no service, administrator rights,
network access or database. See [deployment](docs/architecture/deployment.md).

## Troubleshooting

See [troubleshooting](docs/operations/troubleshooting.md).

## Documentation index

- [Architecture](docs/architecture/architecture-overview.md)
- [Security](docs/architecture/security.md)
- [Local development](docs/development/local-development.md)
- [Testing strategy](docs/development/testing-strategy.md)
- [Runbook](docs/operations/runbook.md)
