//! Sensores de contexto. Cada uno es un trait con una implementación por
//! plataforma; donde no hay implementación devuelve `None` (o un error
//! amable) y Coma sigue funcionando sin ese dato.

#[cfg(windows)]
mod docs_windows;
#[cfg(windows)]
mod foreground_windows;
#[cfg(target_os = "macos")]
mod macos;
#[cfg(windows)]
mod ocr_windows;
#[cfg(not(any(windows, target_os = "macos")))]
mod other;
#[cfg(windows)]
mod windows;

/// Segundos desde la última vez que el usuario tocó el teclado o el ratón.
/// Lo consulta un temporizador cada 20 s: los sistemas no avisan con un evento.
pub trait IdleSensor: Send + Sync {
    fn idle_seconds(&self) -> Option<u64>;
}

/// La app que la persona estaba usando (la última que no es Coma).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ActiveApp {
    /// Nombre legible: "Visual Studio Code".
    pub name: String,
    /// Ejecutable en minúsculas: "code.exe". Sirve para las exclusiones.
    pub process: String,
    /// Título de la ventana: suele decir el documento o la web.
    pub title: String,
    /// Ocupa toda la pantalla (presentación, vídeo, juego).
    pub fullscreen: bool,
}

pub trait ForegroundSensor: Send + Sync {
    fn active(&self) -> Option<ActiveApp>;
    /// Avisa cada vez que cambia la app activa (en el hilo principal).
    /// Donde el sistema no avisa, no hace nada.
    fn on_change(&self, _f: Box<dyn Fn() + Send + Sync>) {}
}

/// Lee el texto visible de la ventana activa. Solo se usa cuando la persona
/// lo pide, y nunca guarda la imagen. Es lento (cientos de ms): se llama
/// desde un hilo aparte.
pub trait ScreenReader: Send + Sync {
    fn read(&self) -> Result<String, String>;
}

/// Lee el texto de un PDF (primera página) o de una imagen. Lento: desde
/// un hilo aparte.
pub trait DocReader: Send + Sync {
    fn read_file(&self, path: &std::path::Path) -> Result<String, String>;
}

/// `None` si esta plataforma todavía no sabe leer documentos.
pub fn doc_reader() -> Option<Box<dyn DocReader>> {
    #[cfg(windows)]
    return Some(Box::new(docs_windows::WindowsDocs));
    #[cfg(not(windows))]
    return None;
}

/// Un número que cambia cada vez que algo se copia. Consultarlo no cuesta
/// nada; el texto solo se lee cuando cambia. `None` donde no hay.
pub fn clipboard_sequence() -> Option<u32> {
    #[cfg(windows)]
    return Some(unsafe { ::windows::Win32::System::DataExchange::GetClipboardSequenceNumber() });
    #[cfg(not(windows))]
    return None;
}

pub fn idle_sensor() -> Box<dyn IdleSensor> {
    #[cfg(windows)]
    return Box::new(windows::WindowsIdle);
    #[cfg(target_os = "macos")]
    return Box::new(macos::MacIdle);
    #[cfg(not(any(windows, target_os = "macos")))]
    return Box::new(other::Unsupported);
}

/// En Windows instala un hook del sistema: hay que llamarla desde el hilo
/// principal, una sola vez.
pub fn foreground_sensor() -> Box<dyn ForegroundSensor> {
    #[cfg(windows)]
    return Box::new(foreground_windows::WindowsForeground::install());
    #[cfg(not(windows))]
    return Box::new(Unavailable);
}

/// `None` si esta plataforma todavía no sabe leer la pantalla.
pub fn screen_reader() -> Option<Box<dyn ScreenReader>> {
    #[cfg(windows)]
    return Some(Box::new(ocr_windows::WindowsOcr));
    #[cfg(not(windows))]
    return None;
}

#[cfg(not(windows))]
struct Unavailable;

#[cfg(not(windows))]
impl ForegroundSensor for Unavailable {
    fn active(&self) -> Option<ActiveApp> {
        None
    }
}
