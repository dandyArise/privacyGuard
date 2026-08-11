#![allow(unsafe_code)]

use std::{mem::size_of, path::Path, ptr, slice, thread, time::Duration};

use windows::{
    Win32::{
        Foundation::{
            CloseHandle, ERROR_SUCCESS, GetLastError, HANDLE, HGLOBAL, HWND, SetLastError,
        },
        System::{
            DataExchange::{
                CloseClipboard, EmptyClipboard, EnumClipboardFormats, GetClipboardData,
                GetClipboardFormatNameW, GetClipboardOwner, GetClipboardSequenceNumber,
                OpenClipboard, RegisterClipboardFormatW, SetClipboardData,
            },
            Memory::{GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock},
            Threading::{
                OpenProcess, PROCESS_NAME_FORMAT, PROCESS_QUERY_LIMITED_INFORMATION,
                QueryFullProcessImageNameW,
            },
        },
        UI::WindowsAndMessaging::GetWindowThreadProcessId,
    },
    core::{PWSTR, w},
};
use zeroize::Zeroizing;

use crate::{
    domain::{CF_UNICODETEXT_ID, ClipboardFormat, ClipboardSnapshot, FormatKind},
    ports::{ClipboardError, ClipboardReader, ClipboardWriter, WriteOutcome},
};

const RETRY_DELAYS_MS: [u64; 5] = [10, 20, 40, 80, 160];
const REGISTERED_FORMAT_START: u32 = 0xC000;

#[derive(Debug, Clone)]
struct RawFormat {
    id: u32,
    bytes: Zeroizing<Vec<u8>>,
}

#[derive(Debug)]
pub struct WindowsClipboard {
    owner: HWND,
    html_id: u32,
    rtf_id: u32,
    last_raw: Option<(u32, Vec<RawFormat>)>,
}

impl WindowsClipboard {
    pub fn new(owner: HWND) -> Result<Self, ClipboardError> {
        let html_id = unsafe { RegisterClipboardFormatW(w!("HTML Format")) };
        let rtf_id = unsafe { RegisterClipboardFormatW(w!("Rich Text Format")) };
        if html_id == 0 || rtf_id == 0 {
            return Err(platform_error("failed to register rich clipboard formats"));
        }
        Ok(Self {
            owner,
            html_id,
            rtf_id,
            last_raw: None,
        })
    }

    fn capture(&mut self, max_bytes: usize) -> Result<ClipboardSnapshot, ClipboardError> {
        let guard = ClipboardGuard::open(self.owner)?;
        let owner_process_id = unsafe { GetClipboardOwner().ok() }.and_then(process_id_for_window);
        let mut formats = Vec::new();
        let mut raw_formats = Vec::new();
        let mut total_bytes = 0usize;
        let mut can_rewrite_safely = true;
        let mut available = Vec::new();
        let mut current = 0;
        loop {
            unsafe { SetLastError(ERROR_SUCCESS) };
            current = unsafe { EnumClipboardFormats(current) };
            if current == 0 {
                let enumeration_error = unsafe { GetLastError() };
                if enumeration_error != ERROR_SUCCESS {
                    return Err(ClipboardError::Platform(format!(
                        "EnumClipboardFormats failed with error {}",
                        enumeration_error.0
                    )));
                }
                break;
            }
            available.push(current);
        }
        let has_unicode_text = available.contains(&CF_UNICODETEXT_ID);
        for current in available {
            // Windows enumerates synthesized CF_TEXT/CF_OEMTEXT alongside CF_UNICODETEXT. Publishing
            // Unicode lets Windows synthesize both consistently after sanitization.
            if has_unicode_text && matches!(current, 1 | 7) {
                continue;
            }
            if !is_safely_cloneable(current) {
                can_rewrite_safely = false;
                continue;
            }
            let raw = match read_global_bytes(current) {
                Ok(raw) => raw,
                Err(ClipboardError::UnsupportedFormat { .. }) => {
                    can_rewrite_safely = false;
                    continue;
                }
                Err(error) => return Err(error),
            };
            total_bytes = total_bytes
                .checked_add(raw.len())
                .ok_or(ClipboardError::TooLarge { limit: max_bytes })?;
            if total_bytes > max_bytes {
                return Err(ClipboardError::TooLarge { limit: max_bytes });
            }
            let kind = if current == CF_UNICODETEXT_ID {
                FormatKind::UnicodeText
            } else if current == self.html_id {
                FormatKind::Html
            } else if current == self.rtf_id {
                FormatKind::Rtf
            } else {
                FormatKind::Opaque {
                    name: registered_format_name(current),
                }
            };
            let domain_bytes = match &kind {
                FormatKind::UnicodeText => decode_unicode_text(&raw)?.as_bytes().to_vec(),
                FormatKind::Html | FormatKind::Rtf => trim_single_nul(raw.as_slice()),
                FormatKind::Opaque { .. } => raw.to_vec(),
            };
            formats.push(ClipboardFormat::new(current, kind, domain_bytes));
            raw_formats.push(RawFormat {
                id: current,
                bytes: raw,
            });
        }
        let sequence = unsafe { GetClipboardSequenceNumber() };
        drop(guard);
        let source_process = owner_process_id.and_then(resolve_process_name);
        self.last_raw = Some((sequence, raw_formats));
        Ok(ClipboardSnapshot {
            sequence,
            source_process,
            formats,
            can_rewrite_safely,
        })
    }
}

