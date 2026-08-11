#![allow(unsafe_code)]

mod app;
mod autostart;
mod clipboard;

use std::{
    env, fs,
    fs::OpenOptions,
    path::{Path, PathBuf},
    process::ExitCode,
    sync::Mutex,
};

use clap::{Parser, Subcommand};
use tracing_subscriber::EnvFilter;

#[derive(Debug, Parser)]
#[command(
    name = "privacyguard",
    version,
    about = "Local Windows clipboard privacy guard"
)]
struct Cli {
    #[command(subcommand)]
    command: Option<Command>,
}

#[derive(Debug, Parser)]
#[command(name = "privacyguard-agent", version)]
struct AgentCli {
    /// YAML configuration path. Defaults to %APPDATA%\PrivacyGuard\privacyguard.yaml.
    #[arg(long)]
    config: Option<PathBuf>,
}

#[derive(Debug, Subcommand)]
enum Command {
    /// Run the clipboard watcher in the current user session.
    Start {
        /// YAML configuration path. Defaults to %APPDATA%\PrivacyGuard\privacyguard.yaml.
        #[arg(long)]
        config: Option<PathBuf>,
    },
    /// Report whether a `PrivacyGuard` process is running.
    Status,
    /// Pause sanitization without stopping the process.
    Pause,
    /// Resume sanitization.
    Resume,
    /// Stop the running process gracefully.
    Stop,
    /// Register `PrivacyGuard` in the current user's Windows startup key.
    EnableAutostart {
        #[arg(long)]
        config: Option<PathBuf>,
    },
    /// Remove `PrivacyGuard` from the current user's Windows startup key.
    DisableAutostart,
}

pub fn run_cli() -> ExitCode {
    init_logging();
    match Cli::parse()
        .command
        .unwrap_or(Command::Start { config: None })
    {
        Command::Start { config } => match app::run(&config.unwrap_or_else(default_config_path)) {
            Ok(()) => ExitCode::SUCCESS,
            Err(error) => {
                eprintln!("PrivacyGuard failed: {error}");
                ExitCode::FAILURE
            }
        },
        Command::Status => {
            if app::is_running() {
                println!("running");
                ExitCode::SUCCESS
            } else {
                println!("stopped");
                ExitCode::from(1)
            }
        }
        Command::Pause => control_pause(true),
        Command::Resume => control_pause(false),
        Command::Stop => control_stop(),
        Command::EnableAutostart { config } => {
            match autostart::install(&config.unwrap_or_else(default_config_path)) {
                Ok(()) => {
                    println!("autostart enabled");
                    ExitCode::SUCCESS
                }
                Err(error) => {
                    eprintln!("failed to enable autostart: {error}");
                    ExitCode::FAILURE
                }
            }
        }
        Command::DisableAutostart => match autostart::remove() {
            Ok(()) => {
                println!("autostart disabled");
                ExitCode::SUCCESS
            }
            Err(error) => {
                eprintln!("failed to disable autostart: {error}");
                ExitCode::FAILURE
            }
        },
    }
}

pub fn run_agent() -> ExitCode {
    if let Err(error) = init_agent_logging() {
        eprintln!("PrivacyGuard agent logging failed: {error}");
        return ExitCode::FAILURE;
    }
    let config = AgentCli::parse().config.unwrap_or_else(default_config_path);
    match app::run(&config) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            tracing::error!(%error, "PrivacyGuard agent failed");
            ExitCode::FAILURE
        }
    }
}

fn control_pause(paused: bool) -> ExitCode {
    if !app::is_running() {
        eprintln!("PrivacyGuard is not running");
        return ExitCode::from(1);
    }
    let path = pause_path();
    let result = if paused {
        path.parent()
            .map_or(Ok(()), fs::create_dir_all)
            .and_then(|()| fs::write(&path, b"paused\n"))
    } else if path.exists() {
        fs::remove_file(&path)
    } else {
        Ok(())
    };
    match result {
        Ok(()) => {
            println!("{}", if paused { "paused" } else { "resumed" });
            ExitCode::SUCCESS
        }
        Err(error) => {
            eprintln!("failed to update pause state: {error}");
            ExitCode::FAILURE
        }
    }
}

pub(super) fn pause_path() -> PathBuf {
    app_data_dir().join("control.pause")
}

pub(super) fn stop_path() -> PathBuf {
    app_data_dir().join("control.stop")
}

pub(super) fn ready_path() -> PathBuf {
    app_data_dir().join("control.ready")
}

fn control_stop() -> ExitCode {
    if !app::is_running() {
        eprintln!("PrivacyGuard is not running");
        return ExitCode::from(1);
    }
    let path = stop_path();
    let result = path
        .parent()
        .map_or(Ok(()), fs::create_dir_all)
        .and_then(|()| fs::write(path, b"stop\n"));
    match result {
        Ok(()) => {
            println!("stopping");
            ExitCode::SUCCESS
        }
        Err(error) => {
            eprintln!("failed to request shutdown: {error}");
            ExitCode::FAILURE
        }
    }
}

fn default_config_path() -> PathBuf {
    app_data_dir().join("privacyguard.yaml")
}

fn app_data_dir() -> PathBuf {
    env::var_os("APPDATA")
        .map_or_else(|| Path::new(".").to_path_buf(), PathBuf::from)
        .join("PrivacyGuard")
}

fn init_logging() {
    let filter = EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info"));
    let _ = tracing_subscriber::fmt()
        .with_env_filter(filter)
        .without_time()
        .with_target(false)
        .try_init();
}

fn init_agent_logging() -> Result<(), String> {
    const MAX_LOG_BYTES: u64 = 1024 * 1024;
    let directory = app_data_dir();
    fs::create_dir_all(&directory).map_err(|error| error.to_string())?;
    let log_path = directory.join("privacyguard.log");
    let backup_path = directory.join("privacyguard.log.1");
    if log_path
        .metadata()
        .is_ok_and(|metadata| metadata.len() >= MAX_LOG_BYTES)
    {
        if backup_path.exists() {
            fs::remove_file(&backup_path).map_err(|error| error.to_string())?;
        }
        fs::rename(&log_path, &backup_path).map_err(|error| error.to_string())?;
    }
    let file = OpenOptions::new()
        .create(true)
        .append(true)
        .open(log_path)
        .map_err(|error| error.to_string())?;
    let filter = EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info"));
    tracing_subscriber::fmt()
        .with_env_filter(filter)
        .with_ansi(false)
        .with_writer(Mutex::new(file))
        .with_target(false)
        .try_init()
        .map_err(|error| error.to_string())
}
