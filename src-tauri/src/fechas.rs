//! Fechas y horas dichas en español, con reglas: «mañana a las 6 de la
//! tarde», «el jueves 10 a las 18:00», «en 20 minutos», «todos los lunes a
//! las 9». Sirve para lo copiado (citas) y para los recordatorios. Si no
//! encuentra nada, quien llama puede pedir ayuda al modelo.

use chrono::{Datelike, Duration, NaiveDate, NaiveDateTime, NaiveTime, Weekday};

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Repeat {
    Daily,
    Weekly(Vec<Weekday>),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct When {
    pub at: NaiveDateTime,
    /// Se dijo el día (si no, es hoy o mañana según la hora).
    pub has_day: bool,
    /// Se dijo la hora (o una parte del día: «por la tarde»).
    pub has_time: bool,
    pub repeat: Option<Repeat>,
    /// Trozo del texto (bytes) que habla de la fecha, para quitarlo.
    pub span: (usize, usize),
}

impl When {
    /// El texto sin la expresión de fecha (para el título de un recordatorio).
    pub fn rest(&self, text: &str) -> String {
        let (a, b) = self.span;
        let joined = format!("{} {}", &text[..a], &text[b..]);
        let s = joined.split_whitespace().collect::<Vec<_>>().join(" ");
        s.trim_matches(|c: char| c == ',' || c == '.' || c == ' ' || c == ':').to_string()
    }
}

#[derive(Clone, Debug)]
struct Tok {
    s: String,
    start: usize,
    end: usize,
}

/// Palabras y números con sus posiciones; «18:00», «10/12/2026» y «18h»
/// quedan en una sola pieza.
fn tokens(text: &str) -> Vec<Tok> {
    let chars: Vec<(usize, char)> = text.char_indices().collect();
    let mut out = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        let (start, c) = chars[i];
        if !c.is_alphanumeric() {
            i += 1;
            continue;
        }
        let mut j = i;
        let mut s = String::new();
        while j < chars.len() {
            let ch = chars[j].1;
            let joiner = matches!(ch, ':' | '/' | '-' | '.')
                && j > i
                && chars[j - 1].1.is_ascii_digit()
                && chars.get(j + 1).is_some_and(|n| n.1.is_ascii_digit());
            if ch.is_alphanumeric() || joiner {
                s.push(crate::text::fold(&ch.to_string()).chars().next().unwrap_or(ch));
                j += 1;
            } else {
                break;
            }
        }
        let end = chars.get(j).map(|c| c.0).unwrap_or(text.len());
        out.push(Tok { s, start, end });
        i = j;
    }
    out
}

fn small_number(s: &str) -> Option<u32> {
    if let Ok(n) = s.parse::<u32>() {
        return Some(n);
    }
    Some(match s {
        "un" | "una" | "uno" => 1,
        "dos" => 2,
        "tres" => 3,
        "cuatro" => 4,
        "cinco" => 5,
        "seis" => 6,
        "siete" => 7,
        "ocho" => 8,
        "nueve" => 9,
        "diez" => 10,
        "once" => 11,
        "doce" => 12,
        "quince" => 15,
        "veinte" => 20,
        "treinta" => 30,
        "cuarenta" => 40,
        _ => return None,
    })
}

fn weekday(s: &str) -> Option<Weekday> {
    Some(match s.trim_end_matches('s') {
        "lune" | "lunes" => Weekday::Mon,
        "marte" => Weekday::Tue,
        "miercole" => Weekday::Wed,
        "jueve" => Weekday::Thu,
        "vierne" => Weekday::Fri,
        "sabado" => Weekday::Sat,
        "domingo" => Weekday::Sun,
        _ => return None,
    })
}

fn month(s: &str) -> Option<u32> {
    let m = match s {
        "enero" | "ene" => 1,
        "febrero" | "feb" => 2,
        "marzo" | "mar" => 3,
        "abril" | "abr" => 4,
        "mayo" | "may" => 5,
        "junio" | "jun" => 6,
        "julio" | "jul" => 7,
        "agosto" | "ago" => 8,
        "septiembre" | "setiembre" | "sep" | "sept" | "set" => 9,
        "octubre" | "oct" => 10,
        "noviembre" | "nov" => 11,
        "diciembre" | "dic" => 12,
        _ => return None,
    };
    Some(m)
}

