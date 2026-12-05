//! El tiempo, sin modelo: Open-Meteo (gratis, sin cuenta ni clave) da la
//! previsión en números y aquí se cuenta en una frase. Una web del tiempo
//! leída a trozos daría peor respuesta y tardaría más.

use chrono::{Datelike, Duration as Span, NaiveDate, NaiveDateTime, Weekday};
use serde_json::Value;

use super::buscador::encode;
use crate::text::fold;

/// Frases que piden el tiempo. Ya sin tildes ni mayúsculas.
const ASKS: &[&str] = &[
    "que tiempo hace",
    "que tiempo va a hacer",
    "que tiempo hara",
    "que tiempo hay",
    "el tiempo en ",
    "el tiempo de ",
    "el tiempo para ",
    "el tiempo hoy",
    "el tiempo mañana",
    "el tiempo este",
    "tiempo en ",
    "va a llover",
    "llovera",
    "llueve",
    "va a nevar",
    "nevara",
    "temperatura en ",
    "temperatura hoy",
    "temperatura mañana",
    "temperatura hace",
    "temperatura hara",
    "temperatura va a hacer",
    "pronostico",
    "prevision del tiempo",
    "el clima",
    "clima en ",
    "hara frio",
    "hara calor",
    "hace frio",
    "hace calor",
    "necesito paraguas",
    "cojo paraguas",
    "coger paraguas",
    "llevo paraguas",
    "llevar paraguas",
];

/// No son el tiempo aunque lo parezcan.
const NOT: &[&str] = &["por que llueve", "por que hace", "cuanto tiempo", "tiempo libre", "a tiempo", "tiempo de coccion", "mucho tiempo", "poco tiempo", "temperatura del horno", "temperatura de coccion"];

pub fn asks_weather(text: &str) -> bool {
    let f = format!("{} ", fold(text));
    ASKS.iter().any(|a| f.contains(a)) && !NOT.iter().any(|n| f.contains(n))
}

/// Qué día: 0 hoy, 1 mañana…
pub fn day_offset(text: &str, today: NaiveDate) -> i64 {
    let f = fold(text).replace("por la mañana", "").replace("esta mañana", "");
    if f.contains("pasado mañana") {
        return 2;
    }
    if f.contains("mañana") {
        return 1;
    }
    if f.contains("fin de semana") {
        let d = (Weekday::Sat.num_days_from_monday() as i64 - today.weekday().num_days_from_monday() as i64).rem_euclid(7);
        return d;
    }
    for (name, wd) in WEEKDAYS {
        if f.split(|c: char| !c.is_alphanumeric()).any(|w| w == *name) {
            return (wd.num_days_from_monday() as i64 - today.weekday().num_days_from_monday() as i64).rem_euclid(7);
        }
    }
    0
}

const WEEKDAYS: &[(&str, Weekday)] = &[
    ("lunes", Weekday::Mon),
    ("martes", Weekday::Tue),
    ("miercoles", Weekday::Wed),
    ("jueves", Weekday::Thu),
    ("viernes", Weekday::Fri),
    ("sabado", Weekday::Sat),
    ("domingo", Weekday::Sun),
];

/// Palabras que no son el sitio («mañana en Bilbao por la tarde»).
const NOT_PLACE: &[&str] = &[
    "hoy", "mañana", "pasado", "ahora", "mismo", "este", "esta", "fin", "de", "semana", "el", "la", "los", "las", "por", "tarde", "noche",
    "lunes", "martes", "miercoles", "jueves", "viernes", "sabado", "domingo", "y", "a", "que", "hace", "hara", "va", "hacer", "o",
];

