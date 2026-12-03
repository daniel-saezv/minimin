use super::IdleSensor;

#[link(name = "CoreGraphics", kind = "framework")]
unsafe extern "C" {
    fn CGEventSourceSecondsSinceLastEventType(state: i32, event_type: u32) -> f64;
}

/// kCGEventSourceStateCombinedSessionState
const COMBINED_SESSION_STATE: i32 = 0;
/// kCGAnyInputEventType
const ANY_INPUT_EVENT: u32 = !0;

pub struct MacIdle;

impl IdleSensor for MacIdle {
    fn idle_seconds(&self) -> Option<u64> {
        // SAFETY: función pura de CoreGraphics, sin punteros.
        let secs = unsafe { CGEventSourceSecondsSinceLastEventType(COMBINED_SESSION_STATE, ANY_INPUT_EVENT) };
        secs.is_finite().then(|| secs.max(0.0) as u64)
    }
}