impl ClipboardReader for WindowsClipboard {
    fn read_snapshot(&mut self, max_bytes: usize) -> Result<ClipboardSnapshot, ClipboardError> {
        self.capture(max_bytes)
    }
}

impl ClipboardWriter for WindowsClipboard {
    fn write_if_current(
        &mut self,
        expected_sequence: u32,
        formats: &[ClipboardFormat],
    ) -> Result<WriteOutcome, ClipboardError> {
        let output_raw = encode_domain_formats(formats)?;
        let mut output_handles = allocate_raw_formats(&output_raw)?;
        let raw_backup = self
            .last_raw
            .as_ref()
            .filter(|(sequence, _)| *sequence == expected_sequence)
            .map(|(_, formats)| formats.clone())
            .ok_or_else(|| {
                ClipboardError::Platform("missing exact rollback snapshot".to_owned())
            })?;
        let mut backup_handles = allocate_raw_formats(&raw_backup)?;
        let guard = ClipboardGuard::open(self.owner)?;
        let current_sequence = unsafe { GetClipboardSequenceNumber() };
        if current_sequence != expected_sequence {
            return Ok(WriteOutcome::Stale { current_sequence });
        }

        unsafe { EmptyClipboard() }.map_err(|error| ClipboardError::Platform(error.to_string()))?;
        if let Err(error) = publish_all(&mut output_handles) {
            let rollback_result = unsafe { EmptyClipboard() }
                .map_err(|rollback| rollback.to_string())
                .and_then(|()| {
                    publish_all(&mut backup_handles).map_err(|rollback| rollback.to_string())
                });
            if let Err(rollback) = rollback_result {
                return Err(ClipboardError::RollbackFailed(format!(
                    "write error: {error}; rollback error: {rollback}"
                )));
            }
            let new_sequence = unsafe { GetClipboardSequenceNumber() };
            drop(guard);
            self.last_raw = Some((new_sequence, raw_backup));
            return Ok(WriteOutcome::RestoredAfterFailure {
                new_sequence,
                error: error.to_string(),
            });
        }
        let new_sequence = unsafe { GetClipboardSequenceNumber() };
        drop(guard);
        self.last_raw = Some((new_sequence, output_raw));
        Ok(WriteOutcome::Written { new_sequence })
    }
}

#[derive(Debug)]
struct ClipboardGuard;

