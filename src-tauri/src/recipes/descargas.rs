//! «Coma ordena» tu carpeta de Descargas. Cada dos minutos mira qué hay
//! nuevo (leer una carpeta no cuesta nada) y prepara dos tarjetas:
//!
//! - Facturas listas para archivar: lee los PDF con el OCR del sistema, las
//!   reglas sacan fecha e importe y el modelo pequeño solo pone el emisor
//!   cuando no es una empresa conocida. Al pulsar, quedan en
//!   Documentos/Facturas/<año>/ con un nombre que se entiende, y se puede
//!   deshacer.
//! - Limpieza: instaladores de hace más de una semana y copias repetidas
//!   («foto (1).jpg» igual a «foto.jpg»), a la Papelera.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use chrono::{Datelike, NaiveDate, TimeZone};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use tauri::{AppHandle, Manager};

use super::{Outcome, Recipe};
use crate::brain::BoxFuture;
use crate::cards::{self, Action, Card};
use crate::coma::Coma;
use crate::facturas::{self, Fields};
use crate::{files, sensors, settings};

pub struct Descargas;

pub const ID: &str = "descargas";
const EVERY: Duration = Duration::from_secs(120);
/// PDFs leídos con OCR en cada vuelta, los más nuevos primero: así el
/// primer día no se pasa minutos leyendo Descargas entera.
const OCR_PER_SCAN: usize = 8;
const MAX_DOC_BYTES: u64 = 15 * 1024 * 1024;
const OLD_INSTALLER: i64 = 7 * 24 * 3600;
const INSTALLERS: &[&str] = &["exe", "msi", "msix", "msixbundle", "appx", "appxbundle", "dmg", "pkg", "deb", "rpm", "appimage"];
const PARTIAL: &[&str] = &["crdownload", "part", "partial", "download", "tmp", "opdownload"];
const IMAGES: &[&str] = &["png", "jpg", "jpeg"];

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
enum Kind {
    Invoice,
    Other,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct Seen {
    size: u64,
    mtime: i64,
    kind: Kind,
    #[serde(default)]
    fields: Option<Fields>,
    #[serde(default)]
    model: bool,
    /// Ya salió en una tarjeta: no se vuelve a ofrecer.
    #[serde(default)]
    offered: bool,
}

#[derive(Default, Serialize, Deserialize)]
struct Memo {
    files: HashMap<String, Seen>,
    /// Rutas ya ofrecidas para la Papelera.
    #[serde(default)]
    cleaned: HashSet<String>,
}

#[derive(Clone, Serialize, Deserialize)]
struct Archive {
    from: String,
    name: String,
    year: i32,
}

#[derive(Clone, Serialize, Deserialize)]
struct Moved {
    from: String,
    to: String,
}

#[derive(Clone, Serialize, Deserialize)]
struct Junk {
    path: String,
    size: u64,
    why: String,
}

impl Recipe for Descargas {
    fn id(&self) -> &'static str {
        ID
    }

    fn label(&self) -> Option<&'static str> {
        Some("Descargas y facturas")
    }

    fn hint(&self) -> &'static str {
        "Facturas archivadas con nombre claro; instaladores viejos y copias a la Papelera. Siempre te pregunto antes."
    }

    fn act<'a>(&'a self, app: &'a AppHandle, card: &'a Card, action: &'a str) -> BoxFuture<'a, Outcome> {
        Box::pin(async move {
            match action {
                "archive" => archive(app, &card.data),
                "trash" => trash(&card.data),
                "folder" => match folders(app).map(|f| f.invoices) {
                    Some(dir) => {
                        let _ = std::fs::create_dir_all(&dir);
                        match files::open(&dir.to_string_lossy()) {
                            Ok(()) => Outcome::Keep,
                            Err(e) => Outcome::Fail(e),
                        }
                    }
                    None => Outcome::Fail("No encuentro tu carpeta de Documentos.".into()),
                },
                _ => Outcome::Close,
            }
        })
    }

    fn undo(&self, _app: &AppHandle, data: &Value) -> Result<(), String> {
        let moved: Vec<Moved> = serde_json::from_value(data["moved"].clone()).map_err(|_| "No sé deshacer eso.")?;
        let mut failed = 0;
        for m in moved.iter().rev() {
            let (to, from) = (PathBuf::from(&m.to), PathBuf::from(&m.from));
            if !to.exists() {
                failed += 1;
                continue;
            }
            let back = if from.exists() {
                files::free_path(from.parent().unwrap_or(Path::new(".")), &from.file_name().unwrap_or_default().to_string_lossy())
            } else {
                from
            };
            if files::move_file(&to, &back).is_err() {
                failed += 1;
            }
        }
        if failed > 0 {
            return Err(format!("{failed} ya no estaban donde las dejé."));
        }
        Ok(())
    }
}

