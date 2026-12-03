//! Sensores de contexto. Cada uno es un trait con una implementación por
//! plataforma; donde no hay implementación devuelve `None` y Coma lo ignora.

#[cfg(target_os = "macos")]
mod macos;
#[cfg(not(any(windows, target_os = "macos")))]
mod other;
#[cfg(windows)]
mod windows;

/// Segundos desde la última vez que el usuario tocó el teclado o el ratón.
/// Lo consulta un temporizador cada 20 s: los sistemas no avisan con un evento.
pub trait IdleSensor: Send + Sync {
    fn idle_seconds(&self) -> Option<u64>;
}

pub fn idle_sensor() -> Box<dyn IdleSensor> {
    #[cfg(windows)]
    return Box::new(windows::WindowsIdle);
    #[cfg(target_os = "macos")]
    return Box::new(macos::MacIdle);
    #[cfg(not(any(windows, target_os = "macos")))]
    return Box::new(other::Unsupported);
}
