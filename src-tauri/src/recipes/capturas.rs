//! Capturas de pantalla: cuando haces una (Impr Pant, Recortes, Win+Shift+S
//! con guardado), Coma la lee con el OCR del sistema y te deja el texto
//! listo para copiar y un nombre que dice de qué es. El título lo pone el
//! modelo pequeño; si aún no está, la primera línea con sentido.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use serde_json::{json, Value};
use tauri::{AppHandle, Manager};

use super::{Outcome, Recipe};
use crate::brain::{BoxFuture, Turn};
use crate::cards::{self, Action, Card};
use crate::coma::Coma;
use crate::text::clip;
use crate::{files, sensors, settings};

pub struct Capturas;

pub const ID: &str = "capturas";
const EVERY: Duration = Duration::from_secs(10);
/// Menos texto que esto: una foto, no algo que leer.
const MIN_CHARS: usize = 25;

impl Recipe for Capturas {
    fn id(&self) -> &'static str {
        ID
    }

    fn label(&self) -> Option<&'static str> {
        Some("Capturas de pantalla")
    }

    fn hint(&self) -> &'static str {
        "El texto de cada captura, listo para copiar, y un nombre que dice de qué es."
    }

    fn act<'a>(&'a self, _app: &'a AppHandle, card: &'a Card, action: &'a str) -> BoxFuture<'a, Outcome> {
        Box::pin(async move {
            let path = PathBuf::from(card.data["path"].as_str().unwrap_or_default());
            match action {
                "copy" => match super::portapapeles::copy(card.data["text"].as_str().unwrap_or_default()) {
                    Ok(()) => Outcome::done(format!("Copié el texto de la captura «{}».", card.data["title"].as_str().unwrap_or_default())),
                    Err(e) => Outcome::Fail(e),
                },
                "rename" => {
                    if !path.exists() {
                        return Outcome::Fail("La captura ya no está donde estaba.".into());
                    }
                    let name = card.data["name"].as_str().unwrap_or_default();
                    let dir = path.parent().unwrap_or(Path::new("."));
                    let to = files::free_path(dir, name);
                    match files::move_file(&path, &to) {
                        Ok(()) => Outcome::undoable(
                            format!("Renombré una captura: «{}».", to.file_name().unwrap_or_default().to_string_lossy()),
                            json!({ "from": path, "to": to }),
                        ),
                        Err(e) => Outcome::Fail(e),
                    }
                }
                "open" => match files::open(&path.to_string_lossy()) {
                    Ok(()) => Outcome::Keep,
                    Err(e) => Outcome::Fail(e),
                },
                _ => Outcome::Close,
            }
        })
    }

    fn undo(&self, _app: &AppHandle, data: &Value) -> Result<(), String> {
        let (from, to) = (PathBuf::from(data["from"].as_str().unwrap_or_default()), PathBuf::from(data["to"].as_str().unwrap_or_default()));
        if !to.exists() || from.exists() {
            return Err("La captura ya no está como la dejé.".into());
        }
        files::move_file(&to, &from)
    }
}

static RUNNING: AtomicBool = AtomicBool::new(false);

/// Carpetas donde Windows (y Recortes) guarda las capturas.
fn dirs(app: &AppHandle) -> Vec<PathBuf> {
    let p = app.path();
    let mut out = Vec::new();
    if let Ok(pics) = p.picture_dir() {
        out.push(pics.join("Screenshots"));
        out.push(pics.join("Capturas de pantalla"));
    }
    if let Ok(desk) = p.desktop_dir() {
        // macOS y algunas herramientas las dejan en el Escritorio.
        out.push(desk);
    }
    out.retain(|d| d.is_dir());
    out
}

fn is_capture(dir_is_screens: bool, name: &str) -> bool {
    let n = crate::text::fold(name);
    let image = n.ends_with(".png") || n.ends_with(".jpg") || n.ends_with(".jpeg");
    image && (dir_is_screens || n.starts_with("captura") || n.starts_with("screenshot") || n.starts_with("screen shot"))
}

pub fn start(app: &AppHandle) {
    if RUNNING.swap(true, Ordering::SeqCst) || sensors::doc_reader().is_none() {
        return;
    }
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        // Solo las capturas que se hagan a partir de ahora.
        let mut since = cards::now();
        loop {
            tokio::time::sleep(EVERY).await;
            let coma = app.state::<Coma>();
            if !settings::load(&app).organize || coma.paused.load(Ordering::Relaxed) {
                since = cards::now();
                continue;
            }
            let mut newest = since;
            for dir in dirs(&app) {
                let screens = !dir.ends_with("Desktop") && !dir.ends_with("Escritorio");
                let Ok(rd) = std::fs::read_dir(&dir) else { continue };
                for e in rd.flatten() {
                    let Ok(meta) = e.metadata() else { continue };
                    let m = files::mtime(&meta);
                    let name = e.file_name().to_string_lossy().into_owned();
                    // Espera un par de segundos a que termine de escribirse.
                    if m > since && m <= cards::now() - 2 && meta.is_file() && is_capture(screens, &name) {
                        newest = newest.max(m);
                        read_capture(&app, e.path()).await;
                    }
                }
            }
            since = newest;
        }
    });
}

