//! Motor de comportamiento a base de reglas. Nada de LLM aquí: decidir si
//! Coma duerme, propone una pausa o da un paseo es barato y predecible.
//!
//! Coma habla poco por iniciativa propia: como mucho dos veces por hora y
//! ocho al día, nunca mientras está en "no molestar", con una app a pantalla
//! completa o con la burbuja ya abierta.

use std::collections::VecDeque;

#[derive(Clone, Copy, Debug)]
pub struct Rules {
    /// Inactividad tras la que Coma se duerme (y cuenta como pausa).
    pub sleep_after_s: u64,
    /// Una siesta así de larga merece un saludo al volver.
    pub greet_after_s: u64,
    /// Uso continuado tras el que propone una pausa.
    pub break_after_s: u64,
    /// Máximo de comentarios no pedidos por hora y por día.
    pub max_nudges_per_hour: usize,
    pub max_nudges_per_day: usize,
    /// Cada cuánto da un paseíto (entre min y max, según el momento).
    pub walk_every_s: (u64, u64),
}

impl Default for Rules {
    fn default() -> Self {
        Self {
            sleep_after_s: 5 * 60,
            greet_after_s: 30 * 60,
            break_after_s: 50 * 60,
            max_nudges_per_hour: 2,
            max_nudges_per_day: 8,
            walk_every_s: (12 * 60, 25 * 60),
        }
    }
}

/// Lo que ve el motor en cada tick (cada 20 s).
#[derive(Clone, Copy, Debug, Default)]
pub struct Inputs {
    /// Segundos desde que arrancó Coma.
    pub now: u64,
    /// Segundos sin tocar teclado ni ratón.
    pub idle: u64,
    /// Hora local (0-23) y día local (para "una vez al día").
    pub hour: u8,
    pub day: i64,
    /// No molestar, pantalla completa o burbuja abierta: nada de hablar ni pasear.
    pub quiet: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Greeting {
    /// Primera vez del día por la mañana.
    Morning,
    /// Vuelta tras una ausencia larga.
    Back,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    Sleep,
    /// Se despierta; con saludo si toca hablar.
    Wake(Option<Greeting>),
    SuggestBreak,
    /// Es muy tarde y sigue trabajando.
    LateNight,
    /// Paseíto por el borde de la pantalla, sin decir nada.
    Walk,
}

pub struct Behavior {
    rules: Rules,
    sleeping: bool,
    slept_at: u64,
    active_since: Option<u64>,
    next_walk: u64,
    nudges: VecDeque<u64>,
    day: i64,
    nudges_today: usize,
    greeted_today: bool,
    late_warned_today: bool,
}

impl Behavior {
    pub fn new(rules: Rules) -> Self {
        Self {
            next_walk: rules.walk_every_s.0,
            rules,
            sleeping: false,
            slept_at: 0,
            active_since: None,
            nudges: VecDeque::new(),
            day: i64::MIN,
            nudges_today: 0,
            greeted_today: false,
            late_warned_today: false,
        }
    }

    pub fn tick(&mut self, i: Inputs) -> Vec<Action> {
        if i.day != self.day {
            self.day = i.day;
            self.nudges_today = 0;
            self.greeted_today = false;
            self.late_warned_today = false;
        }
        let mut out = Vec::new();

        if i.idle >= self.rules.sleep_after_s {
            // Una pausa larga reinicia el contador de uso continuado.
            self.active_since = None;
            if !self.sleeping {
                self.sleeping = true;
                self.slept_at = i.now.saturating_sub(i.idle);
                out.push(Action::Sleep);
            }
            return out;
        }

        if self.sleeping {
            self.sleeping = false;
            let away = i.now.saturating_sub(self.slept_at);
            let morning = (6..12).contains(&i.hour) && !self.greeted_today;
            let greeting = if morning {
                Some(Greeting::Morning)
            } else if away >= self.rules.greet_after_s {
                Some(Greeting::Back)
            } else {
                None
            };
            let greeting = greeting.filter(|_| !i.quiet && self.take_nudge(i.now));
            if greeting == Some(Greeting::Morning) {
                self.greeted_today = true;
            }
            out.push(Action::Wake(greeting));
            self.next_walk = i.now + self.rules.walk_every_s.0;
            return out;
        }

        let since = *self.active_since.get_or_insert(i.now.saturating_sub(i.idle));
        let active_for = i.now.saturating_sub(since);

        // Si está en silencio, la pausa espera: se propondrá al acabar.
        if active_for >= self.rules.break_after_s && !i.quiet && self.take_nudge(i.now) {
            // Tras proponer la pausa, el contador vuelve a empezar.
            self.active_since = Some(i.now);
            out.push(Action::SuggestBreak);
            return out;
        }

        let late = i.hour >= 23 || i.hour < 5;
        if late && active_for >= 10 * 60 && !self.late_warned_today && !i.quiet && self.take_nudge(i.now) {
            self.late_warned_today = true;
            out.push(Action::LateNight);
            return out;
        }

        if i.now >= self.next_walk {
            let (lo, hi) = self.rules.walk_every_s;
            // Intervalo variable pero reproducible (sin generador aleatorio).
            self.next_walk = i.now + lo + (i.now.wrapping_mul(2_654_435_761) % (hi - lo + 1));
            if !i.quiet {
                out.push(Action::Walk);
            }
        }
        out
    }