struct Folders {
    downloads: PathBuf,
    invoices: PathBuf,
}

fn folders(app: &AppHandle) -> Option<Folders> {
    let p = app.path();
    Some(Folders { downloads: p.download_dir().ok()?, invoices: p.document_dir().ok()?.join("Facturas") })
}

fn archive(app: &AppHandle, data: &Value) -> Outcome {
    let Ok(items) = serde_json::from_value::<Vec<Archive>>(data["items"].clone()) else {
        return Outcome::Close;
    };
    let Some(f) = folders(app) else {
        return Outcome::Fail("No encuentro tu carpeta de Documentos.".into());
    };
    let mut moved = Vec::new();
    let mut errors = Vec::new();
    for it in &items {
        let from = PathBuf::from(&it.from);
        if !from.exists() {
            continue;
        }
        match files::move_to(&from, &f.invoices.join(it.year.to_string()), &it.name) {
            Ok(to) => moved.push(Moved { from: it.from.clone(), to: to.to_string_lossy().into_owned() }),
            Err(e) => errors.push(e),
        }
    }
    if moved.is_empty() {
        return match errors.first() {
            Some(e) => Outcome::Fail(format!("No he podido moverlas: {e}")),
            None => Outcome::Close,
        };
    }
    let n = moved.len();
    let note = if n == 1 {
        let name = Path::new(&moved[0].to).file_name().unwrap_or_default().to_string_lossy().into_owned();
        format!("Archivé «{name}» en Documentos › Facturas.")
    } else {
        format!("Archivé {n} facturas en Documentos › Facturas, con nombres que se entienden.")
    };
    Outcome::undoable(note, json!({ "moved": moved }))
}

fn trash(data: &Value) -> Outcome {
    let Ok(items) = serde_json::from_value::<Vec<Junk>>(data["items"].clone()) else {
        return Outcome::Close;
    };
    let paths: Vec<PathBuf> = items.iter().map(|j| PathBuf::from(&j.path)).filter(|p| p.exists()).collect();
    if paths.is_empty() {
        return Outcome::Close;
    }
    let size: u64 = items.iter().filter(|j| Path::new(&j.path).exists()).map(|j| j.size).sum();
    match files::trash(&paths) {
        Ok(()) => Outcome::done(format!(
            "Mandé {} a la Papelera ({}). Si echas algo de menos, está allí.",
            plural(paths.len(), "archivo", "archivos"),
            files::human_size(size)
        )),
        Err(e) => Outcome::Fail(format!("No he podido: {e}.")),
    }
}

fn plural(n: usize, one: &str, many: &str) -> String {
    if n == 1 { format!("1 {one}") } else { format!("{n} {many}") }
}

static RUNNING: AtomicBool = AtomicBool::new(false);

/// Empieza a mirar Descargas (una sola vez).
pub fn start(app: &AppHandle) {
    if RUNNING.swap(true, Ordering::SeqCst) {
        return;
    }
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        // Deja que la app arranque tranquila.
        tokio::time::sleep(Duration::from_secs(15)).await;
        loop {
            let coma = app.state::<Coma>();
            if settings::load(&app).organize && !coma.paused.load(Ordering::Relaxed) {
                scan(&app).await;
            }
            tokio::time::sleep(EVERY).await;
        }
    });
}

fn ext_of(p: &Path) -> String {
    p.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default()
}

/// Lo que hay en Descargas (solo archivos, sin subcarpetas).
fn list(dir: &Path) -> Vec<(PathBuf, u64, i64)> {
    let Ok(rd) = std::fs::read_dir(dir) else { return Vec::new() };
    rd.flatten()
        .filter_map(|e| {
            let meta = e.metadata().ok()?;
            meta.is_file().then(|| (e.path(), meta.len(), files::mtime(&meta)))
        })
        .filter(|(p, _, _)| {
            let name = p.file_name().unwrap_or_default().to_string_lossy();
            !name.starts_with('.') && !name.starts_with('~') && !PARTIAL.contains(&ext_of(p).as_str()) && !name.eq_ignore_ascii_case("desktop.ini")
        })
        .collect()
}