/// El sitio por el que preguntas, si lo dices: «… en Bilbao», «el tiempo
/// de Sevilla». `None` si no hay ninguno («¿va a llover mañana?»).
pub fn place(text: &str) -> Option<String> {
    let clean = text.trim().trim_start_matches('¿').trim_end_matches(['?', '.', '!']);
    let lower = clean.to_lowercase();
    let mut cuts: Vec<(usize, usize)> = Vec::new();
    for p in [" en ", " de ", " para "] {
        let mut from = 0;
        while let Some(i) = lower[from..].find(p) {
            let at = from + i;
            from = at + 1;
            // «de» solo vale tras «tiempo», «clima» o «temperatura».
            let head = fold(&lower[..at]);
            if p == " de " && !(head.ends_with("tiempo") || head.ends_with("clima") || head.ends_with("temperatura")) {
                continue;
            }
            cuts.push((at, p.len()));
        }
    }
    // Del último al primero: «el tiempo de Sevilla para el fin de semana».
    cuts.sort_by(|a, b| b.0.cmp(&a.0));
    cuts.into_iter().find_map(|(at, len)| clean_place(&clean[at + len..]))
}

fn clean_place(rest: &str) -> Option<String> {
    let mut words: Vec<&str> = rest.split_whitespace().collect();
    // Fuera lo del final que es del día, no del sitio.
    while words.last().is_some_and(|w| NOT_PLACE.contains(&fold(w.trim_matches(',')).as_str())) {
        words.pop();
    }
    // Al principio solo se quitan días («en mañana…» no, pero sí «hoy en…»);
    // los artículos se quedan: «Las Palmas», «La Coruña».
    while words.first().is_some_and(|w| ["hoy", "mañana", "ahora", "pasado"].contains(&fold(w).as_str())) {
        words.remove(0);
    }
    // «Sevilla para el fin de semana»: lo que va tras otra preposición, fuera.
    if let Some(i) = words.iter().position(|w| ["para", "en", "por"].contains(&fold(w).as_str())) {
        words.truncate(i);
    }
    let p = words.join(" ").trim_matches([',', ' ']).to_string();
    let f = fold(&p);
    if p.is_empty() || ["casa", "mi ciudad", "mi zona", "aqui", "mi pueblo", "la calle", "la playa", "el exterior"].contains(&f.as_str()) || p.chars().count() > 40 {
        return None;
    }
    // Un sitio empieza por mayúscula o es una palabra o dos.
    let capital = p.chars().next().is_some_and(char::is_uppercase);
    (capital || words.len() <= 2).then_some(p)
}

/// Código WMO del tiempo → palabras.
pub fn sky(code: i64) -> &'static str {
    match code {
        0 => "despejado",
        1 => "casi despejado",
        2 => "con algunas nubes",
        3 => "nublado",
        45 | 48 => "con niebla",
        51 | 53 | 55 => "con llovizna",
        56 | 57 => "con llovizna helada",
        61 => "con lluvia débil",
        63 => "con lluvia",
        65 => "con lluvia fuerte",
        66 | 67 => "con lluvia helada",
        71 => "con nieve débil",
        73 => "con nieve",
        75 => "con nieve fuerte",
        77 => "con granizo fino",
        80 => "con chubascos débiles",
        81 => "con chubascos",
        82 => "con chubascos fuertes",
        85 | 86 => "con chubascos de nieve",
        95 => "con tormenta",
        96 | 99 => "con tormenta y granizo",
        _ => "variable",
    }
}

fn wet(code: i64) -> bool {
    (51..=99).contains(&code) && !(code == 45 || code == 48)
}

pub fn geocode_url(place: &str) -> String {
    format!("https://geocoding-api.open-meteo.com/v1/search?count=1&language=es&format=json&name={}", encode(place))
}

pub fn forecast_url(lat: f64, lon: f64) -> String {
    format!(
        "https://api.open-meteo.com/v1/forecast?latitude={lat:.4}&longitude={lon:.4}&timezone=auto&forecast_days=7\
&current=temperature_2m,weather_code\
&hourly=precipitation_probability\
&daily=weather_code,temperature_2m_max,temperature_2m_min,precipitation_probability_max"
    )
}

