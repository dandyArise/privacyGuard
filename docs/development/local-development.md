# Local development

Install Rust 1.97+ with the MSVC toolchain. From the repository root run `cargo test --all-targets`,
then start with `cargo run -- start --config .\privacyguard.example.yaml`. Use a disposable clipboard
payload during manual testing because integration tests exercise the real shared Windows clipboard.