async fn scan(app: &AppHandle) {
    let Some(f) = folders(app) else { return };
    let path = files::data_file(app, "descargas.json");
    let mut memo: Memo = files::load_json(path.as_deref());
    let now = cards::now();
    let listing = list(&f.downloads);
    let present: HashSet<String> = listing.iter().map(|(p, _, _)| p.to_string_lossy().into_owned()).collect();
    memo.files.retain(|k, _| present.contains(k));
    memo.cleaned.retain(|k| present.contains(k));

    // 1. Facturas: leer lo nuevo, de lo más reciente a lo más viejo.
    let reader = sensors::doc_reader().map(std::sync::Arc::<dyn sensors::DocReader>::from);
    let mut fresh: Vec<&(PathBuf, u64, i64)> = listing
        .iter()
        .filter(|(p, size, mtime)| {
            let ext = ext_of(p);
            let name = p.file_name().unwrap_or_default().to_string_lossy();
            let doc = ext == "pdf" || (IMAGES.contains(&ext.as_str()) && facturas::looks_like_invoice(&name, ""));
            let settled = now - mtime > 20;
            let recent = now - mtime < 365 * 24 * 3600;
            let known = memo.files.get(&*p.to_string_lossy()).is_some_and(|s| s.size == *size && s.mtime == *mtime);
            doc && settled && recent && *size <= MAX_DOC_BYTES && !known
        })
        .collect();
    fresh.sort_by_key(|(_, _, m)| -m);
    let filler = app.state::<Coma>().brains.filler().cloned();
    for (p, size, mtime) in fresh.into_iter().take(OCR_PER_SCAN) {
        let name = p.file_name().unwrap_or_default().to_string_lossy().into_owned();
        let text = match &reader {
            Some(r) => {
                let (r, p2) = (r.clone(), p.clone());
                tauri::async_runtime::spawn_blocking(move || r.read_file(&p2)).await.ok().and_then(Result::ok).unwrap_or_default()
            }
            None => String::new(),
        };
        let invoice = facturas::looks_like_invoice(&name, &text);
        let (fields, model) = if invoice {
            let llm = filler.as_deref().filter(|_| !text.is_empty());
            facturas::extract(llm, &text).await
        } else {
            (Fields::default(), false)
        };
        memo.files.insert(
            p.to_string_lossy().into_owned(),
            Seen { size: *size, mtime: *mtime, kind: if invoice { Kind::Invoice } else { Kind::Other }, fields: invoice.then_some(fields), model, offered: false },
        );
    }

    // Ofrecer las facturas que aún no salieron en ninguna tarjeta.
    let mut items = Vec::new();
    let mut lines = Vec::new();
    let mut used_model = false;
    for (k, s) in memo.files.iter_mut().filter(|(_, s)| s.kind == Kind::Invoice && !s.offered) {
        let p = Path::new(k);
        let stem = p.file_stem().unwrap_or_default().to_string_lossy().into_owned();
        let fields = s.fields.clone().unwrap_or_default();
        let fallback = chrono::Local.timestamp_opt(s.mtime, 0).single().map(|d| d.date_naive()).unwrap_or_else(|| NaiveDate::from_ymd_opt(2026, 1, 1).unwrap());
        let name = facturas::file_name(&fields, fallback, &stem, &ext_of(p));
        let year = fields.fecha.unwrap_or(fallback).year();
        lines.push(format!("{} → {}/{}", p.file_name().unwrap_or_default().to_string_lossy(), year, name));
        items.push(Archive { from: k.clone(), name, year });
        used_model |= s.model;
        s.offered = true;
    }
    if !items.is_empty() {
        offer_invoices(app, items, lines, used_model);
    }

    // 2. Limpieza: instaladores viejos y copias repetidas.
    let mut junk = Vec::new();
    let by_name: HashMap<String, (u64, PathBuf)> = listing
        .iter()
        .map(|(p, s, _)| (p.file_name().unwrap_or_default().to_string_lossy().to_lowercase(), (*s, p.clone())))
        .collect();
    for (p, size, mtime) in &listing {
        let key = p.to_string_lossy().into_owned();
        if memo.cleaned.contains(&key) {
            continue;
        }
        let ext = ext_of(p);
        let name = p.file_name().unwrap_or_default().to_string_lossy().into_owned();
        if INSTALLERS.contains(&ext.as_str()) && now - mtime > OLD_INSTALLER {
            let days = (now - mtime) / 86_400;
            junk.push(Junk { path: key, size: *size, why: format!("instalador de hace {}", ago(days)) });
            continue;
        }
        if let Some(original) = copy_of(&name) {
            if let Some((osize, opath)) = by_name.get(&original.to_lowercase()) {
                if osize == size && same_content(p, opath) {
                    junk.push(Junk { path: key, size: *size, why: format!("copia de «{original}»") });
                }
            }
        }
    }
    if !junk.is_empty() {
        for j in &junk {
            memo.cleaned.insert(j.path.clone());
        }
        offer_cleanup(app, junk);
    }

    files::save_json(path.as_deref(), &memo);
}

