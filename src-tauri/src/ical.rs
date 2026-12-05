//! Lector de calendarios iCal (RFC 5545), lo justo para saber qué tienes
//! hoy y mañana: eventos sueltos, repeticiones básicas (diaria, semanal con
//! días, mensual, anual; INTERVAL, COUNT, UNTIL), excepciones (EXDATE) y
//! cambios de una sola sesión (RECURRENCE-ID). Las horas con zona se toman
//! como hora local; las UTC («Z») se pasan a la hora del equipo.

use std::collections::HashSet;
use std::sync::LazyLock;

use chrono::{Datelike, Duration, NaiveDate, NaiveDateTime, NaiveTime, TimeZone, Weekday};
use regex_lite::Regex;
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Event {
    pub title: String,
    pub start: NaiveDateTime,
    pub end: NaiveDateTime,
    pub all_day: bool,
    #[serde(default)]
    pub location: Option<String>,
    /// Enlace para unirse (Meet, Teams, Zoom…), si lo hay.
    #[serde(default)]
    pub link: Option<String>,
}

static LINK: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"https://(?:meet\.google\.com|teams\.microsoft\.com|teams\.live\.com|(?:[\w-]+\.)?zoom\.us|meet\.jit\.si|[\w-]+\.webex\.com)/[^\s<>\x22\\]+").unwrap()
});

/// Desdobla las líneas partidas (las que empiezan por espacio o tab).
fn unfold(text: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for line in text.split('\n') {
        let line = line.strip_suffix('\r').unwrap_or(line);
        if (line.starts_with(' ') || line.starts_with('\t')) && !out.is_empty() {
            out.last_mut().unwrap().push_str(&line[1..]);
        } else {
            out.push(line.to_string());
        }
    }
    out
}

struct Prop {
    name: String,
    params: String,
    value: String,
}

fn prop(line: &str) -> Option<Prop> {
    let colon = {
        // El primer «:» que no está entre comillas de un parámetro.
        let mut q = false;
        line.char_indices().find(|(_, c)| {
            if *c == '"' {
                q = !q;
            }
            *c == ':' && !q
        })?.0
    };
    let (head, value) = (&line[..colon], &line[colon + 1..]);
    let (name, params) = head.split_once(';').unwrap_or((head, ""));
    Some(Prop { name: name.to_uppercase(), params: params.to_uppercase(), value: value.to_string() })
}

fn unescape(s: &str) -> String {
    s.replace("\\n", "\n").replace("\\N", "\n").replace("\\,", ",").replace("\\;", ";").replace("\\\\", "\\")
}

/// Fecha u hora de iCal → (hora local, solo fecha).
fn when(value: &str, params: &str) -> Option<(NaiveDateTime, bool)> {
    let v = value.trim();
    if params.contains("VALUE=DATE") && !params.contains("VALUE=DATE-TIME") || v.len() == 8 {
        let d = NaiveDate::parse_from_str(&v[..8.min(v.len())], "%Y%m%d").ok()?;
        return Some((d.and_time(NaiveTime::MIN), true));
    }
    if let Some(utc) = v.strip_suffix('Z') {
        let t = NaiveDateTime::parse_from_str(utc, "%Y%m%dT%H%M%S").ok()?;
        let local = chrono::Utc.from_utc_datetime(&t).with_timezone(&chrono::Local).naive_local();
        return Some((local, false));
    }
    NaiveDateTime::parse_from_str(v, "%Y%m%dT%H%M%S").ok().map(|t| (t, false))
}

/// Duración «PT1H30M», «P1D».
fn duration(v: &str) -> Option<Duration> {
    let v = v.trim().trim_start_matches('+');
    let neg = v.starts_with('-');
    let v = v.trim_start_matches('-').strip_prefix('P')?;
    let mut total = Duration::zero();
    let mut num = String::new();
    for c in v.chars() {
        match c {
            '0'..='9' => num.push(c),
            'T' => {}
            'W' | 'D' | 'H' | 'M' | 'S' => {
                let n: i64 = num.parse().ok()?;
                num.clear();
                total += match c {
                    'W' => Duration::weeks(n),
                    'D' => Duration::days(n),
                    'H' => Duration::hours(n),
                    'M' => Duration::minutes(n),
                    _ => Duration::seconds(n),
                };
            }
            _ => return None,
        }
    }
    Some(if neg { -total } else { total })
}

