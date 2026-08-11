#![allow(unsafe_code)]

use std::{
    collections::VecDeque,
    ffi::c_void,
    mem::size_of,
    panic::{AssertUnwindSafe, catch_unwind},
    path::Path,
    sync::{
        Arc, Condvar, Mutex, OnceLock,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    thread,
};

use thiserror::Error;
use tracing::{error, info, warn};
use windows::{
    Win32::{
        Foundation::{
            CloseHandle, ERROR_ALREADY_EXISTS, GetLastError, HANDLE, HINSTANCE, HWND, LPARAM,
            LRESULT, POINT, WPARAM,
        },
        System::{
            DataExchange::{AddClipboardFormatListener, RemoveClipboardFormatListener},
            LibraryLoader::GetModuleHandleW,
            Threading::{CreateMutexW, MUTEX_ALL_ACCESS, OpenMutexW},
        },
        UI::{
            Shell::{
                NIF_ICON, NIF_INFO, NIF_MESSAGE, NIF_TIP, NIIF_WARNING, NIM_ADD, NIM_DELETE,
                NIM_MODIFY, NOTIFYICONDATAW, Shell_NotifyIconW,
            },
            WindowsAndMessaging::{
                AppendMenuW, CW_USEDEFAULT, CreatePopupMenu, CreateWindowExW, DefWindowProcW,
                DestroyMenu, DestroyWindow, DispatchMessageW, GetCursorPos, GetMessageW,
                IDI_SHIELD, KillTimer, LoadIconW, MF_DISABLED, MF_SEPARATOR, MF_STRING, MSG,
                PostMessageW, PostQuitMessage, RegisterClassExW, SetForegroundWindow, SetTimer,
                TPM_RIGHTBUTTON, TrackPopupMenu, TranslateMessage, WINDOW_EX_STYLE, WINDOW_STYLE,
                WM_APP, WM_CLIPBOARDUPDATE, WM_COMMAND, WM_CREATE, WM_DESTROY, WM_LBUTTONUP,
                WM_NCCREATE, WM_RBUTTONUP, WM_TIMER, WNDCLASSEXW,
            },
        },
    },
    core::{PCWSTR, w},
};

use crate::{
    config::{Config, ConfigError},
    engine::{Engine, EngineOutcome},
    pipeline::SanitizationPipeline,
    ports::ClipboardError,
};

use super::{autostart, clipboard::WindowsClipboard, pause_path, ready_path, stop_path};

const INSTANCE_MUTEX: PCWSTR = w!("Local\\PrivacyGuard.Singleton");
const CLASS_NAME: PCWSTR = w!("PrivacyGuard.MessageWindow");
const TRAY_CALLBACK: u32 = WM_APP + 1;
const WORKER_RESULT: u32 = WM_APP + 2;
const WORKER_FATAL: u32 = WM_APP + 3;
const WORKER_STOPPED: u32 = WM_APP + 4;
const TIMER_ID: usize = 1;
const MENU_TOGGLE_PAUSE: usize = 1001;
const MENU_UNDO: usize = 1002;
const MENU_QUIT: usize = 1003;

static SHARED: OnceLock<Arc<Shared>> = OnceLock::new();

#[derive(Debug, Error)]
pub enum AppError {
    #[error(transparent)]
    Config(#[from] ConfigError),
    #[error("another PrivacyGuard instance is already running")]
    AlreadyRunning,
    #[error("Win32 initialization failed: {0}")]
    Windows(String),
}

#[derive(Debug, Clone, Copy)]
enum Command {
    Undo,
    Stop,
}

#[derive(Debug, Default)]
struct WorkState {
    process_latest: bool,
    commands: VecDeque<Command>,
    stopping: bool,
}

#[derive(Debug)]
struct Shared {
    work: Mutex<WorkState>,
    wake_worker: Condvar,
    results: Mutex<VecDeque<Result<EngineOutcome, String>>>,
    paused: AtomicBool,
    undo_available: AtomicBool,
}

impl Shared {
    fn new(paused: bool) -> Self {
        Self {
            work: Mutex::new(WorkState::default()),
            wake_worker: Condvar::new(),
            results: Mutex::new(VecDeque::with_capacity(16)),
            paused: AtomicBool::new(paused),
            undo_available: AtomicBool::new(false),
        }
    }

    fn signal_process(&self) {
        let mut state = self.work.lock().expect("work mutex poisoned");
        state.process_latest = true;
        self.wake_worker.notify_one();
    }

    fn command(&self, command: Command) {
        let mut state = self.work.lock().expect("work mutex poisoned");
        if matches!(command, Command::Stop) {
            state.stopping = true;
        } else if state.commands.len() < 8 {
            state.commands.push_back(command);
        }
        self.wake_worker.notify_one();
    }

    fn next_work(&self) -> CommandOrProcess {
        let mut state = self.work.lock().expect("work mutex poisoned");
        while !state.stopping && !state.process_latest && state.commands.is_empty() {
            state = self.wake_worker.wait(state).expect("work mutex poisoned");
        }
        if state.stopping {
            return CommandOrProcess::Command(Command::Stop);
        }
        if let Some(command) = state.commands.pop_front() {
            CommandOrProcess::Command(command)
        } else {
            state.process_latest = false;
            CommandOrProcess::Process
        }
    }

    fn push_result(&self, result: Result<EngineOutcome, String>) {
        match &result {
            Ok(EngineOutcome::Written { .. } | EngineOutcome::UndoRestored { .. }) => {
                self.undo_available.store(true, Ordering::Release);
            }
            Ok(
                EngineOutcome::NoChange(_)
                | EngineOutcome::Preserved { .. }
                | EngineOutcome::IgnoredApplication
                | EngineOutcome::WriteRestored { .. }
                | EngineOutcome::UndoWritten { .. }
                | EngineOutcome::UndoUnavailable,
            ) => {
                self.undo_available.store(false, Ordering::Release);
            }
            _ => {}
        }
        let mut results = self.results.lock().expect("result mutex poisoned");
        if results.len() == 16 {
            results.pop_front();
        }
        results.push_back(result);
    }
}

enum CommandOrProcess {
    Command(Command),
    Process,
}

type WorkerReady = mpsc::Receiver<Result<(), String>>;
type WorkerHandle = thread::JoinHandle<()>;

pub fn run(config_path: &Path) -> Result<(), AppError> {
    let instance = InstanceGuard::acquire()?;
    let _ = std::fs::remove_file(stop_path());
    let _ = std::fs::remove_file(ready_path());
    let config = Config::load(config_path)?;
    if config.start_with_windows {
        autostart::install(config_path).map_err(AppError::Windows)?;
    }
    let shared = Arc::new(Shared::new(pause_path().exists()));
    SHARED
        .set(Arc::clone(&shared))
        .map_err(|_| AppError::Windows("application state initialized twice".to_owned()))?;

    let module =
        unsafe { GetModuleHandleW(None) }.map_err(|error| AppError::Windows(error.to_string()))?;
    register_window_class(HINSTANCE(module.0))?;
    let hwnd = unsafe {
        CreateWindowExW(
            WINDOW_EX_STYLE(0),
            CLASS_NAME,
            w!("PrivacyGuard"),
            WINDOW_STYLE(0),
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            0,
            0,
            None,
            None,
            Some(HINSTANCE(module.0)),
            Some(Arc::as_ptr(&shared).cast::<c_void>()),
        )
    }
    .map_err(|error| AppError::Windows(error.to_string()))?;

    unsafe { AddClipboardFormatListener(hwnd) }
        .map_err(|error| AppError::Windows(error.to_string()))?;
    if unsafe { SetTimer(Some(hwnd), TIMER_ID, 500, None) } == 0 {
        return Err(AppError::Windows("SetTimer failed".to_owned()));
    }
    add_tray_icon(hwnd)?;

    let (worker, ready_receiver) = spawn_worker(hwnd, Arc::clone(&shared), config)?;

    if let Err(message) = ready_receiver
        .recv()
        .map_err(|error| AppError::Windows(error.to_string()))?
    {
        let _ = unsafe { DestroyWindow(hwnd) };
        let _ = worker.join();
        return Err(AppError::Windows(message));
    }
    let ready = match ReadyGuard::create() {
        Ok(ready) => ready,
        Err(error) => {
            shared.command(Command::Stop);
            let _ = worker.join();
            let _ = unsafe { DestroyWindow(hwnd) };
            return Err(error);
        }
    };

    info!("PrivacyGuard started");
    let mut message = MSG::default();
    let message_error = loop {
        let message_result = unsafe { GetMessageW(&raw mut message, None, 0, 0) };
        if message_result.0 == -1 {
            break Some(AppError::Windows("GetMessageW failed".to_owned()));
        }
        if message_result.0 == 0 {
            break None;
        }
        unsafe {
            let _ = TranslateMessage(&raw const message);
            DispatchMessageW(&raw const message);
        }
    };

    shared.command(Command::Stop);
    if worker.join().is_err() {
        error!("worker thread panicked during shutdown");
    }
    if message_error.is_some() {
        let _ = unsafe { DestroyWindow(hwnd) };
    }
    drop(ready);
    drop(instance);
    message_error.map_or(Ok(()), Err)
}

fn spawn_worker(
    hwnd: HWND,
    shared: Arc<Shared>,
    config: Config,
) -> Result<(WorkerHandle, WorkerReady), AppError> {
    let worker_hwnd = hwnd.0 as isize;
    let (ready_sender, ready_receiver) = mpsc::sync_channel(1);
    let worker = thread::Builder::new()
        .name("privacyguard-worker".to_owned())
        .spawn(move || {
            let worker_hwnd = HWND(worker_hwnd as *mut c_void);
            let backend = match WindowsClipboard::new(worker_hwnd) {
                Ok(backend) => {
                    let _ = ready_sender.send(Ok(()));
                    backend
                }
                Err(error) => {
                    let message = error.to_string();
                    let _ = ready_sender.send(Err(message.clone()));
                    shared.push_result(Err(message));
                    let _ = unsafe {
                        PostMessageW(Some(worker_hwnd), WORKER_FATAL, WPARAM(0), LPARAM(0))
                    };
                    return;
                }
            };
            match catch_unwind(AssertUnwindSafe(|| {
                worker_loop(worker_hwnd, &shared, config, backend)
            })) {
                Ok(WorkerExit::Stopped) => {
                    let _ = unsafe {
                        PostMessageW(Some(worker_hwnd), WORKER_STOPPED, WPARAM(0), LPARAM(0))
                    };
                }
                Ok(WorkerExit::Fatal) => {
                    let _ = unsafe {
                        PostMessageW(Some(worker_hwnd), WORKER_FATAL, WPARAM(0), LPARAM(0))
                    };
                }
                Err(_) => {
                    shared.push_result(Err("worker thread panicked".to_owned()));
                    let _ = unsafe {
                        PostMessageW(Some(worker_hwnd), WORKER_FATAL, WPARAM(0), LPARAM(0))
                    };
                }
            }
        })
        .map_err(|error| AppError::Windows(error.to_string()))?;
    Ok((worker, ready_receiver))
}

pub fn is_running() -> bool {
    let result = unsafe { OpenMutexW(MUTEX_ALL_ACCESS, false, INSTANCE_MUTEX) };
    match result {
        Ok(handle) => {
            let _ = unsafe { CloseHandle(handle) };
            ready_path().exists()
        }
        Err(_) => false,
    }
}

fn register_window_class(instance: HINSTANCE) -> Result<(), AppError> {
    let class = WNDCLASSEXW {
        cbSize: u32::try_from(size_of::<WNDCLASSEXW>()).expect("WNDCLASSEXW size fits u32"),
        lpfnWndProc: Some(window_proc),
        hInstance: instance,
        lpszClassName: CLASS_NAME,
        ..WNDCLASSEXW::default()
    };
    if unsafe { RegisterClassExW(&raw const class) } == 0 {
        return Err(AppError::Windows("RegisterClassExW failed".to_owned()));
    }
    Ok(())
}

unsafe extern "system" fn window_proc(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match message {
        WM_NCCREATE => LRESULT(1),
        WM_CREATE => LRESULT(0),
        WM_CLIPBOARDUPDATE => {
            if let Some(shared) = SHARED.get() {
                shared.signal_process();
            }
            LRESULT(0)
        }
        WM_COMMAND => {
            handle_menu_command(wparam.0 & 0xffff);
            LRESULT(0)
        }
        WM_TIMER if wparam.0 == TIMER_ID => {
            if stop_path().exists() {
                let _ = std::fs::remove_file(stop_path());
                begin_shutdown();
                return LRESULT(0);
            }
            sync_pause_file();
            LRESULT(0)
        }
        TRAY_CALLBACK => {
            let mouse_message = u32::from(u16::from_le_bytes(
                lparam.0.to_le_bytes()[..2]
                    .try_into()
                    .expect("two low LPARAM bytes are present"),
            ));
            if matches!(mouse_message, WM_RBUTTONUP | WM_LBUTTONUP) {
                show_tray_menu(hwnd);
            }
            LRESULT(0)
        }
        WORKER_RESULT => {
            drain_results(hwnd);
            LRESULT(0)
        }
        WORKER_FATAL => {
            drain_results(hwnd);
            let _ = unsafe { DestroyWindow(hwnd) };
            LRESULT(0)
        }
        WORKER_STOPPED => {
            let _ = unsafe { DestroyWindow(hwnd) };
            LRESULT(0)
        }
        WM_DESTROY => {
            let _ = unsafe { RemoveClipboardFormatListener(hwnd) };
            let _ = unsafe { KillTimer(Some(hwnd), TIMER_ID) };
            remove_tray_icon(hwnd);
            unsafe { PostQuitMessage(0) };
            LRESULT(0)
        }
        _ => unsafe { DefWindowProcW(hwnd, message, wparam, lparam) },
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum WorkerExit {
    Stopped,
    Fatal,
}

fn worker_loop(
    hwnd: HWND,
    shared: &Arc<Shared>,
    config: Config,
    backend: WindowsClipboard,
) -> WorkerExit {
    let mut engine = Engine::new(backend, SanitizationPipeline::new(config));
    loop {
        let result = match shared.next_work() {
            CommandOrProcess::Command(Command::Stop) => return WorkerExit::Stopped,
            CommandOrProcess::Command(Command::Undo) => engine.undo(),
            CommandOrProcess::Process => {
                engine.set_paused(shared.paused.load(Ordering::Acquire));
                engine.process_latest()
            }
        };
        if matches!(&result, Err(ClipboardError::RollbackFailed(_))) {
            shared.push_result(result.map_err(|error| error.to_string()));
            return WorkerExit::Fatal;
        }
        shared.push_result(result.map_err(|error| error.to_string()));
        let _ = unsafe { PostMessageW(Some(hwnd), WORKER_RESULT, WPARAM(0), LPARAM(0)) };
    }
}

fn handle_menu_command(command: usize) {
    let Some(shared) = SHARED.get() else { return };
    match command {
        MENU_TOGGLE_PAUSE => {
            let paused = !shared.paused.load(Ordering::Acquire);
            shared.paused.store(paused, Ordering::Release);
            if paused {
                if let Some(parent) = pause_path().parent() {
                    let _ = std::fs::create_dir_all(parent);
                }
                let _ = std::fs::write(pause_path(), b"paused\n");
            } else {
                let _ = std::fs::remove_file(pause_path());
            }
            info!(paused, "pause state changed");
        }
        MENU_UNDO => shared.command(Command::Undo),
        MENU_QUIT => {
            begin_shutdown();
        }
        _ => {}
    }
}

fn begin_shutdown() {
    if let Some(shared) = SHARED.get() {
        shared.command(Command::Stop);
    }
}

fn sync_pause_file() {
    if let Some(shared) = SHARED.get() {
        shared
            .paused
            .store(pause_path().exists(), Ordering::Release);
    }
}

fn drain_results(hwnd: HWND) {
    let Some(shared) = SHARED.get() else { return };
    let mut results = shared.results.lock().expect("result mutex poisoned");
    while let Some(result) = results.pop_front() {
        match result {
            Ok(EngineOutcome::Written { report, .. }) => {
                if report.has_findings() {
                    notify_findings(hwnd, report.findings.len());
                    warn!(
                        finding_categories = report.findings.len(),
                        cleaned_urls = report.cleaned_urls,
                        removed_invisibles = report.removed_invisible_characters,
                        "clipboard sanitized; sensitive patterns were detected"
                    );
                } else {
                    info!(
                        cleaned_urls = report.cleaned_urls,
                        removed_invisibles = report.removed_invisible_characters,
                        "clipboard sanitized"
                    );
                }
            }
            Ok(EngineOutcome::NoChange(report)) if report.has_findings() => {
                notify_findings(hwnd, report.findings.len());
                warn!(
                    finding_categories = report.findings.len(),
                    "sensitive clipboard patterns detected; content was not modified"
                );
            }
            Ok(EngineOutcome::WriteRestored { sequence, error }) => warn!(
                sequence,
                error = %error,
                "clipboard write failed; the exact original snapshot was restored"
            ),
            Ok(EngineOutcome::UndoRestored { sequence, error }) => warn!(
                sequence,
                error = %error,
                "Undo write failed; sanitized clipboard was restored and Undo remains available"
            ),
            Ok(EngineOutcome::Preserved { reason, .. }) => {
                warn!(?reason, "clipboard preserved without mutation");
            }
            Ok(EngineOutcome::Stale) => info!("obsolete clipboard result discarded"),
            Ok(_) => {}
            Err(message) => error!(error = %message, "clipboard processing failed"),
        }
    }
}

fn notify_findings(hwnd: HWND, category_count: usize) {
    let mut data = NOTIFYICONDATAW {
        cbSize: u32::try_from(size_of::<NOTIFYICONDATAW>()).expect("NOTIFYICONDATAW size fits u32"),
        hWnd: hwnd,
        uID: 1,
        uFlags: NIF_INFO,
        dwInfoFlags: NIIF_WARNING,
        ..NOTIFYICONDATAW::default()
    };
    copy_wide("PrivacyGuard", &mut data.szInfoTitle);
    copy_wide(
        &format!("{category_count} catégorie(s) sensible(s) détectée(s) dans le presse-papiers."),
        &mut data.szInfo,
    );
    let _ = unsafe { Shell_NotifyIconW(NIM_MODIFY, &raw const data) };
}

fn add_tray_icon(hwnd: HWND) -> Result<(), AppError> {
    let icon = unsafe { LoadIconW(None, IDI_SHIELD) }
        .map_err(|error| AppError::Windows(error.to_string()))?;
    let mut data = NOTIFYICONDATAW {
        cbSize: u32::try_from(size_of::<NOTIFYICONDATAW>()).expect("NOTIFYICONDATAW size fits u32"),
        hWnd: hwnd,
        uID: 1,
        uFlags: NIF_MESSAGE | NIF_ICON | NIF_TIP,
        uCallbackMessage: TRAY_CALLBACK,
        hIcon: icon,
        ..NOTIFYICONDATAW::default()
    };
    copy_wide("PrivacyGuard — actif", &mut data.szTip);
    if !unsafe { Shell_NotifyIconW(NIM_ADD, &raw const data) }.as_bool() {
        return Err(AppError::Windows(
            "Shell_NotifyIconW(NIM_ADD) failed".to_owned(),
        ));
    }
    Ok(())
}

fn remove_tray_icon(hwnd: HWND) {
    let data = NOTIFYICONDATAW {
        cbSize: u32::try_from(size_of::<NOTIFYICONDATAW>()).expect("NOTIFYICONDATAW size fits u32"),
        hWnd: hwnd,
        uID: 1,
        ..NOTIFYICONDATAW::default()
    };
    let _ = unsafe { Shell_NotifyIconW(NIM_DELETE, &raw const data) };
}

fn show_tray_menu(hwnd: HWND) {
    let Some(shared) = SHARED.get() else { return };
    let Ok(menu) = (unsafe { CreatePopupMenu() }) else {
        return;
    };
    let pause_label = if shared.paused.load(Ordering::Acquire) {
        w!("Reprendre")
    } else {
        w!("Mettre en pause")
    };
    unsafe {
        let _ = AppendMenuW(menu, MF_STRING | MF_DISABLED, 0, w!("Mode : standard"));
        let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
        let _ = AppendMenuW(menu, MF_STRING, MENU_TOGGLE_PAUSE, pause_label);
        let undo_flags = if shared.undo_available.load(Ordering::Acquire) {
            MF_STRING
        } else {
            MF_STRING | MF_DISABLED
        };
        let _ = AppendMenuW(
            menu,
            undo_flags,
            MENU_UNDO,
            w!("Annuler le dernier nettoyage"),
        );
        let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
        let _ = AppendMenuW(menu, MF_STRING, MENU_QUIT, w!("Quitter"));
        let mut point = POINT::default();
        let _ = GetCursorPos(&raw mut point);
        let _ = SetForegroundWindow(hwnd);
        let _ = TrackPopupMenu(menu, TPM_RIGHTBUTTON, point.x, point.y, Some(0), hwnd, None);
        let _ = DestroyMenu(menu);
    }
}

fn copy_wide<const N: usize>(text: &str, destination: &mut [u16; N]) {
    for (target, source) in destination.iter_mut().zip(text.encode_utf16().chain([0])) {
        *target = source;
    }
}

#[derive(Debug)]
struct InstanceGuard(HANDLE);

impl InstanceGuard {
    fn acquire() -> Result<Self, AppError> {
        let handle = unsafe { CreateMutexW(None, false, INSTANCE_MUTEX) }
            .map_err(|error| AppError::Windows(error.to_string()))?;
        if unsafe { GetLastError() } == ERROR_ALREADY_EXISTS {
            let _ = unsafe { CloseHandle(handle) };
            return Err(AppError::AlreadyRunning);
        }
        Ok(Self(handle))
    }
}

impl Drop for InstanceGuard {
    fn drop(&mut self) {
        let _ = unsafe { CloseHandle(self.0) };
    }
}

#[derive(Debug)]
struct ReadyGuard;

impl ReadyGuard {
    fn create() -> Result<Self, AppError> {
        let path = ready_path();
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)
                .map_err(|error| AppError::Windows(error.to_string()))?;
        }
        std::fs::write(path, b"ready\n").map_err(|error| AppError::Windows(error.to_string()))?;
        Ok(Self)
    }
}

impl Drop for ReadyGuard {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(ready_path());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stop_cannot_be_dropped_by_a_full_command_queue() {
        let shared = Shared::new(false);
        for _ in 0..8 {
            shared.command(Command::Undo);
        }
        shared.command(Command::Stop);
        assert!(matches!(
            shared.next_work(),
            CommandOrProcess::Command(Command::Stop)
        ));
    }
}