fn ago(days: i64) -> String {
    match days {
        d if d >= 60 => format!("{} meses", d / 30),
        d if d >= 14 => format!("{} semanas", d / 7),
        d => format!("{d} días"),
    }
}

/// Si el nombre es el de una copia del navegador («foto (1).jpg»,
/// «foto(2).jpg», «foto - copia.jpg»), el nombre del original.
pub fn copy_of(name: &str) -> Option<String> {
    let (stem, ext) = match name.rfind('.') {
        Some(i) if i > 0 => (&name[..i], &name[i..]),
        _ => (name, ""),
    };
    let stem_t = stem.trim_end();
    let base = if let Some(open) = stem_t.strip_suffix(')').and_then(|s| s.rfind('(').map(|i| (s, i))) {
        let (s, i) = open;
        let n = &s[i + 1..];
        (!n.is_empty() && n.len() <= 3 && n.chars().all(|c| c.is_ascii_digit())).then(|| s[..i].trim_end())?
    } else if let Some(s) = stem_t.strip_suffix(" - copia").or_else(|| stem_t.strip_suffix(" - Copy")) {
        s
    } else {
        return None;
    };
    (!base.is_empty()).then(|| format!("{base}{ext}"))
}

/// Mismo contenido, byte a byte (los dos tienen ya el mismo tamaño).
fn same_content(a: &Path, b: &Path) -> bool {
    use std::io::Read;
    let (Ok(mut fa), Ok(mut fb)) = (std::fs::File::open(a), std::fs::File::open(b)) else { return false };
    let (mut ba, mut bb) = (vec![0u8; 64 * 1024], vec![0u8; 64 * 1024]);
    loop {
        let (Ok(na), Ok(nb)) = (fa.read(&mut ba), fb.read(&mut bb)) else { return false };
        if na != nb || ba[..na] != bb[..nb] {
            return false;
        }
        if na == 0 {
            return true;
        }
    }
}

/// Una tarjeta con todas las facturas pendientes: si ya hay una sin tocar,
/// se le añaden.
fn offer_invoices(app: &AppHandle, mut items: Vec<Archive>, mut lines: Vec<String>, model: bool) {
    let existing = cards::snapshot(app).cards.into_iter().find(|c| c.recipe == ID && c.data["kind"] == "facturas" && !c.busy);
    if let Some(card) = existing {
        let mut old: Vec<Archive> = serde_json::from_value(card.data["items"].clone()).unwrap_or_default();
        old.append(&mut items);
        let mut all_lines = card.lines.clone();
        all_lines.append(&mut lines);
        let n = old.len();
        cards::update_saved(app, card.id, |c| {
            c.title = invoices_title(n);
            c.lines = all_lines;
            c.data = json!({ "kind": "facturas", "items": old });
            if model {
                c.brain = brain_label(app);
            }
        });
        return;
    }
    let n = items.len();
    cards::push(
        app,
        Card {
            recipe: ID.into(),
            source: "Descargas".into(),
            brain: if model { brain_label(app) } else { "reglas".into() },
            title: invoices_title(n),
            body: "Con fecha, empresa e importe en el nombre, en Documentos › Facturas.".into(),
            lines,
            actions: vec![Action::main("archive", if n == 1 { "Archivarla" } else { "Archivarlas" }), Action::not_now()],
            data: json!({ "kind": "facturas", "items": items }),
            ..Default::default()
        },
    );
}

fn brain_label(app: &AppHandle) -> String {
    app.state::<Coma>().brains.filler().map(|l| l.label.to_string()).unwrap_or_else(|| "reglas".into())
}

