#[cfg(windows)]
fn main() -> std::process::ExitCode {
    privacy_guard::windows::run_cli()
}

#[cfg(not(windows))]
fn main() -> std::process::ExitCode {
    eprintln!("PrivacyGuard runtime is available only on Windows; the core library is portable.");
    std::process::ExitCode::FAILURE
}
