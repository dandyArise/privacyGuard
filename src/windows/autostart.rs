#![allow(unsafe_code)]

use std::{
    env,
    ffi::{OsStr, c_void},
    mem::size_of,
    os::windows::ffi::OsStrExt,
    path::{Path, PathBuf},
};

use windows::{
    Win32::{
        Foundation::{ERROR_FILE_NOT_FOUND, ERROR_SUCCESS},
        System::Registry::{HKEY_CURRENT_USER, REG_SZ, RegDeleteKeyValueW, RegSetKeyValueW},
    },
    core::w,
};

const RUN_KEY: windows::core::PCWSTR = w!("Software\\Microsoft\\Windows\\CurrentVersion\\Run");
const VALUE_NAME: windows::core::PCWSTR = w!("PrivacyGuard");

pub fn install(config_path: &Path) -> Result<(), String> {
    let executable = agent_executable()?;
    let wide = quoted_command(&executable, config_path);
    let byte_length = u32::try_from(wide.len() * size_of::<u16>())
        .map_err(|_| "autostart command is too long".to_owned())?;
    let status = unsafe {
        RegSetKeyValueW(
            HKEY_CURRENT_USER,
            RUN_KEY,
            VALUE_NAME,
            REG_SZ.0,
            Some(wide.as_ptr().cast::<c_void>()),
            byte_length,
        )
    };
    if status != ERROR_SUCCESS {
        return Err(format!("registry error {}", status.0));
    }
    Ok(())
}

fn agent_executable() -> Result<PathBuf, String> {
    let current = env::current_exe().map_err(|error| error.to_string())?;
    if current
        .file_stem()
        .is_some_and(|name| name.eq_ignore_ascii_case("privacyguard-agent"))
    {
        return Ok(current);
    }
    let agent = current
        .parent()
        .ok_or_else(|| "current executable has no parent directory".to_owned())?
        .join("privacyguard-agent.exe");
    if !agent.is_file() {
        return Err(format!(
            "GUI agent executable is missing next to the CLI: {}",
            agent.display()
        ));
    }
    Ok(agent)
}

fn quoted_command(executable: &Path, config_path: &Path) -> Vec<u16> {
    let mut command = Vec::new();
    push_quoted(&mut command, executable.as_os_str());
    command.extend(OsStr::new(" --config ").encode_wide());
    push_quoted(&mut command, config_path.as_os_str());
    command.push(0);
    command
}

fn push_quoted(output: &mut Vec<u16>, value: &OsStr) {
    output.push(u16::from(b'"'));
    output.extend(value.encode_wide());
    output.push(u16::from(b'"'));
}

pub fn remove() -> Result<(), String> {
    let status = unsafe { RegDeleteKeyValueW(HKEY_CURRENT_USER, RUN_KEY, VALUE_NAME) };
    if status == ERROR_SUCCESS || status == ERROR_FILE_NOT_FOUND {
        Ok(())
    } else {
        Err(format!("registry error {}", status.0))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn autostart_command_quotes_unicode_paths_without_lossy_conversion() {
        let command = quoted_command(
            Path::new(r"C:\Program Files\Confidentialité\privacyguard-agent.exe"),
            Path::new(r"C:\Users\Élodie\privacy guard.yaml"),
        );
        let decoded = String::from_utf16(&command[..command.len() - 1]).unwrap();
        assert_eq!(
            decoded,
            "\"C:\\Program Files\\Confidentialité\\privacyguard-agent.exe\" --config \"C:\\Users\\Élodie\\privacy guard.yaml\""
        );
    }
}
