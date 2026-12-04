//! Windows: qué app tiene el foco. Un hook de eventos del sistema avisa cada
//! vez que cambia la ventana activa (sin sondeo) y guardamos la última que no
//! es de Coma, porque al hacer clic en Coma el foco pasa a su propia ventana.

use std::ffi::c_void;
use std::sync::atomic::{AtomicIsize, Ordering};

use windows::core::PCWSTR;
use windows::Win32::Foundation::{CloseHandle, HWND, RECT};
use windows::Win32::Storage::FileSystem::{GetFileVersionInfoSizeW, GetFileVersionInfoW, VerQueryValueW};
use windows::Win32::System::Threading::{
    GetCurrentProcessId, OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows::Win32::UI::Accessibility::{SetWinEventHook, HWINEVENTHOOK};
use windows::Win32::UI::WindowsAndMessaging::{
    GetClassNameW, GetForegroundWindow, GetWindowRect, GetWindowTextLengthW, GetWindowTextW, GetWindowThreadProcessId, IsWindow,
    IsWindowVisible, EVENT_SYSTEM_FOREGROUND, WINEVENT_OUTOFCONTEXT, WINEVENT_SKIPOWNPROCESS,
};
use windows::Win32::Graphics::Gdi::{GetMonitorInfoW, MonitorFromWindow, MONITORINFO, MONITOR_DEFAULTTONEAREST};

use super::{ActiveApp, ForegroundSensor, WindowId};

static LAST: AtomicIsize = AtomicIsize::new(0);
static LISTENER: std::sync::OnceLock<Box<dyn Fn() + Send + Sync>> = std::sync::OnceLock::new();

unsafe extern "system" fn on_foreground(
    _hook: HWINEVENTHOOK,
    _event: u32,
    hwnd: HWND,
    _id_object: i32,
    _id_child: i32,
    _thread: u32,
    _time: u32,
) {
    if !hwnd.is_invalid() && !is_ours(hwnd) {
        LAST.store(hwnd.0 as isize, Ordering::Relaxed);
        if let Some(f) = LISTENER.get() {
            f();
        }
    }
}

fn is_ours(hwnd: HWND) -> bool {
    let mut pid = 0u32;
    unsafe { GetWindowThreadProcessId(hwnd, Some(&mut pid)) };
    pid == unsafe { GetCurrentProcessId() }
}

pub struct WindowsForeground;

impl WindowsForeground {
    /// Se llama una vez desde el hilo principal, que ya tiene bucle de mensajes.
    pub fn install() -> Self {
        let current = unsafe { GetForegroundWindow() };
        if !current.is_invalid() && !is_ours(current) {
            LAST.store(current.0 as isize, Ordering::Relaxed);
        }
        let hook = unsafe {
            SetWinEventHook(
                EVENT_SYSTEM_FOREGROUND,
                EVENT_SYSTEM_FOREGROUND,
                None,
                Some(on_foreground),
                0,
                0,
                WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS,
            )
        };
        if hook.is_invalid() {
            eprintln!("no se pudo vigilar la ventana activa");
        }
        Self
    }
}

impl ForegroundSensor for WindowsForeground {
    fn on_change(&self, f: Box<dyn Fn() + Send + Sync>) {
        let _ = LISTENER.set(f);
    }

    fn active(&self) -> Option<ActiveApp> {
        describe(HWND(LAST.load(Ordering::Relaxed) as *mut c_void))
    }
}

#[cfg(test)]
pub(super) fn remember(hwnd: HWND) {
    LAST.store(hwnd.0 as isize, Ordering::Relaxed);
}

pub(super) fn inspect_target(id: WindowId) -> Option<ActiveApp> {
    if LAST.load(Ordering::Relaxed) != id.hwnd {
        return None;
    }
    describe(HWND(id.hwnd as *mut c_void))
}

fn describe(hwnd: HWND) -> Option<ActiveApp> {
    if hwnd.is_invalid() || !unsafe { IsWindow(Some(hwnd)) }.as_bool() || !unsafe { IsWindowVisible(hwnd) }.as_bool() {
        return None;
    }
    let title = window_title(hwnd);
    let mut pid = 0u32;
    unsafe { GetWindowThreadProcessId(hwnd, Some(&mut pid)) };
    if pid == 0 || pid == unsafe { GetCurrentProcessId() } {
        return None;
    }
    let exe = process_path(pid)?;
    let name = cached_name(&exe).unwrap_or_else(|| {
        std::path::Path::new(&exe)
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default()
    });
    let process = std::path::Path::new(&exe)
        .file_name()
        .map(|s| s.to_string_lossy().to_lowercase())
        .unwrap_or_default();
    let window = (!title.is_empty() && !process.is_empty()).then_some(WindowId { hwnd: hwnd.0 as isize, pid });
    Some(ActiveApp { name, process, title, window, fullscreen: is_fullscreen(hwnd) })
}

fn window_title(hwnd: HWND) -> String {
    let len = unsafe { GetWindowTextLengthW(hwnd) };
    if len <= 0 {
        return String::new();
    }
    // Deja espacio para detectar que el título creció entre las dos lecturas:
    // una marca de navegación privada podría estar justo en el sufijo truncado.
    let mut buf = vec![0u16; len as usize + 2];
    let n = unsafe { GetWindowTextW(hwnd, &mut buf) };
    if n > len {
        return String::new();
    }
    String::from_utf16_lossy(&buf[..n.max(0) as usize])
}

fn process_path(pid: u32) -> Option<String> {
    let handle = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) }.ok()?;
    let mut buf = vec![0u16; 1024];
    let mut len = buf.len() as u32;
    let ok = unsafe {
        QueryFullProcessImageNameW(handle, PROCESS_NAME_WIN32, windows::core::PWSTR(buf.as_mut_ptr()), &mut len)
    };
    unsafe {
        let _ = CloseHandle(handle);
    }
    ok.ok()?;
    Some(String::from_utf16_lossy(&buf[..len as usize]))
}