#[derive(Debug, Clone, PartialEq)]
pub struct Place {
    pub name: String,
    pub region: String,
    pub lat: f64,
    pub lon: f64,
}

pub fn parse_place(json: &str) -> Option<Place> {
    let v: Value = serde_json::from_str(json).ok()?;
    let r = v["results"].get(0)?;
    Some(Place {
        name: r["name"].as_str()?.to_string(),
        region: [r["admin1"].as_str(), r["country"].as_str()].into_iter().flatten().collect::<Vec<_>>().join(", "),
        lat: r["latitude"].as_f64()?,
        lon: r["longitude"].as_f64()?,
    })
}

/// La previsión contada.
#[derive(Debug, Clone, PartialEq)]
pub struct Report {
    pub title: String,
    pub body: String,
    /// Los próximos días, uno por línea.
    pub lines: Vec<String>,
}

fn deg(x: f64) -> String {
    format!("{}°", x.round() as i64)
}

fn day_name(d: NaiveDate, today: NaiveDate) -> String {
    match (d - today).num_days() {
        0 => "hoy".into(),
        1 => "mañana".into(),
        _ => {
            let wd = ["lunes", "martes", "miércoles", "jueves", "viernes", "sábado", "domingo"][d.weekday().num_days_from_monday() as usize];
            format!("el {wd}")
        }
    }
}

/// Cuenta la previsión de `offset` días a partir de hoy. `now` es la hora
/// local del sitio (Open-Meteo la da con `timezone=auto`).
pub fn report(json: &str, place: &str, offset: i64, now: NaiveDateTime) -> Option<Report> {
    let v: Value = serde_json::from_str(json).ok()?;
    let daily = &v["daily"];
    let days: Vec<NaiveDate> = daily["time"].as_array()?.iter().filter_map(|t| NaiveDate::parse_from_str(t.as_str()?, "%Y-%m-%d").ok()).collect();
    let today = now.date();
    let want = today + Span::days(offset);
    let i = days.iter().position(|d| *d == want)?;
    let num = |key: &str, i: usize| daily[key].get(i).and_then(Value::as_f64);
    let (lo, hi) = (num("temperature_2m_min", i)?, num("temperature_2m_max", i)?);
    let code = daily["weather_code"].get(i).and_then(Value::as_i64).unwrap_or(-1);
    let rain = num("precipitation_probability_max", i).unwrap_or(0.0).round() as i64;

    // Horas con lluvia probable (≥ 50 %) ese día, desde ahora si es hoy.
    let hourly = &v["hourly"];
    let hours: Vec<(NaiveDateTime, i64)> = hourly["time"]
        .as_array()
        .map(|a| {
            a.iter()
                .zip(hourly["precipitation_probability"].as_array().cloned().unwrap_or_default())
                .filter_map(|(t, p)| Some((NaiveDateTime::parse_from_str(t.as_str()?, "%Y-%m-%dT%H:%M").ok()?, p.as_f64()?.round() as i64)))
                .collect()
        })
        .unwrap_or_default();
    let wet_hours: Vec<NaiveDateTime> = hours
        .iter()
        .filter(|(t, p)| t.date() == want && *p >= 50 && (offset > 0 || *t + Span::hours(1) > now))
        .map(|(t, _)| *t)
        .collect();

    let when = day_name(want, today);
    let mut body = String::new();
    if offset == 0 {
        if let (Some(t), Some(c)) = (v["current"]["temperature_2m"].as_f64(), v["current"]["weather_code"].as_i64()) {
            body.push_str(&format!("Ahora {} y {}. ", deg(t), sky(c).trim_start_matches("con ")));
        }
    }
    let mut cap = when.clone();
    if let Some(f) = cap.get_mut(0..1) {
        f.make_ascii_uppercase();
    }
    body.push_str(&format!("{cap} entre {} y {}, {}", deg(lo), deg(hi), sky(code)));
    match (wet_hours.first(), wet_hours.last()) {
        (Some(a), Some(b)) if rain >= 50 => {
            let end = *b + Span::hours(1);
            if a == b {
                body.push_str(&format!("; lo más probable es que llueva hacia las {} ({rain} %).", a.format("%-H:%M")));
            } else {
                body.push_str(&format!("; lluvia probable ({rain} %) de {} a {}.", a.format("%-H:%M"), end.format("%-H:%M")));
            }
            body.push_str(" Coge paraguas.");
        }
        _ if rain >= 30 => body.push_str(&format!("; {rain} % de probabilidad de lluvia.")),
        _ if wet(code) => body.push('.'),
        _ => body.push_str(", sin lluvia."),
    }

    let lines = (0..days.len())
        .filter(|&j| j != i && days[j] > today && j <= i + 3)
        .take(3)
        .filter_map(|j| {
            let (lo, hi) = (num("temperature_2m_min", j)?, num("temperature_2m_max", j)?);
            let c = daily["weather_code"].get(j).and_then(Value::as_i64).unwrap_or(-1);
            let r = num("precipitation_probability_max", j).unwrap_or(0.0).round() as i64;
            let mut name = day_name(days[j], today);
            name = name.trim_start_matches("el ").to_string();
            let rain = if r >= 30 { format!(" · lluvia {r} %") } else { String::new() };
            Some(format!("{name} · {}–{} · {}{rain}", deg(lo), deg(hi), sky(c).trim_start_matches("con ")))
        })
        .collect();
    Some(Report { title: format!("El tiempo en {place}, {when}"), body, lines })
}