const CONNECTORS: &[&str] = &["el", "a", "las", "la", "de", "del", "para", "por", "este", "esta", "hasta", "sobre", "desde", "y", "en", "dentro"];

/// Fecha completa a partir de día, mes y quizá año: si no se dice el año y
/// ya pasó este año, el que viene.
fn date_from(day: u32, month: u32, year: Option<i32>, today: NaiveDate) -> Option<NaiveDate> {
    let year = match year {
        Some(y) if y < 100 => 2000 + y,
        Some(y) => y,
        None => {
            let this = NaiveDate::from_ymd_opt(today.year(), month, day)?;
            return Some(if this < today { NaiveDate::from_ymd_opt(today.year() + 1, month, day)? } else { this });
        }
    };
    NaiveDate::from_ymd_opt(year, month, day)
}

/// Fechas en cifras: 10/12, 10/12/2026, 10-12-26, 2026-12-10.
fn numeric_date(s: &str, today: NaiveDate) -> Option<NaiveDate> {
    let parts: Vec<&str> = s.split(['/', '-', '.']).collect();
    let nums: Vec<u32> = parts.iter().map(|p| p.parse().ok()).collect::<Option<_>>()?;
    match nums.as_slice() {
        [y, m, d] if parts[0].len() == 4 => NaiveDate::from_ymd_opt(*y as i32, *m, *d),
        [d, m, y] if *m <= 12 && *d <= 31 => date_from(*d, *m, Some(*y as i32), today),
        [d, m] if *m <= 12 && *d <= 31 && s.contains('/') => date_from(*d, *m, None, today),
        _ => None,
    }
}

/// «18:00», «18.30», «18h», «18h30».
fn clock(s: &str) -> Option<(u32, u32)> {
    let (h, m) = if let Some((h, m)) = s.split_once(':') {
        (h.parse().ok()?, m.parse().ok()?)
    } else if let Some((h, m)) = s.split_once('h') {
        (h.parse().ok()?, if m.is_empty() { 0 } else { m.parse().ok()? })
    } else {
        return None;
    };
    (h < 24 && m < 60).then_some((h, m))
}

struct Found {
    date: Option<NaiveDate>,
    time: Option<NaiveTime>,
    /// La hora es aproximada (parte del día) y puede corregirse.
    vague_time: bool,
    /// Desplazamiento desde ahora («en 20 minutos»).
    offset: Option<Duration>,
    repeat: Option<Repeat>,
    first: usize,
    last: usize,
}