/// Leer la información de versión cuesta unos milisegundos de disco: se
/// recuerda por ejecutable, que no cambia mientras la app está abierta.
fn cached_name(exe: &str) -> Option<String> {
    static CACHE: std::sync::Mutex<Option<std::collections::HashMap<String, Option<String>>>> =
        std::sync::Mutex::new(None);
    let mut cache = CACHE.lock().ok()?;
    let map = cache.get_or_insert_with(Default::default);
    map.entry(exe.to_string()).or_insert_with(|| friendly_name(exe)).clone()
}

/// El nombre que la app declara de sí misma ("Visual Studio Code" en vez de
/// "Code"), sacado de la información de versión del ejecutable.
fn friendly_name(exe: &str) -> Option<String> {
    let wide: Vec<u16> = exe.encode_utf16().chain(Some(0)).collect();
    let path = PCWSTR(wide.as_ptr());
    let size = unsafe { GetFileVersionInfoSizeW(path, None) };
    if size == 0 {
        return None;
    }
    let mut data = vec![0u8; size as usize];
    unsafe { GetFileVersionInfoW(path, None, size, data.as_mut_ptr() as *mut c_void) }.ok()?;

    // Primer idioma/código de página declarado.
    let mut ptr: *mut c_void = std::ptr::null_mut();
    let mut len = 0u32;
    let key: Vec<u16> = "\\VarFileInfo\\Translation".encode_utf16().chain(Some(0)).collect();
    let ok = unsafe { VerQueryValueW(data.as_ptr() as *const c_void, PCWSTR(key.as_ptr()), &mut ptr, &mut len) };
    if !ok.as_bool() || len < 4 {
        return None;
    }
    let (lang, cp) = unsafe { (*(ptr as *const u16), *(ptr as *const u16).add(1)) };

    let key = format!("\\StringFileInfo\\{lang:04x}{cp:04x}\\FileDescription");
    let key: Vec<u16> = key.encode_utf16().chain(Some(0)).collect();
    let ok = unsafe { VerQueryValueW(data.as_ptr() as *const c_void, PCWSTR(key.as_ptr()), &mut ptr, &mut len) };
    if !ok.as_bool() || len == 0 {
        return None;
    }
    let text = unsafe { std::slice::from_raw_parts(ptr as *const u16, len as usize) };
    let s = String::from_utf16_lossy(text).trim_end_matches('\0').trim().to_string();
    (!s.is_empty()).then_some(s)
}

/// Pantalla completa: una presentación, un vídeo o un juego. Coma no molesta.
fn is_fullscreen(hwnd: HWND) -> bool {
    // El escritorio también ocupa toda la pantalla, pero no cuenta.
    let mut class = [0u16; 64];
    let n = unsafe { GetClassNameW(hwnd, &mut class) };
    let class = String::from_utf16_lossy(&class[..n.max(0) as usize]);
    if class == "Progman" || class == "WorkerW" {
        return false;
    }
    let mut rect = RECT::default();
    if unsafe { GetWindowRect(hwnd, &mut rect) }.is_err() {
        return false;
    }
    let monitor = unsafe { MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST) };
    let mut info = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
    if !unsafe { GetMonitorInfoW(monitor, &mut info) }.as_bool() {
        return false;
    }
    let m = info.rcMonitor;
    rect.left <= m.left && rect.top <= m.top && rect.right >= m.right && rect.bottom >= m.bottom
}