impl ClipboardGuard {
    fn open(owner: HWND) -> Result<Self, ClipboardError> {
        for (attempt, delay) in RETRY_DELAYS_MS.iter().enumerate() {
            if unsafe { OpenClipboard(Some(owner)) }.is_ok() {
                return Ok(Self);
            }
            if attempt + 1 < RETRY_DELAYS_MS.len() {
                thread::sleep(Duration::from_millis(*delay));
            }
        }
        Err(ClipboardError::Busy)
    }
}

impl Drop for ClipboardGuard {
    fn drop(&mut self) {
        let _ = unsafe { CloseClipboard() };
    }
}

#[derive(Debug)]
struct OwnedGlobal(Option<HGLOBAL>);

impl OwnedGlobal {
    fn from_bytes(bytes: &[u8]) -> Result<Self, ClipboardError> {
        let handle = unsafe { GlobalAlloc(GMEM_MOVEABLE, bytes.len().max(1)) }
            .map_err(|error| ClipboardError::Platform(error.to_string()))?;
        let destination = unsafe { GlobalLock(handle) };
        if destination.is_null() {
            let _ = unsafe { windows::Win32::Foundation::GlobalFree(Some(handle)) };
            return Err(platform_error(
                "GlobalLock failed for allocated clipboard data",
            ));
        }
        unsafe { ptr::copy_nonoverlapping(bytes.as_ptr(), destination.cast::<u8>(), bytes.len()) };
        let _ = unsafe { GlobalUnlock(handle) };
        Ok(Self(Some(handle)))
    }

    fn handle(&self) -> HANDLE {
        HANDLE(self.0.expect("handle is present until transfer").0)
    }

    fn mark_transferred(&mut self) {
        self.0.take().expect("handle transfers only once");
    }
}

impl Drop for OwnedGlobal {
    fn drop(&mut self) {
        if let Some(handle) = self.0.take() {
            let _ = unsafe { windows::Win32::Foundation::GlobalFree(Some(handle)) };
        }
    }
}

fn read_global_bytes(format_id: u32) -> Result<Zeroizing<Vec<u8>>, ClipboardError> {
    let handle = unsafe { GetClipboardData(format_id) }
        .map_err(|error| ClipboardError::Platform(error.to_string()))?;
    let global = HGLOBAL(handle.0);
    let size = unsafe { GlobalSize(global) };
    if size == 0 {
        return Err(ClipboardError::UnsupportedFormat { format_id });
    }
    let source = unsafe { GlobalLock(global) };
    if source.is_null() {
        return Err(platform_error("GlobalLock failed for clipboard data"));
    }
    let bytes =
        Zeroizing::new(unsafe { slice::from_raw_parts(source.cast::<u8>(), size) }.to_vec());
    let _ = unsafe { GlobalUnlock(global) };
    Ok(bytes)
}

fn encode_domain_formats(formats: &[ClipboardFormat]) -> Result<Vec<RawFormat>, ClipboardError> {
    formats
        .iter()
        .map(|format| {
            let bytes = encode_domain_format(format)?;
            Ok(RawFormat {
                id: format.id,
                bytes,
            })
        })
        .collect()
}

fn encode_domain_format(format: &ClipboardFormat) -> Result<Zeroizing<Vec<u8>>, ClipboardError> {
    let bytes = match &format.kind {
        FormatKind::UnicodeText => encode_unicode_text(format.text().map_err(|error| {
            ClipboardError::InvalidData(format!("invalid internal text: {error}"))
        })?),
        FormatKind::Html | FormatKind::Rtf => with_terminal_nul(format.bytes.as_slice()),
        FormatKind::Opaque { .. } => format.bytes.to_vec(),
    };
    Ok(Zeroizing::new(bytes))
}

fn allocate_raw_formats(raw: &[RawFormat]) -> Result<Vec<(u32, OwnedGlobal)>, ClipboardError> {
    raw.iter()
        .map(|format| Ok((format.id, OwnedGlobal::from_bytes(&format.bytes)?)))
        .collect()
}

