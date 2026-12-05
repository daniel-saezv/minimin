//! Motor de comportamiento a base de reglas. Nada de LLM aquí: decidir si
//! Coma duerme o da un paseo es barato y predecible. Coma no dice frases
//! vacías («¿una pausa?»): cuando habla es porque trae algo hecho.

#[derive(Clone, Copy, Debug)]
pub struct Rules {
    /// Inactividad tras la que Coma se duerme.
    pub sleep_after_s: u64,
    /// Cada cuánto da un paseíto (entre min y max, según el momento).
    pub walk_every_s: (u64, u64),
}

impl Default for Rules {
    fn default() -> Self {
        Self { sleep_after_s: 5 * 60, walk_every_s: (12 * 60, 25 * 60) }
    }
}

/// Lo que ve el motor en cada tick (cada 20 s).
#[derive(Clone, Copy, Debug, Default)]
pub struct Inputs {
    /// Segundos desde que arrancó Coma.
    pub now: u64,
    /// Segundos sin tocar teclado ni ratón.
    pub idle: u64,
    /// No molestar, pantalla completa o Hilo abierto: nada de pasear.
    pub quiet: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    Sleep,
    /// Se despierta tras `away` segundos sin actividad.
    Wake { away: u64 },
    /// Paseíto por el borde de la pantalla, sin decir nada.
    Walk,
}

pub struct Behavior {
    rules: Rules,
    sleeping: bool,
    slept_at: u64,
    next_walk: u64,
}

impl Behavior {
    pub fn new(rules: Rules) -> Self {
        Self { next_walk: rules.walk_every_s.0, rules, sleeping: false, slept_at: 0 }
    }

    pub fn tick(&mut self, i: Inputs) -> Vec<Action> {
        if i.idle >= self.rules.sleep_after_s {
            if !self.sleeping {
                self.sleeping = true;
                self.slept_at = i.now.saturating_sub(i.idle);
                return vec![Action::Sleep];
            }
            return vec![];
        }
        if self.sleeping {
            self.sleeping = false;
            self.next_walk = i.now + self.rules.walk_every_s.0;
            return vec![Action::Wake { away: i.now.saturating_sub(self.slept_at) }];
        }
        if i.now >= self.next_walk {
            let (lo, hi) = self.rules.walk_every_s;
            // Intervalo variable pero reproducible (sin generador aleatorio).
            self.next_walk = i.now + lo + (i.now.wrapping_mul(2_654_435_761) % (hi - lo + 1));
            if !i.quiet {
                return vec![Action::Walk];
            }
        }
        vec![]
    }

    pub fn is_sleeping(&self) -> bool {
        self.sleeping
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MIN: u64 = 60;

    fn at(now: u64, idle: u64) -> Inputs {
        Inputs { now, idle, quiet: false }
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

    #[test]
    fn sleeps_when_idle_and_wakes_saying_how_long() {
        let mut b = Behavior::new(Rules::default());
        run_with(&mut b, 0, 40 * MIN, |t| at(t, 0));
        assert_eq!(b.tick(at(46 * MIN, 6 * MIN)), vec![Action::Sleep]);
        assert!(b.is_sleeping());
        assert!(b.tick(at(50 * MIN, 10 * MIN)).is_empty());
        assert_eq!(b.tick(at(51 * MIN, 0)), vec![Action::Wake { away: 11 * MIN }]);
    }

    #[test]
    fn never_talks_on_its_own() {
        let mut b = Behavior::new(Rules::default());
        let acts = run_with(&mut b, 0, 12 * 60 * MIN, |t| at(t, 0));
        assert!(acts.iter().all(|(_, a)| *a == Action::Walk));
    }

    #[test]
    fn quiet_skips_walks() {
        let mut b = Behavior::new(Rules::default());
        let quiet = |now| Inputs { quiet: true, ..at(now, 0) };
        assert!(run_with(&mut b, 0, 70 * MIN, quiet).is_empty());
    }

    #[test]
    fn walks_now_and_then_while_active() {
        let mut b = Behavior::new(Rules::default());
        let walks = run_with(&mut b, 0, 120 * MIN, |t| at(t, 0)).len();
        assert!((4..=10).contains(&walks), "{walks} paseos en dos horas");
    }
}
