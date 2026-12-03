//! Motor de comportamiento a base de reglas. Nada de LLM aquí: decidir si
//! Coma duerme o propone una pausa es barato y predecible.

use std::collections::VecDeque;

#[derive(Clone, Copy, Debug)]
pub struct Rules {
    /// Inactividad tras la que Coma se duerme (y cuenta como pausa).
    pub sleep_after_s: u64,
    /// Uso continuado tras el que propone una pausa.
    pub break_after_s: u64,
    /// Máximo de comentarios no pedidos por hora.
    pub max_nudges_per_hour: usize,
}

impl Default for Rules {
    fn default() -> Self {
        Self {
            sleep_after_s: 5 * 60,
            break_after_s: 50 * 60,
            max_nudges_per_hour: 2,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    Sleep,
    Wake,
    SuggestBreak,
}

pub struct Behavior {
    rules: Rules,
    sleeping: bool,
    active_since: Option<u64>,
    nudges: VecDeque<u64>,
}

impl Behavior {
    pub fn new(rules: Rules) -> Self {
        Self {
            rules,
            sleeping: false,
            active_since: None,
            nudges: VecDeque::new(),
        }
    }

    /// `now` y `idle` en segundos. Devuelve qué debe hacer Coma.
    pub fn tick(&mut self, now: u64, idle: u64) -> Vec<Action> {
        let mut out = Vec::new();
        if idle >= self.rules.sleep_after_s {
            // Una pausa larga reinicia el contador de uso continuado.
            self.active_since = None;
            if !self.sleeping {
                self.sleeping = true;
                out.push(Action::Sleep);
            }
            return out;
        }

        if self.sleeping {
            self.sleeping = false;
            out.push(Action::Wake);
        }
        let since = *self.active_since.get_or_insert(now.saturating_sub(idle));
        if now.saturating_sub(since) >= self.rules.break_after_s && self.can_nudge(now) {
            self.nudges.push_back(now);
            // Tras proponer la pausa, el contador vuelve a empezar.
            self.active_since = Some(now);
            out.push(Action::SuggestBreak);
        }
        out
    }

    #[cfg(test)]
    pub fn is_sleeping(&self) -> bool {
        self.sleeping
    }

    fn can_nudge(&mut self, now: u64) -> bool {
        while self.nudges.front().is_some_and(|&t| now.saturating_sub(t) >= 3600) {
            self.nudges.pop_front();
        }
        self.nudges.len() < self.rules.max_nudges_per_hour
    }
}

const BREAK_LINES: &[&str] = &[
    "Llevas un buen rato sin parar. ¿Una pausa de dos minutos? Yo te guardo el sitio.",
    "Una pausa también es parte de la frase. ¿Vas a por un vaso de agua?",
    "Buen momento para estirar la espalda y mirar algo lejos. Aquí te espero.",
];

const WAKE_LINES: &[&str] = &["¡Hola de nuevo! Te estaba esperando.", "Ya estás aquí. ¿Seguimos?"];

pub fn break_line(now: u64) -> &'static str {
    BREAK_LINES[(now / 60) as usize % BREAK_LINES.len()]
}

pub fn wake_line(now: u64) -> &'static str {
    WAKE_LINES[(now / 60) as usize % WAKE_LINES.len()]
}

#[cfg(test)]
mod tests {
    use super::*;

    const MIN: u64 = 60;

    fn run(b: &mut Behavior, from: u64, to: u64, idle: u64) -> Vec<(u64, Action)> {
        let mut out = vec![];
        let mut t = from;
        while t <= to {
            out.extend(b.tick(t, idle).into_iter().map(|a| (t, a)));
            t += 20;
        }
        out
    }

    #[test]
    fn suggests_a_break_after_fifty_minutes_of_use() {
        let mut b = Behavior::new(Rules::default());
        let acts = run(&mut b, 0, 49 * MIN, 0);
        assert!(acts.is_empty());
        let acts = run(&mut b, 49 * MIN + 20, 51 * MIN, 0);
        assert_eq!(acts, vec![(50 * MIN, Action::SuggestBreak)]);
    }

    #[test]
    fn a_long_idle_counts_as_a_break_and_sleeps() {
        let mut b = Behavior::new(Rules::default());
        run(&mut b, 0, 40 * MIN, 0);
        assert_eq!(b.tick(46 * MIN, 6 * MIN), vec![Action::Sleep]);
        assert!(b.is_sleeping());
        assert_eq!(b.tick(47 * MIN, 0), vec![Action::Wake]);
        // El contador empezó de nuevo al volver: no hay aviso a los 50 min.
        assert!(run(&mut b, 47 * MIN + 20, 90 * MIN, 0).iter().all(|(t, _)| *t >= 97 * MIN));
    }

    #[test]
    fn never_more_than_two_nudges_per_hour() {
        let rules = Rules { break_after_s: 10 * MIN, ..Rules::default() };
        let mut b = Behavior::new(rules);
        let acts = run(&mut b, 0, 60 * MIN, 0);
        assert_eq!(acts.len(), 2);
    }

    #[test]
    fn short_idles_do_not_reset_the_counter() {
        let mut b = Behavior::new(Rules::default());
        run(&mut b, 0, 30 * MIN, 0);
        assert!(b.tick(31 * MIN, 2 * MIN).is_empty());
        let acts = run(&mut b, 31 * MIN + 20, 51 * MIN, 0);
        assert_eq!(acts, vec![(50 * MIN, Action::SuggestBreak)]);
    }
}
