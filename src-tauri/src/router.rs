//! Enrutador de lo que escribes en el Hilo. Reglas, no modelo: «acuérdate
//! de que…» va a la memoria; lo demás, de momento, es una pregunta.

use tauri::AppHandle;

use crate::text::fold;

/// Si `text` empieza por alguna de las frases (sin mirar mayúsculas ni
/// tildes), devuelve el resto.
pub fn after<'a>(text: &'a str, prefixes: &[&str]) -> Option<&'a str> {
    let t = text.trim_start();
    for p in prefixes {
        let n = p.chars().count();
        let head: String = t.chars().take(n).collect();
        if head.chars().count() == n && fold(&head) == fold(p) {
            let rest: String = t.chars().skip(n).collect();
            let start = t.len() - rest.len();
            return Some(t[start..].trim_start_matches([' ', ',', ':']).trim());
        }
    }
    None
}

const REMEMBER: &[&str] = &["acuérdate de que", "acuerdate de que", "recuerda que", "apunta que", "ten en cuenta que", "que sepas que"];
const FORGET: &[&str] = &["olvida que", "olvídate de que", "olvidate de que", "olvida lo de", "olvídate de", "olvida"];

const REMIND: &[&str] = &[
    "recuérdame",
    "recuerdame",
    "avísame",
    "avisame",
    "ponme un recordatorio para",
    "ponme un recordatorio",
    "pon un recordatorio para",
    "pon un recordatorio",
    "recordatorio:",
    "recordatorio",
];
const FIND: &[&str] = &[
    "dónde está",
    "donde esta",
    "dónde están",
    "donde estan",
    "dónde estaba",
    "donde estaba",
    "dónde guardé",
    "donde guarde",
    "dónde tengo",
    "donde tengo",
    "dónde dejé",
    "donde deje",
    "búscame",
    "buscame",
    "busca",
    "encuéntrame",
    "encuentrame",
    "encuentra",
    "abre",
];
/// «Busca en internet…»: va antes que «busca…» (que mira tus archivos).
const WEB: &[&str] = &[
    "busca en internet",
    "búscame en internet",
    "buscame en internet",
    "búscalo en internet",
    "buscalo en internet",
    "busca en google",
    "busca en la web",
    "mira en internet",
    "googlea",
    "investiga",
];
const CALENDAR: &[&str] = &["conecta mi calendario", "conecta el calendario", "añade mi calendario", "mi calendario es", "calendario:"];

/// `true` si alguna receta se ha hecho cargo.
pub async fn route(app: &AppHandle, text: &str) -> bool {
    let f = fold(text);
    let f = f.trim().trim_start_matches('¿').trim_end_matches(['?', '.', '!']).trim().to_string();
    // Una dirección de calendario pegada tal cual, o «conecta mi calendario …».
    let pasted = text.trim().starts_with("webcal://") || (text.trim().starts_with("https://") && f.contains(".ics"));
    if let Some(url) = after(text, CALENDAR).filter(|u| u.contains("://")).or(pasted.then_some(text.trim())) {
        let (app, url) = (app.clone(), url.to_string());
        tauri::async_runtime::spawn(crate::recipes::calendario::connect_from_hilo(app, url));
        return true;
    }
    if f.contains("desconecta") && f.contains("calendario") {
        let mut s = crate::settings::load(app);
        s.calendars.clear();
        crate::settings::save(app, &s);
        crate::cards::note(app, "calendario", "Desconecté tu calendario.".into(), None);
        return true;
    }
    if f.contains("recordatorios") && (f.contains("que") || f.contains("mis") || f.contains("tengo")) {
        crate::recipes::recordatorios::list(app);
        return true;
    }
    if let Some(what) = after(text, REMIND).filter(|w| w.chars().count() > 2) {
        crate::recipes::recordatorios::from_text(app, what);
        return true;
    }
    let q = text.trim().trim_start_matches('¿');
    let web = crate::settings::load(app).web;
    if let Some(what) = after(q, WEB).map(|w| w.trim_end_matches(['?', '.', '!']).trim()).filter(|w| w.chars().count() > 2) {
        if web {
            let target = crate::recipes::internet::Target::Search(what.to_string());
            tauri::async_runtime::spawn(crate::recipes::internet::ask(app.clone(), text.trim().to_string(), target));
        } else {
            crate::cards::note(app, "internet", "No busco en internet: lo tienes desactivado en Ajustes.".into(), None);
        }
        return true;
    }
    if let Some(what) = after(q, FIND).map(|w| w.trim_end_matches(['?', '.', '!']).trim()).filter(|w| w.chars().count() > 2) {
        tauri::async_runtime::spawn(crate::recipes::buscar::find(app.clone(), what.to_string()));
        return true;
    }
    if ["que tengo hoy", "mi dia", "agenda de hoy", "mi agenda", "buenos dias", "que hay hoy"].iter().any(|k| f == *k || f.starts_with(&format!("{k} "))) {
        crate::recipes::dia::morning(app, true);
        return true;
    }
    if ["resumen del dia", "cierre del dia", "como ha ido el dia", "que he hecho hoy"].iter().any(|k| f.contains(k)) {
        crate::recipes::dia::evening_now(app);
        return true;
    }
    if f.contains("que sabes de mi") || f.contains("que recuerdas de mi") || f.contains("que tienes apuntado") {
        crate::recipes::memoria::list(app);
        return true;
    }
    if let Some(fact) = after(text, REMEMBER).filter(|f| f.chars().count() > 2) {
        crate::recipes::memoria::remembered(app, fact);
        return true;
    }
    if let Some(what) = after(text, FORGET).filter(|f| f.chars().count() > 2) {
        crate::recipes::memoria::forgot(app, what);
        return true;
    }
    // El tiempo: con números de Open-Meteo y reglas, sin modelo.
    if web && crate::web::tiempo::asks_weather(text) {
        tauri::async_runtime::spawn(crate::recipes::internet::weather(app.clone(), text.to_string()));
        return true;
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strips_prefixes_ignoring_case_and_accents() {
        assert_eq!(after("Acuérdate de que mi gestor es Luis", REMEMBER), Some("mi gestor es Luis"));
        assert_eq!(after("acuerdate de que   Ana come sin gluten", REMEMBER), Some("Ana come sin gluten"));
        assert_eq!(after("¿Qué hora es?", REMEMBER), None);
        assert_eq!(after("Olvida lo de Luis", FORGET), Some("Luis"));
        assert_eq!(after("Recuérdame llamar al taller el martes", REMIND), Some("llamar al taller el martes"));
        assert_eq!(after("ponme un recordatorio para mañana a las 9: pagar", REMIND), Some("mañana a las 9: pagar"));
        assert_eq!(after("dónde está el contrato del piso", FIND), Some("el contrato del piso"));
        assert_eq!(after("busca aquella web de hipotecas", FIND), Some("aquella web de hipotecas"));
        assert_eq!(after("Búscame en internet el horario del Prado", WEB), Some("el horario del Prado"));
        assert_eq!(after("conecta mi calendario webcal://x.com/a.ics", CALENDAR), Some("webcal://x.com/a.ics"));
    }
}
