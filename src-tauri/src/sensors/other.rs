use super::IdleSensor;

/// Linux todavía no tiene sensor de inactividad.
pub struct Unsupported;

impl IdleSensor for Unsupported {
    fn idle_seconds(&self) -> Option<u64> {
        None
    }
}