    #[cfg(test)]
    pub fn is_sleeping(&self) -> bool {
        self.sleeping
    }

    /// Gasta un comentario si queda presupuesto en la hora y en el día.
    fn take_nudge(&mut self, now: u64) -> bool {
        while self.nudges.front().is_some_and(|&t| now.saturating_sub(t) >= 3600) {
            self.nudges.pop_front();
        }
        if self.nudges.len() >= self.rules.max_nudges_per_hour || self.nudges_today >= self.rules.max_nudges_per_day {
            return false;
        }
        self.nudges.push_back(now);
        self.nudges_today += 1;
        true
    }
}

const BREAK_LINES: &[&str] = &[
    "Llevas un buen rato sin parar. ¿Una pausa de dos minutos? Yo te guardo el sitio.",
    "Una pausa también es parte de la frase. ¿Vas a por un vaso de agua?",
    "Buen momento para estirar la espalda y mirar algo lejos. Aquí te espero.",
    "Tus ojos llevan casi una hora mirando la pantalla. ¿Les das un respiro mirando por la ventana?",
];

const MORNING_LINES: &[&str] = &[
    "¡Buenos días! Aquí sigo. Si necesitas algo, un clic y te ayudo.",
    "¡Buenos días! ¿Café primero y luego al lío?",
];

const BACK_LINES: &[&str] = &["¡Hola de nuevo! Te estaba esperando.", "Ya estás aquí. ¿Seguimos?"];

const LATE_LINES: &[&str] = &[
    "Ya es muy tarde. Lo que quede puede esperar a mañana, ¿no?",
    "Es tarde y yo ya bostezo. ¿Lo dejamos por hoy?",
];

fn pick(lines: &'static [&'static str], now: u64) -> &'static str {
    lines[(now / 60) as usize % lines.len()]
}

pub fn break_line(now: u64) -> &'static str {
    pick(BREAK_LINES, now)
}

pub fn greeting_line(g: Greeting, now: u64) -> &'static str {
    match g {
        Greeting::Morning => pick(MORNING_LINES, now),
        Greeting::Back => pick(BACK_LINES, now),
    }
}

pub fn late_line(now: u64) -> &'static str {
    pick(LATE_LINES, now)
}

#[cfg(test)]
mod tests {
    use super::*;

    const MIN: u64 = 60;

    fn at(now: u64, idle: u64) -> Inputs {
        Inputs { now, idle, hour: 15, day: 1, quiet: false }
    }

    fn run_with(b: &mut Behavior, from: u64, to: u64, f: impl Fn(u64) -> Inputs) -> Vec<(u64, Action)> {
        let mut out = vec![];
        let mut t = from;
        while t <= to {
            out.extend(b.tick(f(t)).into_iter().map(|a| (t, a)));
            t += 20;
        }
        out
    }

    fn talk(acts: &[(u64, Action)]) -> Vec<(u64, Action)> {
        acts.iter().copied().filter(|(_, a)| *a != Action::Walk).collect()
    }

    #[test]
    fn suggests_a_break_after_fifty_minutes_of_use() {
        let mut b = Behavior::new(Rules::default());
        assert!(talk(&run_with(&mut b, 0, 49 * MIN, |t| at(t, 0))).is_empty());
        let acts = talk(&run_with(&mut b, 49 * MIN + 20, 51 * MIN, |t| at(t, 0)));
        assert_eq!(acts, vec![(50 * MIN, Action::SuggestBreak)]);
    }

