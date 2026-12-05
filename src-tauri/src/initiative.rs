//! La iniciativa de Coma: mira lo que estás haciendo y, si ve algo en lo que
//! puede echarte una mano, te lo ofrece sin que se lo pidas.
//!
//! Cuándo mirar lo deciden reglas baratas (llevas un rato en la misma
//! ventana, no ha ofrecido nada hace poco); qué ofrecer lo decide el modelo.
//! Si dices «Ahora no», espera el doble antes de volver a ofrecer.

use std::time::{Duration, Instant};

/// Tiempo en la misma ventana antes de mirarla: que no salte al cambiar de app.
pub const SETTLE: Duration = Duration::from_secs(20);
/// Tras pensar sobre una ventana, vuelve a mirarla pasado este rato si
/// sigues en ella (lo que hay dentro habrá cambiado).
pub const RECONSIDER: Duration = Duration::from_secs(3 * 60);
/// Espera mínima entre dos propuestas.
pub const COOLDOWN: Duration = Duration::from_secs(4 * 60);
/// Tope de espera tras varios «Ahora no».
pub const MAX_COOLDOWN: Duration = Duration::from_secs(30 * 60);
/// Si no tocas nada durante este rato, no estás: no ofrece nada.
pub const AWAY_AFTER_S: u64 = 60;
/// Lo copiado cuenta como contexto durante este rato.
pub const CLIPBOARD_FRESH: Duration = Duration::from_secs(5 * 60);
/// Cuánto se queda la propuesta a la vista si no respondes.
pub const OFFER_TTL_MS: u64 = 25_000;

/// Lo que se pide al modelo para decidir si ofrece algo.
pub const ASK_FOR_OFFER: &str = "Arriba tienes lo que estoy haciendo ahora mismo. \
Ofréceme una cosa concreta que puedas hacer por mí con eso (resumirlo, explicarlo, \
redactar una respuesta, revisarlo, darme una idea…), en una sola pregunta corta, como \
lo haría un compañero que pasa por al lado. No lo hagas todavía, solo ofrécelo. Si de \
verdad no hay nada útil, escribe solo NADA.";

pub struct Initiative {
    /// Ventana que se está mirando (proceso + título) y desde cuándo.
    seen: Option<(String, Instant)>,
    /// La última ventana sobre la que ya pensó, y cuándo.
    considered: Option<(String, Instant)>,
    last_offer: Option<Instant>,
    cooldown: Duration,
    /// Pensando una propuesta ahora mismo.
    pub busy: bool,
    /// La propuesta en pantalla, para continuar si la aceptas.
    pub offer: Option<String>,
    /// Huella de lo copiado y cuándo cambió.
    clip: Option<(u64, Option<Instant>)>,
}

impl Default for Initiative {
    fn default() -> Self {
        Self { seen: None, considered: None, last_offer: None, cooldown: COOLDOWN, busy: false, offer: None, clip: None }
    }
}

impl Initiative {
    /// Llamar en cada tick con la ventana activa. Devuelve `true` si toca
    /// pensar una propuesta sobre ella (y la marca como pensada).
    pub fn should_consider(&mut self, window: &str, now: Instant) -> bool {
        match &self.seen {
            Some((w, _)) if w == window => {}
            _ => {
                self.seen = Some((window.to_string(), now));
                return false;
            }
        }
        let settled = self.seen.as_ref().is_some_and(|(_, t)| now.duration_since(*t) >= SETTLE);
        let rested = self.last_offer.is_none_or(|t| now.duration_since(t) >= self.cooldown);
        let recent = self.considered.as_ref().is_some_and(|(w, t)| w == window && now.duration_since(*t) < RECONSIDER);
        if self.busy || !settled || !rested || recent {
            return false;
        }
        self.considered = Some((window.to_string(), now));
        true
    }

    pub fn offered(&mut self, text: String, now: Instant) {
        self.last_offer = Some(now);
        self.offer = Some(text);
    }

    pub fn accepted(&mut self) {
        self.cooldown = COOLDOWN;
    }

    pub fn declined(&mut self) {
        self.offer = None;
        self.cooldown = (self.cooldown * 2).min(MAX_COOLDOWN);
    }

