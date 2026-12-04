//! Sensores de contexto. Cada uno es un trait con una implementación por
//! plataforma; donde no hay implementación devuelve `None` (o un error
//! amable) y Coma sigue funcionando sin ese dato.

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
    /// Identidad nativa, solo en memoria; nunca viene de la interfaz web.
    pub window: Option<WindowId>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WindowId {
    hwnd: isize,
    pid: u32,
}

impl ActiveApp {
    pub fn same_document(&self, other: &Self) -> bool {
        self.window.is_some()
            && self.window == other.window
            && self.process == other.process
            && !self.title.is_empty()
            && self.title == other.title
    }
}

pub trait ForegroundSensor: Send + Sync {
    fn active(&self) -> Option<ActiveApp>;
    /// Avisa cada vez que cambia la app activa (en el hilo principal).
    /// Donde el sistema no avisa, no hace nada.
    fn on_change(&self, _f: Box<dyn Fn() + Send + Sync>) {}
}

/// Lee el texto visible de la ventana autorizada. Solo se usa cuando la persona
/// lo pide, y nunca guarda la imagen. Es lento (cientos de ms): se llama
/// desde un hilo aparte.
pub trait ScreenReader: Send + Sync {
    fn read(&self, target: &ActiveApp, allowed: &dyn Fn(&ActiveApp) -> bool) -> Result<String, String>;
}

/// Comprueba el mismo HWND a ambos lados de la captura. Si la ventana cambia
/// mientras pinta, se descarta la imagen antes de que llegue al OCR.
#[cfg(any(windows, test))]
fn guarded_capture<T>(
    target: &ActiveApp,
    inspect: impl Fn(WindowId) -> Option<ActiveApp>,
    allowed: &dyn Fn(&ActiveApp) -> bool,
    capture: impl FnOnce(WindowId) -> T,
) -> Result<T, String> {
    let refused = "la ventana ha cambiado, es privada o ya no está disponible";
    let id = target.window.ok_or(refused)?;
    let validate = || inspect(id).filter(|now| target.same_document(now) && allowed(now)).ok_or(refused);
    validate()?;
    let image = capture(id);
    validate()?;
    Ok(image)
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

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    fn document() -> ActiveApp {
        ActiveApp {
            window: Some(WindowId { hwnd: 123, pid: 45 }),
            process: "browser.exe".into(),
            title: "Página".into(),
            ..Default::default()
        }
    }

    #[test]
    fn capture_never_falls_back_to_another_window_or_document() {
        let target = document();
        let id = target.window.unwrap();
        let private = ["browser.exe".to_owned()];
        for current in [
            None,
            Some(ActiveApp { window: Some(WindowId { hwnd: 124, ..id }), ..target.clone() }),
            Some(ActiveApp { window: Some(WindowId { pid: 46, ..id }), ..target.clone() }),
            Some(ActiveApp { title: "Otra pestaña".into(), ..target.clone() }),
        ] {
            assert!(
                guarded_capture(
                    &target,
                    |requested| {
                        assert_eq!(requested, id);
                        current.clone()
                    },
                    &|_| true,
                    |_| panic!("captura sin consentimiento")
                )
                .is_err()
            );
        }
        assert!(
            guarded_capture(
                &target,
                |_| Some(target.clone()),
                &|app| !crate::privacy::is_private(app, &private),
                |_| panic!("app excluida")
            )
            .is_err()
        );
    }

    #[test]
    fn capture_discards_pixels_if_title_or_policy_changed_while_painting() {
        let target = document();
        for (rename, exclude) in [(true, false), (false, true), (false, false)] {
            let painted = Cell::new(false);
            let capture = guarded_capture(
                &target,
                |_| {
                    let mut now = target.clone();
                    if painted.get() && rename {
                        now.title.push_str(" [InPrivate]");
                    }
                    Some(now)
                },
                &|_| !(painted.get() && exclude),
                |_| {
                    painted.set(true);
                    "pixels"
                },
            );
            assert!(painted.get());
            assert_eq!(capture.ok(), (!(rename || exclude)).then_some("pixels"));
        }
    }
}