/// Busca la primera fecha u hora del texto.
pub fn find(text: &str, now: NaiveDateTime) -> Option<When> {
    let t = tokens(text);
    let today = now.date();
    let mut f = Found { date: None, time: None, vague_time: false, offset: None, repeat: None, first: usize::MAX, last: 0 };
    let mark = |f: &mut Found, a: usize, b: usize| {
        f.first = f.first.min(a);
        f.last = f.last.max(b);
    };
    let w = |i: usize| t.get(i).map(|x| x.s.as_str()).unwrap_or("");
    let mut i = 0;
    while i < t.len() {
        let s = w(i);
        // --- Repeticiones ---
        if f.repeat.is_none() {
            if (s == "cada" || s == "todos" || s == "todas") && i + 1 < t.len() {
                let mut j = i + 1;
                if matches!(w(j), "los" | "las") {
                    j += 1;
                }
                if matches!(w(j), "dia" | "dias") {
                    f.repeat = Some(Repeat::Daily);
                    mark(&mut f, i, j);
                    i = j + 1;
                    continue;
                }
                if matches!(w(j), "mañana" | "mañanas") {
                    f.repeat = Some(Repeat::Daily);
                    if f.time.is_none() {
                        f.time = NaiveTime::from_hms_opt(9, 0, 0);
                        f.vague_time = true;
                    }
                    mark(&mut f, i, j);
                    i = j + 1;
                    continue;
                }
                let mut days = Vec::new();
                let mut k = j;
                while let Some(d) = weekday(w(k)) {
                    days.push(d);
                    k += 1;
                    if w(k) == "y" || w(k) == "e" {
                        k += 1;
                    }
                }
                if !days.is_empty() {
                    mark(&mut f, i, k - 1);
                    f.repeat = Some(Repeat::Weekly(days));
                    i = k;
                    continue;
                }
            }
            if s == "a" && w(i + 1) == "diario" {
                f.repeat = Some(Repeat::Daily);
                mark(&mut f, i, i + 1);
                i += 2;
                continue;
            }
        }
        // --- Desplazamientos: «en 20 minutos», «dentro de 2 horas», «en media hora» ---
        if f.offset.is_none() && (s == "en" || (s == "dentro" && w(i + 1) == "de")) {
            let j = if s == "en" { i + 1 } else { i + 2 };
            let (n, unit_at) = if w(j) == "media" && w(j + 1) == "hora" {
                (30, None)
            } else if let Some(n) = small_number(w(j)) {
                (n, Some(j + 1))
            } else if w(j) == "un" && w(j + 1) == "rato" {
                f.offset = Some(Duration::minutes(30));
                mark(&mut f, i, j + 1);
                i = j + 2;
                continue;
            } else {
                (0, Some(usize::MAX))
            };
            let unit = unit_at.map(w).unwrap_or("hora_media");
            let d = match unit {
                "hora_media" => Some(Duration::minutes(n as i64)),
                "minuto" | "minutos" | "min" | "mins" => Some(Duration::minutes(n as i64)),
                "hora" | "horas" | "h" => Some(Duration::hours(n as i64)),
                "dia" | "dias" => Some(Duration::days(n as i64)),
                "semana" | "semanas" => Some(Duration::weeks(n as i64)),
                _ => None,
            };
            if let Some(d) = d.filter(|_| n > 0) {
                let end = unit_at.unwrap_or(j + 1);
                f.offset = Some(d);
                mark(&mut f, i, end);
                i = end + 1;
                continue;
            }
        }
        // --- Día ---
        if f.date.is_none() {
            let mut hit: Option<(NaiveDate, usize)> = None;
            if s == "hoy" {
                hit = Some((today, i));
            } else if s == "pasado" && w(i + 1) == "mañana" {
                hit = Some((today + Duration::days(2), i + 1));
            } else if s == "mañana" && !matches!(w(i.wrapping_sub(1)), "la" | "esta" | "de" | "por") {
                hit = Some((today + Duration::days(1), i));
            } else if let Some(wd) = weekday(s) {
                let this_week = matches!(w(i.wrapping_sub(1)), "este" | "esta");
                // «jueves 10»: manda el número.
                let day_num = small_number(w(i + 1)).filter(|n| (1..=31).contains(n) && !matches!(w(i + 2), "minutos" | "horas"));
                if let Some(d) = day_num {
                    let (dd, end) = match w(i + 2) {
                        "de" if month(w(i + 3)).is_some() => (date_from(d, month(w(i + 3)).unwrap(), None, today), i + 3),
                        m if month(m).is_some() => (date_from(d, month(m).unwrap(), None, today), i + 2),
                        _ => (day_of_month(d, today), i + 1),
                    };
                    if let Some(dd) = dd {
                        hit = Some((dd, end));
                    }
                } else {
                    let ahead = (wd.num_days_from_monday() as i64 - today.weekday().num_days_from_monday() as i64 + 7) % 7;
                    let ahead = if ahead == 0 && !this_week { 7 } else { ahead };
                    let mut end = i;
                    if w(i + 1) == "que" && w(i + 2) == "viene" {
                        end = i + 2;
                    } else if matches!(w(i + 1), "proximo" | "proxima") {
                        end = i + 1;
                    }
                    hit = Some((today + Duration::days(ahead), end));
                }
            } else if s.contains(['/', '-', '.']) && s.chars().next().is_some_and(|c| c.is_ascii_digit()) && clock(s).is_none() {
                if let Some(d) = numeric_date(s, today) {
                    hit = Some((d, i));
                }
            } else if let Some(d) = small_number(s).filter(|n| (1..=31).contains(n) && s.chars().all(|c| c.is_ascii_digit())) {
                // «10 de diciembre», «10 diciembre», «el 10», «día 10».
                let year_at = |k: usize| {
                    (w(k) == "de" && w(k + 1).len() == 4).then(|| w(k + 1).parse::<i32>().ok()).flatten().map(|y| (y, k + 1))
                };
                if w(i + 1) == "de" && month(w(i + 2)).is_some() {
                    let m = month(w(i + 2)).unwrap();
                    let (y, end) = year_at(i + 3).map(|(y, e)| (Some(y), e)).unwrap_or((None, i + 2));
                    if let Some(dd) = date_from(d, m, y, today) {
                        hit = Some((dd, end));
                    }
                } else if month(w(i + 1)).is_some() && w(i + 1).len() >= 3 {
                    if let Some(dd) = date_from(d, month(w(i + 1)).unwrap(), None, today) {
                        hit = Some((dd, i + 1));
                    }
                } else if matches!(w(i.wrapping_sub(1)), "el" | "dia") && !matches!(w(i + 1), "minutos" | "horas" | "dias") {
                    if let Some(dd) = day_of_month(d, today) {
                        hit = Some((dd, i));
                    }
                }
            }
            if let Some((d, end)) = hit {
                f.date = Some(d);
                let start = if matches!(w(i.wrapping_sub(1)), "el" | "este" | "esta" | "dia" | "para" | "hasta") { i - 1 } else { i };
                mark(&mut f, start, end);
                i = end + 1;
                continue;
            }
        }
        // --- Hora ---
        if f.time.is_none() || f.vague_time {
            let mut hit: Option<(u32, u32, usize, bool)> = None; // (h, m, fin, explícita)
            let intro = matches!(s, "a" | "sobre" | "hacia") && matches!(w(i + 1), "las" | "la");
            let j = if intro { i + 2 } else { i };
            if let Some((h, m)) = clock(w(j)) {
                hit = Some((h, m, j, true));
            } else if intro {
                if let Some(h) = small_number(w(j)).filter(|h| *h <= 24) {
                    hit = Some((h, 0, j, false));
                }
            }
            if let Some((mut h, mut m, mut end, explicit)) = hit {
                // «y media», «y cuarto», «menos cuarto», «en punto».
                match (w(end + 1), w(end + 2)) {
                    ("y", "media") => {
                        m = 30;
                        end += 2;
                    }
                    ("y", "cuarto") => {
                        m = 15;
                        end += 2;
                    }
                    ("menos", "cuarto") => {
                        h = if h == 0 { 23 } else { h - 1 };
                        m = 45;
                        end += 2;
                    }
                    ("en", "punto") => end += 2,
                    _ => {}
                }
                // «de la tarde», «de la noche», «de la mañana».
                let mut period = false;
                if w(end + 1) == "de" && w(end + 2) == "la" {
                    match w(end + 3) {
                        "tarde" => {
                            if h < 12 {
                                h += 12;
                            }
                            period = true;
                        }
                        "noche" => {
                            if h == 12 {
                                h = 0;
                            } else if (6..12).contains(&h) {
                                h += 12;
                            }
                            period = true;
                        }
                        "mañana" | "madrugada" => {
                            if h == 12 {
                                h = 0;
                            }
                            period = true;
                        }
                        _ => {}
                    }
                    if period {
                        end += 3;
                    }
                } else if matches!(w(end + 1), "pm" | "am") {
                    if w(end + 1) == "pm" && h < 12 {
                        h += 12;
                    }
                    period = true;
                    end += 1;
                }
                // Sin más pistas, «a las 6» es de tarde: nadie queda a las 6 de la mañana.
                if !period && !explicit && (1..=7).contains(&h) {
                    h += 12;
                }
                if !period && explicit && h <= 7 && w(j).len() <= 2 {
                    h += 12;
                }
                if let Some(time) = NaiveTime::from_hms_opt(h % 24, m, 0) {
                    f.time = Some(time);
                    f.vague_time = false;
                    mark(&mut f, i, end);
                    i = end + 1;
                    continue;
                }
            }
            // Partes del día y mediodía.
            let part = match (s, w(i + 1), w(i + 2)) {
                ("al" | "a", "mediodia", _) => Some((12, 0, i + 1)),
                ("mediodia", _, _) => Some((12, 0, i)),
                ("medianoche", _, _) => Some((0, 0, i)),
                ("por" | "esta" | "de", "la", "mañana") | ("por" | "esta", "mañana", _) if f.time.is_none() => {
                    Some((9, 0, if w(i + 1) == "la" { i + 2 } else { i + 1 }))
                }
                ("por" | "esta" | "de", "la", "tarde") | ("esta", "tarde", _) if f.time.is_none() => {
                    Some((17, 0, if w(i + 1) == "la" { i + 2 } else { i + 1 }))
                }
                ("por" | "esta" | "de", "la", "noche") | ("esta", "noche", _) if f.time.is_none() => {
                    Some((21, 0, if w(i + 1) == "la" { i + 2 } else { i + 1 }))
                }
                _ => None,
            };
            if let Some((h, m, end)) = part {
                if s == "esta" && f.date.is_none() {
                    f.date = Some(today);
                }
                f.time = NaiveTime::from_hms_opt(h, m, 0);
                f.vague_time = !matches!(s, "mediodia" | "medianoche") && w(i + 1) != "mediodia";
                mark(&mut f, i, end);
                i = end + 1;
                continue;
            }
        }
        i += 1;
    }

    if f.first == usize::MAX {
        return None;
    }
    // Las palabras de enlace justo antes («a», «para el») también se quitan.
    let mut first = f.first;
    while first > 0 && CONNECTORS.contains(&w(first - 1)) && f.first - first < 2 {
        first -= 1;
    }
    let span = (t[first].start, t[f.last].end);

    if let Some(d) = f.offset {
        let at = now + d;
        let at = match (f.time, d.num_days() > 0) {
            (Some(time), true) => at.date().and_time(time),
            _ => at,
        };
        return Some(When { at, has_day: true, has_time: true, repeat: f.repeat, span });
    }
    let has_day = f.date.is_some();
    let has_time = f.time.is_some();
    let time = f.time.unwrap_or_else(|| NaiveTime::from_hms_opt(9, 0, 0).unwrap());
    let date = match (f.date, &f.repeat) {
        (Some(d), _) => d,
        (None, Some(Repeat::Weekly(days))) => next_weekday(today, now.time(), time, days),
        // Solo hora: hoy si aún no ha pasado; si no, mañana.
        (None, _) => {
            if time > now.time() {
                today
            } else {
                today + Duration::days(1)
            }
        }
    };
    Some(When { at: date.and_time(time), has_day, has_time, repeat: f.repeat, span })
}