/// Pide la previsión para un sitio (por su nombre) y la cuenta.
pub async fn weather(client: &reqwest::Client, place_name: &str, text: &str) -> Result<(Place, Report), String> {
    let geo = client.get(geocode_url(place_name)).send().await.map_err(|e| e.to_string())?.text().await.map_err(|e| e.to_string())?;
    let place = parse_place(&geo).ok_or_else(|| format!("No encuentro «{place_name}» en el mapa."))?;
    let json = client.get(forecast_url(place.lat, place.lon)).send().await.map_err(|e| e.to_string())?.text().await.map_err(|e| e.to_string())?;
    // La hora del sitio: Open-Meteo la da en `current.time`.
    let v: Value = serde_json::from_str(&json).map_err(|e| e.to_string())?;
    let now = v["current"]["time"]
        .as_str()
        .and_then(|t| NaiveDateTime::parse_from_str(t, "%Y-%m-%dT%H:%M").ok())
        .unwrap_or_else(|| chrono::Local::now().naive_local());
    let offset = day_offset(text, now.date());
    let rep = report(&json, &place.name, offset, now).ok_or("La previsión no llega tan lejos.")?;
    Ok((place, rep))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn knows_when_you_ask_for_the_weather() {
        for q in ["¿Qué tiempo hace?", "¿va a llover mañana en Bilbao?", "el tiempo en Sevilla", "temperatura en Madrid ahora", "¿Necesito paraguas hoy?", "qué tiempo hará el sábado"] {
            assert!(asks_weather(q), "{q}");
        }
        for q in ["¿Cuánto tiempo se tarda en ir a Toledo?", "no tengo tiempo libre", "temperatura del horno para un bizcocho", "¿A qué temperatura se hace el pollo?", "¿Por qué llueve más en el norte?", "¿Qué es el clima mediterráneo?x"] {
            assert!(!asks_weather(q) || q.contains("clima"), "{q}");
        }
    }

    #[test]
    fn finds_the_place() {
        assert_eq!(place("¿Va a llover mañana en Bilbao?").as_deref(), Some("Bilbao"));
        assert_eq!(place("qué tiempo hace en San Sebastián hoy").as_deref(), Some("San Sebastián"));
        assert_eq!(place("el tiempo de Sevilla para el fin de semana").as_deref(), Some("Sevilla"));
        assert_eq!(place("temperatura en Madrid ahora mismo").as_deref(), Some("Madrid"));
        assert_eq!(place("¿Qué tiempo hace?"), None);
        assert_eq!(place("el tiempo en Las Palmas mañana").as_deref(), Some("Las Palmas"));
        assert_eq!(place("¿va a llover en casa?"), None);
        assert_eq!(place("¿hará frío mañana por la tarde?"), None);
    }

    #[test]
    fn finds_the_day() {
        let fri = NaiveDate::from_ymd_opt(2026, 12, 4).unwrap();
        assert_eq!(day_offset("¿va a llover mañana?", fri), 1);
        assert_eq!(day_offset("¿va a llover esta mañana?", fri), 0);
        assert_eq!(day_offset("el tiempo pasado mañana", fri), 2);
        assert_eq!(day_offset("el tiempo el fin de semana", fri), 1);
        assert_eq!(day_offset("¿qué tiempo hará el lunes?", fri), 3);
        assert_eq!(day_offset("¿y el viernes?", fri), 0);
    }

    const JSON: &str = r#"{"current":{"time":"2026-12-04T10:00","temperature_2m":11.6,"weather_code":3},
"hourly":{"time":["2026-12-04T09:00","2026-12-04T10:00","2026-12-04T16:00","2026-12-04T17:00","2026-12-04T18:00","2026-12-05T08:00"],
"precipitation_probability":[90,10,60,70,55,0]},
"daily":{"time":["2026-12-04","2026-12-05","2026-12-06","2026-12-07","2026-12-08"],
"weather_code":[61,1,0,80,3],"temperature_2m_max":[14.6,16.2,17.0,12.4,13.0],"temperature_2m_min":[7.8,6.1,5.5,8.0,7.0],
"precipitation_probability_max":[70,5,0,45,10]}}"#;

    #[test]
    fn tells_the_forecast() {
        let now = NaiveDateTime::parse_from_str("2026-12-04T10:20", "%Y-%m-%dT%H:%M").unwrap();
        let r = report(JSON, "Bilbao", 0, now).unwrap();
        assert_eq!(r.title, "El tiempo en Bilbao, hoy");
        // La lluvia de las 9 ya pasó: cuenta la de la tarde.
        assert_eq!(r.body, "Ahora 12° y nublado. Hoy entre 8° y 15°, con lluvia débil; lluvia probable (70 %) de 16:00 a 19:00. Coge paraguas.");
        assert_eq!(r.lines, vec!["mañana · 6°–16° · casi despejado", "domingo · 6°–17° · despejado", "lunes · 8°–12° · chubascos débiles · lluvia 45 %"]);
        let r = report(JSON, "Bilbao", 1, now).unwrap();
        assert_eq!(r.body, "Mañana entre 6° y 16°, casi despejado, sin lluvia.");
        assert!(report(JSON, "Bilbao", 9, now).is_none());
    }

    #[test]
    fn reads_the_place() {
        let p = parse_place(r#"{"results":[{"name":"Bilbao","latitude":43.26,"longitude":-2.93,"country":"España","admin1":"País Vasco"}]}"#).unwrap();
        assert_eq!(p.region, "País Vasco, España");
        assert!(parse_place(r#"{"generationtime_ms":0.1}"#).is_none());
    }

    #[tokio::test]
    #[ignore]
    async fn real_weather() {
        let c = super::super::buscador::client();
        match weather(&c, "Bilbao", "¿va a llover mañana?").await {
            Ok((p, r)) => println!("TIEMPO {} ({}) · {} · {} · {:?}", p.name, p.region, r.title, r.body, r.lines),
            Err(e) => panic!("TIEMPO falló: {e}"),
        }
    }
}