fn publish_all(handles: &mut [(u32, OwnedGlobal)]) -> Result<(), ClipboardError> {
    for (format_id, owned) in handles {
        if let Err(error) = unsafe { SetClipboardData(*format_id, Some(owned.handle())) } {
            return Err(ClipboardError::Platform(error.to_string()));
        }
        owned.mark_transferred();
    }
    Ok(())
}

fn is_safely_cloneable(format_id: u32) -> bool {
    matches!(
        format_id,
        1 | 4 | 5 | 6 | 7 | 8 | 11 | 12 | 13 | 15 | 16 | 17
    ) || format_id >= REGISTERED_FORMAT_START
}

fn registered_format_name(format_id: u32) -> Option<String> {
    if format_id < REGISTERED_FORMAT_START {
        return None;
    }
    let mut buffer = [0u16; 256];
    let length = unsafe { GetClipboardFormatNameW(format_id, &mut buffer) };
    usize::try_from(length)
        .ok()
        .filter(|length| *length > 0)
        .map(|length| String::from_utf16_lossy(&buffer[..length]))
}

fn decode_unicode_text(raw: &[u8]) -> Result<Zeroizing<String>, ClipboardError> {
    if !raw.len().is_multiple_of(size_of::<u16>()) {
        return Err(ClipboardError::InvalidData(
            "CF_UNICODETEXT has an odd byte length".to_owned(),
        ));
    }
    let units = Zeroizing::new(
        raw.chunks_exact(2)
            .map(|pair| u16::from_le_bytes([pair[0], pair[1]]))
            .take_while(|unit| *unit != 0)
            .collect::<Vec<u16>>(),
    );
    String::from_utf16(&units)
        .map(Zeroizing::new)
        .map_err(|error| ClipboardError::InvalidData(format!("invalid UTF-16: {error}")))
}

fn encode_unicode_text(text: &str) -> Vec<u8> {
    text.encode_utf16()
        .chain([0])
        .flat_map(u16::to_le_bytes)
        .collect()
}

fn trim_single_nul(bytes: &[u8]) -> Vec<u8> {
    let mut bytes = bytes.to_vec();
    if bytes.last() == Some(&0) {
        bytes.pop();
    }
    bytes
}

fn with_terminal_nul(bytes: &[u8]) -> Vec<u8> {
    let mut output = bytes.to_vec();
    if output.last() != Some(&0) {
        output.push(0);
    }
    output
}

fn process_id_for_window(owner: HWND) -> Option<u32> {
    let mut process_id = 0;
    unsafe { GetWindowThreadProcessId(owner, Some(&raw mut process_id)) };
    (process_id != 0).then_some(process_id)
}

fn resolve_process_name(process_id: u32) -> Option<String> {
    let process =
        unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, process_id) }.ok()?;
    let mut buffer = vec![0u16; 32_768];
    let mut size = u32::try_from(buffer.len()).expect("process path buffer length fits u32");
    let result = unsafe {
        QueryFullProcessImageNameW(
            process,
            PROCESS_NAME_FORMAT(0),
            PWSTR(buffer.as_mut_ptr()),
            &raw mut size,
        )
    };
    let _ = unsafe { CloseHandle(process) };
    result.ok()?;
    Path::new(&String::from_utf16_lossy(&buffer[..size as usize]))
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
}

fn platform_error(message: &str) -> ClipboardError {
    ClipboardError::Platform(message.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn opaque_binary_formats_are_byte_exact() {
        let format =
            ClipboardFormat::new(8, FormatKind::Opaque { name: None }, vec![0, 1, 2, 0, 255]);
        assert_eq!(
            encode_domain_format(&format).unwrap().as_slice(),
            [0, 1, 2, 0, 255]
        );
    }

    #[test]
    fn registered_text_formats_receive_one_terminal_nul() {
        let format = ClipboardFormat::new(50_000, FormatKind::Rtf, b"{\\rtf1 ok}".to_vec());
        assert_eq!(
            encode_domain_format(&format).unwrap().as_slice(),
            b"{\\rtf1 ok}\0"
        );
    }
}