/// El día `d` de este mes si aún no ha pasado; si no, del mes que viene.
fn day_of_month(d: u32, today: NaiveDate) -> Option<NaiveDate> {
    let this = NaiveDate::from_ymd_opt(today.year(), today.month(), d);
    match this {
        Some(x) if x >= today => Some(x),
        _ => {
            let (y, m) = if today.month() == 12 { (today.year() + 1, 1) } else { (today.year(), today.month() + 1) };
            NaiveDate::from_ymd_opt(y, m, d)
        }
    }
}

/// El próximo de esos días de la semana (hoy cuenta si la hora no ha pasado).
pub fn next_weekday(today: NaiveDate, now: NaiveTime, at: NaiveTime, days: &[Weekday]) -> NaiveDate {
    (0..8)
        .map(|k| today + Duration::days(k))
        .find(|d| days.contains(&d.weekday()) && (*d != today || at > now))
        .unwrap_or(today + Duration::days(7))
}

/// La siguiente vez que toca algo que se repite, después de `after`.
pub fn next_occurrence(repeat: &Repeat, at: NaiveTime, after: NaiveDateTime) -> NaiveDateTime {
    match repeat {
        Repeat::Daily => {
            let today = after.date().and_time(at);
            if today > after { today } else { today + Duration::days(1) }
        }
        Repeat::Weekly(days) => next_weekday(after.date(), after.time(), at, days).and_time(at),
    }
}