#[derive(Default)]
struct Raw {
    uid: String,
    title: String,
    start: Option<(NaiveDateTime, bool)>,
    end: Option<NaiveDateTime>,
    dur: Option<Duration>,
    location: Option<String>,
    text: String,
    rrule: Option<String>,
    exdates: HashSet<NaiveDateTime>,
    recurrence_id: Option<NaiveDateTime>,
    cancelled: bool,
}

fn weekday(code: &str) -> Option<Weekday> {
    let c = code.trim_start_matches(|ch: char| ch == '+' || ch == '-' || ch.is_ascii_digit());
    Some(match c {
        "MO" => Weekday::Mon,
        "TU" => Weekday::Tue,
        "WE" => Weekday::Wed,
        "TH" => Weekday::Thu,
        "FR" => Weekday::Fri,
        "SA" => Weekday::Sat,
        "SU" => Weekday::Sun,
        _ => return None,
    })
}

fn add_months(d: NaiveDate, months: i32) -> Option<NaiveDate> {
    let total = d.year() * 12 + d.month0() as i32 + months;
    NaiveDate::from_ymd_opt(total.div_euclid(12), total.rem_euclid(12) as u32 + 1, d.day())
}

/// Las veces que ocurre un evento que se repite, dentro de [from, to).
fn expand(start: NaiveDateTime, rule: &str, from: NaiveDateTime, to: NaiveDateTime, ex: &HashSet<NaiveDateTime>) -> Vec<NaiveDateTime> {
    let mut freq = "";
    let mut interval = 1i64;
    let mut count: Option<usize> = None;
    let mut until: Option<NaiveDateTime> = None;
    let mut byday: Vec<Weekday> = Vec::new();
    for part in rule.split(';') {
        let Some((k, v)) = part.split_once('=') else { continue };
        match k.to_uppercase().as_str() {
            "FREQ" => freq = if v.eq_ignore_ascii_case("DAILY") { "D" } else if v.eq_ignore_ascii_case("WEEKLY") { "W" } else if v.eq_ignore_ascii_case("MONTHLY") { "M" } else if v.eq_ignore_ascii_case("YEARLY") { "Y" } else { "" },
            "INTERVAL" => interval = v.parse().unwrap_or(1).max(1),
            "COUNT" => count = v.parse().ok(),
            "UNTIL" => until = when(v, "").map(|(t, all_day)| if all_day { t + Duration::days(1) - Duration::seconds(1) } else { t }),
            "BYDAY" => byday = v.split(',').filter_map(weekday).collect(),
            _ => {}
        }
    }
    if freq.is_empty() {
        return vec![start];
    }
    let mut out = Vec::new();
    let mut n = 0usize;
    let mut i = 0i64;
    let limit = until.map_or(to, |u| u.min(to));
    // Un tope por si el calendario trae algo raro.
    while i < 5000 {
        let base: Vec<NaiveDateTime> = match freq {
            "D" => vec![start + Duration::days(i * interval)],
            "W" if !byday.is_empty() => {
                let monday = start.date() - Duration::days(start.weekday().num_days_from_monday() as i64) + Duration::weeks(i * interval);
                let mut v: Vec<NaiveDateTime> = byday.iter().map(|d| (monday + Duration::days(d.num_days_from_monday() as i64)).and_time(start.time())).filter(|t| *t >= start).collect();
                v.sort();
                v
            }
            "W" => vec![start + Duration::weeks(i * interval)],
            "M" => add_months(start.date(), (i * interval) as i32).map(|d| d.and_time(start.time())).into_iter().collect(),
            _ => add_months(start.date(), (i * interval * 12) as i32).map(|d| d.and_time(start.time())).into_iter().collect(),
        };
        i += 1;
        let first = base.first().copied();
        for t in base {
            if t > limit || count.is_some_and(|c| n >= c) {
                return out;
            }
            n += 1;
            if t >= from && !ex.contains(&t) {
                out.push(t);
            }
        }
        if first.is_some_and(|f| f > limit) {
            break;
        }
    }
    out
}