    /// Apunta lo que hay copiado ahora (huella) para saber si es reciente.
    pub fn note_clipboard(&mut self, text: Option<&str>, now: Instant) {
        use std::hash::{Hash, Hasher};
        let Some(text) = text else { return };
        let mut h = std::collections::hash_map::DefaultHasher::new();
        text.hash(&mut h);
        let hash = h.finish();
        match self.clip {
            // Lo que ya estaba copiado al arrancar no cuenta como reciente.
            None => self.clip = Some((hash, None)),
            Some((old, _)) if old != hash => self.clip = Some((hash, Some(now))),
            _ => {}
        }
    }

    pub fn clipboard_is_fresh(&self, now: Instant) -> bool {
        matches!(self.clip, Some((_, Some(t))) if now.duration_since(t) < CLIPBOARD_FRESH)
    }
}

/// Identifica una ventana sin los contadores que cambian solos en el
/// título, como «(3) Inicio / X».
pub fn window_key(process: &str, title: &str) -> String {
    let t = title.trim_start();
    let t = match t.strip_prefix('(').and_then(|r| r.split_once(") ")) {
        Some((n, rest)) if n.chars().all(|c| c.is_ascii_digit() || c == '+') => rest,
        _ => t,
    };
    format!("{process}|{t}")
}

/// Limpia la respuesta del modelo: `None` si no tiene nada que ofrecer.
pub fn clean_offer(raw: &str) -> Option<String> {
    let text = raw.trim().trim_matches(|c| c == '"' || c == '«' || c == '»').trim();
    let head: String = text.chars().take(12).collect::<String>().to_uppercase();
    if text.is_empty() || head.contains("NADA") {
        return None;
    }
    // Se pidió una sola pregunta: si sigue hablando después, sobra.
    let text = match text.find('?') {
        Some(i) => &text[..=i],
        None => text,
    };
    let text = match text.rfind('¿') {
        // «Mira esto. ¿Te lo resumo?» → «¿Te lo resumo?» si lo de antes es largo.
        Some(i) if text[..i].chars().count() > 80 => &text[i..],
        _ => text,
    };
    Some(text.trim().to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn waits_until_the_window_settles_and_only_once() {
        let mut i = Initiative::default();
        let t = Instant::now();
        assert!(!i.should_consider("a", t));
        assert!(!i.should_consider("a", t + SETTLE / 2));
        assert!(i.should_consider("a", t + SETTLE));
        assert!(!i.should_consider("a", t + SETTLE * 2));
        // Si sigue en ella, vuelve a mirarla al rato.
        assert!(i.should_consider("a", t + SETTLE + RECONSIDER));
        // Otra ventana: vuelve a esperar a que se asiente.
        assert!(!i.should_consider("b", t + SETTLE * 2));
    }

    #[test]
    fn declining_doubles_the_wait() {
        let mut i = Initiative::default();
        let t = Instant::now();
        i.offered("x".into(), t);
        i.declined();
        i.should_consider("b", t);
        assert!(!i.should_consider("b", t + COOLDOWN + SETTLE));
        assert!(i.should_consider("b", t + COOLDOWN * 2));
    }

    #[test]
    fn counters_in_the_title_do_not_count() {
        assert_eq!(window_key("brave.exe", "(2) Inicio / X"), window_key("brave.exe", "(15) Inicio / X"));
        assert_eq!(window_key("code.exe", "(borrador) notas"), "code.exe|(borrador) notas");
    }

    #[test]
    fn nothing_to_offer() {
        assert_eq!(clean_offer("NADA"), None);
        assert_eq!(clean_offer(" nada."), None);
        assert_eq!(clean_offer("«¿Te resumo el correo?»").as_deref(), Some("¿Te resumo el correo?"));
        assert_eq!(clean_offer("¿Te lo resumo? Así ves lo importante.").as_deref(), Some("¿Te lo resumo?"));
    }

    #[test]
    fn clipboard_at_start_is_not_fresh() {
        let mut i = Initiative::default();
        let t = Instant::now();
        i.note_clipboard(Some("viejo"), t);
        assert!(!i.clipboard_is_fresh(t));
        i.note_clipboard(Some("nuevo"), t);
        assert!(i.clipboard_is_fresh(t));
        assert!(!i.clipboard_is_fresh(t + CLIPBOARD_FRESH));
    }
}