fn invoices_title(n: usize) -> String {
    if n == 1 { "Una factura lista para archivar".into() } else { format!("{n} facturas listas para archivar") }
}

fn offer_cleanup(app: &AppHandle, junk: Vec<Junk>) {
    let size: u64 = junk.iter().map(|j| j.size).sum();
    let lines = junk
        .iter()
        .map(|j| format!("{} · {} · {}", Path::new(&j.path).file_name().unwrap_or_default().to_string_lossy(), files::human_size(j.size), j.why))
        .collect();
    let title = if junk.len() == 1 {
        format!("Un archivo sobra en Descargas ({})", files::human_size(size))
    } else {
        format!("{} archivos sobran en Descargas ({})", junk.len(), files::human_size(size))
    };
    cards::push(
        app,
        Card {
            recipe: ID.into(),
            source: "Descargas".into(),
            brain: "reglas".into(),
            title,
            body: "Instaladores que ya usaste y copias repetidas. Van a la Papelera, de donde se pueden recuperar.".into(),
            lines,
            actions: vec![Action::main("trash", "A la Papelera"), Action::not_now()],
            data: json!({ "kind": "limpieza", "items": junk }),
            quiet: true,
            ..Default::default()
        },
    );
}

#[cfg(test)]
pub mod tests {
    use super::*;

    #[test]
    fn recognizes_browser_copies() {
        assert_eq!(copy_of("foto (1).jpg").as_deref(), Some("foto.jpg"));
        assert_eq!(copy_of("foto(2).jpg").as_deref(), Some("foto.jpg"));
        assert_eq!(copy_of("informe - copia.pdf").as_deref(), Some("informe.pdf"));
        assert_eq!(copy_of("Factura (2026).pdf"), None);
        assert_eq!(copy_of("foto.jpg"), None);
        assert_eq!(copy_of("(1).jpg"), None);
    }

    #[test]
    fn compares_contents() {
        let dir = std::env::temp_dir().join(format!("coma-desc-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (a, b, c) = (dir.join("a.txt"), dir.join("a (1).txt"), dir.join("c.txt"));
        std::fs::write(&a, "hola").unwrap();
        std::fs::write(&b, "hola").unwrap();
        std::fs::write(&c, "hole").unwrap();
        assert!(same_content(&a, &b));
        assert!(!same_content(&a, &c));
        let names: Vec<String> = list(&dir).into_iter().map(|(p, _, _)| p.file_name().unwrap().to_string_lossy().into_owned()).collect();
        assert_eq!(names.len(), 3);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// Un PDF mínimo, escrito a mano, con el texto de una factura en letra
    /// grande (para la prueba del OCR de Windows).
    pub fn sample_pdf() -> Vec<u8> {
        let content = "BT /F1 40 Tf 60 700 Td (FACTURA) Tj 0 -60 Td /F1 28 Tf (Iberdrola Clientes) Tj 0 -50 Td (Fecha 03/11/2026) Tj 0 -50 Td (TOTAL FACTURA 54,20 EUR) Tj ET";
        let objects = [
            "<< /Type /Catalog /Pages 2 0 R >>".to_string(),
            "<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_string(),
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Contents 4 0 R /Resources << /Font << /F1 5 0 R >> >> >>".to_string(),
            format!("<< /Length {} >>\nstream\n{content}\nendstream", content.len()),
            "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>".to_string(),
        ];
        let mut out = b"%PDF-1.4\n".to_vec();
        let mut offsets = Vec::new();
        for (i, o) in objects.iter().enumerate() {
            offsets.push(out.len());
            out.extend(format!("{} 0 obj\n{o}\nendobj\n", i + 1).bytes());
        }
        let xref = out.len();
        out.extend(format!("xref\n0 {}\n0000000000 65535 f \n", objects.len() + 1).bytes());
        for off in offsets {
            out.extend(format!("{off:010} 00000 n \n").bytes());
        }
        out.extend(format!("trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n", objects.len() + 1).bytes());
        out
    }

    #[test]
    fn the_sample_pdf_is_well_formed() {
        let pdf = String::from_utf8(sample_pdf()).unwrap();
        let xref: usize = pdf.rsplit("startxref\n").next().unwrap().lines().next().unwrap().parse().unwrap();
        assert!(pdf[xref..].starts_with("xref"));
        assert!(pdf.contains("(FACTURA)"));
    }
}