/// Eventos que empiezan (o siguen en curso) entre `from` y `to`, por orden.
pub fn parse(text: &str, from: NaiveDateTime, to: NaiveDateTime) -> Vec<Event> {
    let mut raws: Vec<Raw> = Vec::new();
    let mut cur: Option<Raw> = None;
    for line in unfold(text) {
        let Some(p) = prop(&line) else { continue };
        match (p.name.as_str(), p.value.trim().to_uppercase().as_str()) {
            ("BEGIN", "VEVENT") => cur = Some(Raw::default()),
            ("END", "VEVENT") => raws.extend(cur.take()),
            _ => {
                let Some(r) = cur.as_mut() else { continue };
                match p.name.as_str() {
                    "UID" => r.uid = p.value.trim().to_string(),
                    "SUMMARY" => r.title = unescape(p.value.trim()),
                    "DTSTART" => r.start = when(&p.value, &p.params),
                    "DTEND" => r.end = when(&p.value, &p.params).map(|w| w.0),
                    "DURATION" => r.dur = duration(&p.value),
                    "LOCATION" => r.location = Some(unescape(p.value.trim())).filter(|s| !s.is_empty()),
                    "DESCRIPTION" | "URL" | "X-GOOGLE-CONFERENCE" | "X-MICROSOFT-SKYPETEAMSMEETINGURL" => {
                        r.text.push_str(&unescape(&p.value));
                        r.text.push('\n');
                    }
                    "RRULE" => r.rrule = Some(p.value.trim().to_string()),
                    "EXDATE" => {
                        for v in p.value.split(',') {
                            if let Some((t, _)) = when(v, &p.params) {
                                r.exdates.insert(t);
                            }
                        }
                    }
                    "RECURRENCE-ID" => r.recurrence_id = when(&p.value, &p.params).map(|w| w.0),
                    "STATUS" => r.cancelled = p.value.trim().eq_ignore_ascii_case("CANCELLED"),
                    _ => {}
                }
            }
        }
    }
    // Sesiones movidas o canceladas de una serie: la serie no las repite.
    let overridden: HashSet<(String, NaiveDateTime)> = raws.iter().filter_map(|r| Some((r.uid.clone(), r.recurrence_id?))).collect();
    let mut out = Vec::new();
    for r in &raws {
        let Some((start, all_day)) = r.start else { continue };
        if r.cancelled {
            continue;
        }
        let len = r.end.map(|e| e - start).or(r.dur).unwrap_or(if all_day { Duration::days(1) } else { Duration::hours(1) }).max(Duration::zero());
        let starts = match (&r.rrule, r.recurrence_id) {
            (Some(rule), None) => expand(start, rule, from - len, to, &r.exdates),
            _ => vec![start],
        };
        let link = LINK.find(&format!("{}\n{}", r.location.clone().unwrap_or_default(), r.text)).map(|m| m.as_str().trim_end_matches(['.', ',', ')', '>']).to_string());
        for s in starts {
            if r.recurrence_id.is_none() && r.rrule.is_some() && overridden.contains(&(r.uid.clone(), s)) {
                continue;
            }
            let e = s + len;
            if e > from && s < to {
                out.push(Event {
                    title: if r.title.is_empty() { "(sin título)".into() } else { r.title.clone() },
                    start: s,
                    end: e,
                    all_day,
                    location: r.location.clone().filter(|l| !LINK.is_match(l)),
                    link: link.clone(),
                });
            }
        }
    }
    out.sort_by_key(|e| (e.start, e.title.clone()));
    out
}