/// «jue 10 dic, 18:00» / «mañana, 9:00» / «hoy, 18:30».
pub fn describe(at: NaiveDateTime, has_time: bool, now: NaiveDateTime) -> String {
    const WD: [&str; 7] = ["lun", "mar", "mié", "jue", "vie", "sáb", "dom"];
    const MO: [&str; 12] = ["ene", "feb", "mar", "abr", "may", "jun", "jul", "ago", "sep", "oct", "nov", "dic"];
    let days = (at.date() - now.date()).num_days();
    let day = match days {
        0 => "hoy".to_string(),
        1 => "mañana".to_string(),
        _ => {
            let mut s = format!("{} {} {}", WD[at.weekday().num_days_from_monday() as usize], at.day(), MO[at.month0() as usize]);
            if at.year() != now.year() {
                s.push_str(&format!(" {}", at.year()));
            }
            s
        }
    };
    if has_time { format!("{day}, {}", at.format("%-H:%M")) } else { day }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Sábado 5 de diciembre de 2026, 13:18.
    fn now() -> NaiveDateTime {
        NaiveDate::from_ymd_opt(2026, 12, 5).unwrap().and_hms_opt(13, 18, 0).unwrap()
    }

    fn at(text: &str) -> (String, bool, bool) {
        let w = find(text, now()).unwrap_or_else(|| panic!("sin fecha en «{text}»"));
        (w.at.format("%Y-%m-%d %H:%M").to_string(), w.has_day, w.has_time)
    }

    #[test]
    fn days_and_times() {
        assert_eq!(at("quedamos el jueves 10 a las 18:00 en Calle del Pez 4").0, "2026-12-10 18:00");
        assert_eq!(at("mañana a las 6 de la tarde").0, "2026-12-06 18:00");
        assert_eq!(at("mañana por la mañana").0, "2026-12-06 09:00");
        assert_eq!(at("pasado mañana a las 9").0, "2026-12-07 09:00");
        assert_eq!(at("el martes a las 10 y media").0, "2026-12-08 10:30");
        assert_eq!(at("el sábado que viene").0, "2026-12-12 09:00");
        assert_eq!(at("el 15 de enero a las 11:15").0, "2027-01-15 11:15");
        assert_eq!(at("cita el 22 de diciembre de 2026 a las 9:30").0, "2026-12-22 09:30");
        assert_eq!(at("reunión 14/12 18h").0, "2026-12-14 18:00");
        assert_eq!(at("entrega 2026-12-18").0, "2026-12-18 09:00");
        assert_eq!(at("el 20 a las 8 de la noche").0, "2026-12-20 20:00");
        assert_eq!(at("a las 7 menos cuarto").0, "2026-12-05 18:45");
        assert_eq!(at("esta noche").0, "2026-12-05 21:00");
        assert_eq!(at("al mediodía").0, "2026-12-06 12:00");
        assert_eq!(at("el viernes 18 de diciembre por la tarde").0, "2026-12-18 17:00");
    }

    #[test]
    fn offsets() {
        assert_eq!(at("en 20 minutos").0, "2026-12-05 13:38");
        assert_eq!(at("dentro de 2 horas").0, "2026-12-05 15:18");
        assert_eq!(at("en media hora").0, "2026-12-05 13:48");
        assert_eq!(at("dentro de 3 días a las 10").0, "2026-12-08 10:00");
    }

    #[test]
    fn repeats() {
        let w = find("todos los lunes a las 9", now()).unwrap();
        assert_eq!(w.repeat, Some(Repeat::Weekly(vec![Weekday::Mon])));
        assert_eq!(w.at.format("%Y-%m-%d %H:%M").to_string(), "2026-12-07 09:00");
        let w = find("cada día a las 8", now()).unwrap();
        assert_eq!(w.repeat, Some(Repeat::Daily));
        assert_eq!(w.at.format("%Y-%m-%d %H:%M").to_string(), "2026-12-06 08:00");
        let w = find("todos los días a las 8 de la mañana", now()).unwrap();
        assert_eq!(w.at.format("%Y-%m-%d %H:%M").to_string(), "2026-12-06 08:00");
        let w = find("cada martes y jueves a las 19:00", now()).unwrap();
        assert_eq!(w.repeat, Some(Repeat::Weekly(vec![Weekday::Tue, Weekday::Thu])));
    }

    #[test]
    fn rest_of_the_text() {
        let text = "llamar al taller el martes por la mañana";
        let w = find(text, now()).unwrap();
        assert_eq!(w.rest(text), "llamar al taller");
        let text = "Recoger a Lucía a las 17:30";
        assert_eq!(find(text, now()).unwrap().rest(text), "Recoger a Lucía");
        let text = "en 20 minutos sacar la ropa";
        assert_eq!(find(text, now()).unwrap().rest(text), "sacar la ropa");
    }

    #[test]
    fn no_dates_where_there_are_none() {
        assert!(find("Hola, ¿qué tal estás?", now()).is_none());
        assert!(find("Tengo 3 gatos y 2 perros", now()).is_none());
        assert!(find("La mañana es tranquila", now()).is_none());
    }

    #[test]
    fn flags_say_what_was_said() {
        assert_eq!(at("a las 18:00"), ("2026-12-05 18:00".into(), false, true));
        assert_eq!(at("el jueves"), ("2026-12-10 09:00".into(), true, false));
    }

    #[test]
    fn describes_dates_briefly() {
        let n = now();
        let d = NaiveDate::from_ymd_opt(2026, 12, 10).unwrap().and_hms_opt(18, 0, 0).unwrap();
        assert_eq!(describe(d, true, n), "jue 10 dic, 18:00");
        assert_eq!(describe(n + Duration::days(1), false, n), "mañana");
    }
}