    #[test]
    fn a_long_idle_counts_as_a_break_and_sleeps() {
        let mut b = Behavior::new(Rules::default());
        run_with(&mut b, 0, 40 * MIN, |t| at(t, 0));
        assert_eq!(b.tick(at(46 * MIN, 6 * MIN)), vec![Action::Sleep]);
        assert!(b.is_sleeping());
        // Siesta corta: se despierta sin decir nada.
        assert_eq!(b.tick(at(47 * MIN, 0)), vec![Action::Wake(None)]);
        // El contador empezó de nuevo al volver: no hay aviso a los 50 min.
        let acts = talk(&run_with(&mut b, 47 * MIN + 20, 90 * MIN, |t| at(t, 0)));
        assert!(acts.iter().all(|(t, _)| *t >= 97 * MIN));
    }

    #[test]
    fn greets_after_a_long_absence_and_in_the_morning() {
        let mut b = Behavior::new(Rules::default());
        b.tick(at(10 * MIN, 0));
        b.tick(at(50 * MIN, 40 * MIN));
        assert_eq!(b.tick(at(51 * MIN, 0)), vec![Action::Wake(Some(Greeting::Back))]);

        let mut b = Behavior::new(Rules::default());
        let morning = |now, idle| Inputs { now, idle, hour: 8, day: 2, quiet: false };
        b.tick(morning(0, 6 * MIN));
        assert_eq!(b.tick(morning(MIN, 0)), vec![Action::Wake(Some(Greeting::Morning))]);
        // Solo una vez al día.
        b.tick(morning(10 * MIN, 6 * MIN));
        assert_eq!(b.tick(morning(11 * MIN, 0)), vec![Action::Wake(None)]);
    }

    #[test]
    fn never_more_than_two_nudges_per_hour() {
        let rules = Rules { break_after_s: 10 * MIN, ..Rules::default() };
        let mut b = Behavior::new(rules);
        assert_eq!(talk(&run_with(&mut b, 0, 60 * MIN, |t| at(t, 0))).len(), 2);
    }

    #[test]
    fn never_more_than_eight_per_day() {
        let rules = Rules { break_after_s: 10 * MIN, ..Rules::default() };
        let mut b = Behavior::new(rules);
        assert_eq!(talk(&run_with(&mut b, 0, 12 * 60 * MIN, |t| at(t, 0))).len(), 8);
    }

    #[test]
    fn quiet_postpones_the_break_and_skips_walks() {
        let mut b = Behavior::new(Rules::default());
        let quiet = |now| Inputs { quiet: true, ..at(now, 0) };
        assert!(run_with(&mut b, 0, 70 * MIN, quiet).is_empty());
        // En cuanto deja de estar en silencio, propone la pausa pendiente.
        assert_eq!(b.tick(at(70 * MIN + 20, 0)), vec![Action::SuggestBreak]);
    }

    #[test]
    fn short_idles_do_not_reset_the_counter() {
        let mut b = Behavior::new(Rules::default());
        run_with(&mut b, 0, 30 * MIN, |t| at(t, 0));
        assert!(talk(&b.tick(at(31 * MIN, 2 * MIN)).into_iter().map(|a| (0, a)).collect::<Vec<_>>()).is_empty());
        let acts = talk(&run_with(&mut b, 31 * MIN + 20, 51 * MIN, |t| at(t, 0)));
        assert_eq!(acts, vec![(50 * MIN, Action::SuggestBreak)]);
    }

    #[test]
    fn warns_once_when_it_is_very_late() {
        let mut b = Behavior::new(Rules::default());
        let late = |now| Inputs { hour: 23, ..at(now, 0) };
        let acts = talk(&run_with(&mut b, 0, 40 * MIN, late));
        assert_eq!(acts, vec![(10 * MIN, Action::LateNight)]);
    }

    #[test]
    fn walks_now_and_then_while_active() {
        let mut b = Behavior::new(Rules::default());
        let walks = run_with(&mut b, 0, 120 * MIN, |t| at(t, 0)).into_iter().filter(|(_, a)| *a == Action::Walk).count();
        assert!((4..=10).contains(&walks), "{walks} paseos en dos horas");
    }
}