/// webcal:// → https://; el resto se deja como está. `None` si no parece
/// una dirección de calendario.
pub fn normalize_url(raw: &str) -> Option<String> {
    let t = raw.trim().trim_matches(['<', '>', '"']);
    let url = if let Some(rest) = t.strip_prefix("webcal://") { format!("https://{rest}") } else { t.to_string() };
    let ok = url.starts_with("https://") && !url.contains(char::is_whitespace) && url.len() > 12;
    ok.then_some(url)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dt(s: &str) -> NaiveDateTime {
        NaiveDateTime::parse_from_str(s, "%Y-%m-%d %H:%M").unwrap()
    }

    const CAL: &str = "BEGIN:VCALENDAR\r\nVERSION:2.0\r\n\
BEGIN:VEVENT\r\nUID:a\r\nSUMMARY:Dentista\r\nDTSTART;TZID=Europe/Madrid:20261207T100000\r\nDTEND;TZID=Europe/Madrid:20261207T103000\r\nLOCATION:Clínica Sonrisas\\, Madrid\r\nEND:VEVENT\r\n\
BEGIN:VEVENT\r\nUID:b\r\nSUMMARY:Daily del equipo\r\nDTSTART;TZID=Europe/Madrid:20261201T093000\r\nDURATION:PT15M\r\nRRULE:FREQ=WEEKLY;BYDAY=MO,TU,WE,TH,FR\r\nEXDATE;TZID=Europe/Madrid:20261208T093000\r\nDESCRIPTION:Únete: https://meet.google.com/abc-defg-hij\\nGracias\r\nEND:VEVENT\r\n\
BEGIN:VEVENT\r\nUID:b\r\nRECURRENCE-ID;TZID=Europe/Madrid:20261209T093000\r\nSUMMARY:Daily del equipo (movida)\r\nDTSTART;TZID=Europe/Madrid:20261209T110000\r\nDURATION:PT15M\r\nEND:VEVENT\r\n\
BEGIN:VEVENT\r\nUID:c\r\nSUMMARY:Cumpleaños de Ana\r\nDTSTART;VALUE=DATE:20261210\r\nRRULE:FREQ=YEARLY\r\nEND:VEVENT\r\n\
BEGIN:VEVENT\r\nUID:d\r\nSUMMARY:Cancelada\r\nDTSTART:20261207T120000\r\nSTATUS:CANCELLED\r\nEND:VEVENT\r\n\
BEGIN:VEVENT\r\nUID:e\r\nSUMMARY:Una línea muy larga que el servidor partió en\r\n  dos trozos\r\nDTSTART:20261211T170000\r\nDTEND:20261211T180000\r\nEND:VEVENT\r\n\
END:VCALENDAR\r\n";

    #[test]
    fn reads_a_week() {
        let ev = parse(CAL, dt("2026-12-07 00:00"), dt("2026-12-12 00:00"));
        let names: Vec<String> = ev.iter().map(|e| format!("{} {}", e.start.format("%d %H:%M"), e.title)).collect();
        assert_eq!(
            names,
            vec![
                "07 09:30 Daily del equipo",
                "07 10:00 Dentista",
                "09 11:00 Daily del equipo (movida)",
                "10 00:00 Cumpleaños de Ana",
                "10 09:30 Daily del equipo",
                "11 09:30 Daily del equipo",
                "11 17:00 Una línea muy larga que el servidor partió en dos trozos",
            ]
        );
        let dentista = ev.iter().find(|e| e.title == "Dentista").unwrap();
        assert_eq!(dentista.location.as_deref(), Some("Clínica Sonrisas, Madrid"));
        assert_eq!(dentista.end, dt("2026-12-07 10:30"));
        let daily = &ev[0];
        assert_eq!(daily.link.as_deref(), Some("https://meet.google.com/abc-defg-hij"));
        assert_eq!(daily.end, dt("2026-12-07 09:45"));
        assert!(ev.iter().find(|e| e.title.starts_with("Cumple")).unwrap().all_day);
    }

    #[test]
    fn counts_and_untils() {
        let cal = "BEGIN:VEVENT\nUID:x\nSUMMARY:Curso\nDTSTART:20261201T180000\nRRULE:FREQ=DAILY;INTERVAL=2;COUNT=3\nEND:VEVENT\nBEGIN:VEVENT\nUID:y\nSUMMARY:Pilates\nDTSTART:20261102T190000\nRRULE:FREQ=WEEKLY;UNTIL=20261207T235959Z\nEND:VEVENT\nBEGIN:VEVENT\nUID:z\nSUMMARY:Alquiler\nDTSTART;VALUE=DATE:20260101\nRRULE:FREQ=MONTHLY\nEND:VEVENT";
        let ev = parse(cal, dt("2026-12-01 00:00"), dt("2026-12-31 00:00"));
        let curso: Vec<_> = ev.iter().filter(|e| e.title == "Curso").map(|e| e.start.day()).collect();
        assert_eq!(curso, vec![1, 3, 5]);
        let pilates: Vec<_> = ev.iter().filter(|e| e.title == "Pilates").map(|e| e.start.day()).collect();
        assert_eq!(pilates, vec![7]);
        assert_eq!(ev.iter().filter(|e| e.title == "Alquiler").count(), 1);
    }

    #[test]
    fn urls() {
        assert_eq!(normalize_url("webcal://p01-caldav.icloud.com/x.ics").as_deref(), Some("https://p01-caldav.icloud.com/x.ics"));
        assert_eq!(normalize_url(" https://calendar.google.com/calendar/ical/x/private-abc/basic.ics ").as_deref(), Some("https://calendar.google.com/calendar/ical/x/private-abc/basic.ics"));
        assert_eq!(normalize_url("http://inseguro.com/x.ics"), None);
        assert_eq!(normalize_url("hola"), None);
    }

    #[test]
    fn durations() {
        assert_eq!(duration("PT1H30M"), Some(Duration::minutes(90)));
        assert_eq!(duration("P1D"), Some(Duration::days(1)));
    }
}