async fn read_capture(app: &AppHandle, path: PathBuf) {
    let key = format!("captura:{}", path.display());
    if cards::seen(app, &key) {
        return;
    }
    let Some(reader) = sensors::doc_reader() else { return };
    let p = path.clone();
    let text = tauri::async_runtime::spawn_blocking(move || reader.read_file(&p)).await.ok().and_then(Result::ok).unwrap_or_default();
    let Some(text) = crate::context::tidy(&text) else { return };
    if text.chars().filter(|c| c.is_alphanumeric()).count() < MIN_CHARS {
        return;
    }
    let (title, brain) = title_for(app, &text).await;
    let ext = path.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_else(|| "png".into());
    let date = chrono::Local::now().format("%Y-%m-%d");
    let name = format!("{}.{ext}", files::safe_name(&format!("{date} {title}")));
    let lines = text.lines().filter(|l| l.trim().chars().count() > 2).take(4).map(|l| clip(l, 70)).collect();
    cards::push(
        app,
        Card {
            recipe: ID.into(),
            source: "Capturas".into(),
            brain,
            title: format!("Captura: {title}"),
            body: format!("He leído su texto ({} palabras). Te lo dejo para pegar donde quieras.", text.split_whitespace().count()),
            lines,
            actions: vec![Action::main("copy", "Copiar el texto"), Action::other("rename", "Ponerle este nombre"), Action::other("open", "Verla")],
            key,
            data: json!({ "path": path, "text": text, "title": title, "name": name }),
            expires: Some(cards::now() + 4 * 3600),
            ..Default::default()
        },
    );
}

/// Un título de 2 a 6 palabras: modelo pequeño con esquema; si no, reglas.
async fn title_for(app: &AppHandle, text: &str) -> (String, String) {
    let filler = app.state::<Coma>().brains.filler().cloned();
    if let Some(llm) = filler {
        let turns = [
            Turn::system("Pones títulos cortos a capturas de pantalla. Respondes solo con el JSON pedido."),
            Turn::user(format!(
                "Texto leído de una captura de pantalla (OCR, puede tener errores). Dame un título de 2 a 6 palabras en español que diga de qué es, como «Error de compilación en Rust» o «Horario del tren a Valencia». Sin comillas ni punto final.\n\n<<<\n{}\n>>>",
                text.chars().take(1500).collect::<String>()
            )),
        ];
        let schema = json!({ "type": "object", "properties": { "titulo": { "type": "string", "minLength": 3, "maxLength": 50 } }, "required": ["titulo"] });
        if let Ok(v) = llm.json(&turns, &schema).await {
            let t = v["titulo"].as_str().unwrap_or_default().trim().trim_matches(['«', '»', '"', '.']).trim().to_string();
            if t.chars().filter(|c| c.is_alphabetic()).count() >= 3 {
                return (t, llm.label.to_string());
            }
        }
    }
    (rule_title(text), "reglas".into())
}

/// La primera línea que parece un título: con letras, ni muy corta ni larga.
pub fn rule_title(text: &str) -> String {
    text.lines()
        .map(str::trim)
        .find(|l| {
            let letters = l.chars().filter(|c| c.is_alphabetic()).count();
            letters >= 6 && l.split_whitespace().count() >= 2
        })
        .map(|l| clip(l, 40).trim_end_matches('…').trim().to_string())
        .unwrap_or_else(|| "sin título".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn titles_by_rules() {
        assert_eq!(rule_title("12:04\n4G\nTu pedido está en camino\nLlega el jueves"), "Tu pedido está en camino");
        assert_eq!(rule_title("..\n#"), "sin título");
    }

    #[test]
    fn knows_what_a_capture_is() {
        assert!(is_capture(true, "Captura de pantalla 2026-12-05 101010.png"));
        assert!(is_capture(false, "Screenshot 2026-12-05 at 10.10.10.png"));
        assert!(!is_capture(false, "vacaciones.jpg"));
        assert!(is_capture(true, "vacaciones.jpg"));
        assert!(!is_capture(true, "notas.txt"));
    }
}
