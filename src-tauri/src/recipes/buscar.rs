//! «Coma encuentra»: «¿dónde está el contrato del piso?», «busca aquella
//! web de hipotecas». Un índice local de los nombres de tus archivos
//! (Documentos, Descargas, Escritorio) y de tu historial de navegación, que
//! se rehace cada media hora sin abrir el contenido de nada.
//!
//! Se busca de dos formas a la vez: por palabras (con y sin tildes, plural
//! o singular, el principio de la palabra) y, en cuanto está descargado el
//! buscador (Granite 97M), por significado. Sin buscador, ya funciona.

use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, RwLock};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::json;
use tauri::{AppHandle, Manager};

use super::{Outcome, Recipe};
use crate::brain::embed::cosine;
use crate::brain::BoxFuture;
use crate::cards::{self, Action, Card};
use crate::coma::Coma;
use crate::text::{fold, words};
use crate::{files, historial, settings};

pub struct Buscar;

pub const ID: &str = "buscar";
const REBUILD: Duration = Duration::from_secs(30 * 60);
const MAX_FILES: usize = 20_000;
const MAX_DEPTH: usize = 5;
/// Cuántos documentos (los más recientes) se pasan por el buscador.
const MAX_VECTORS: usize = 4_000;
const SHOW: usize = 5;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Kind {
    File,
    Web,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Doc {
    pub kind: Kind,
    /// Nombre legible: «Contrato alquiler 2025.pdf», el título de la web.
    pub title: String,
    /// Ruta o dirección.
    pub target: String,
    /// «Documentos › Casa», «idealista.com».
    pub place: String,
    pub time: i64,
}

impl Doc {
    fn text(&self) -> String {
        format!("{} · {}", self.title, self.place)
    }
    fn key(&self) -> u64 {
        let mut h = std::collections::hash_map::DefaultHasher::new();
        self.text().hash(&mut h);
        h.finish()
    }
}

/// Índice en memoria: documentos y sus palabras ya preparadas.
#[derive(Default)]
pub struct Index {
    docs: Vec<Doc>,
    stems: Vec<Vec<String>>,
    /// Cuántos documentos tienen cada raíz (para pesar las palabras raras).
    df: HashMap<String, usize>,
    vectors: HashMap<u64, Vec<f32>>,
}

static INDEX: RwLock<Option<Arc<Index>>> = RwLock::new(None);

const STOP: &[&str] = &[
    "de", "del", "la", "el", "los", "las", "un", "una", "unos", "unas", "y", "o", "a", "en", "con", "por", "para", "que", "mi", "mis", "me", "lo", "le", "se", "su",
    "sus", "al", "es", "donde", "esta", "estaba", "estan", "tengo", "tenia", "guarde", "busca", "buscame", "encuentra", "encuentrame", "archivo", "archivos", "fichero",
    "documento", "web", "pagina", "aquella", "aquel", "ese", "esa", "eso", "este", "the", "of", "and", "pdf", "vi", "mire", "sobre", "cosa", "algo",
];

/// Raíz sencilla en español: sin tildes, sin plural, hasta 6 letras.
pub fn stem(w: &str) -> String {
    let w = fold(w);
    let w = if w.len() > 4 && w.ends_with("es") {
        &w[..w.len() - 2]
    } else if w.len() > 3 && w.ends_with('s') {
        &w[..w.len() - 1]
    } else {
        &w[..]
    };
    w.chars().take(6).collect()
}

fn terms(s: &str) -> Vec<String> {
    words(s).into_iter().filter(|w| !STOP.contains(&w.as_str()) && w.chars().count() >= 2).map(|w| stem(&w)).collect()
}

impl Index {
    pub fn new(docs: Vec<Doc>, vectors: HashMap<u64, Vec<f32>>) -> Self {
        let stems: Vec<Vec<String>> = docs.iter().map(|d| terms(&d.text())).collect();
        let mut df: HashMap<String, usize> = HashMap::new();
        for s in &stems {
            let mut u = s.clone();
            u.sort();
            u.dedup();
            for t in u {
                *df.entry(t).or_default() += 1;
            }
        }
        Self { docs, stems, df, vectors }
    }

    /// Puntuación por palabras: cada palabra de la búsqueda que aparece
    /// (o empieza igual) suma más cuanto más rara es.
    fn by_words(&self, q: &[String]) -> Vec<f32> {
        let n = self.docs.len().max(1) as f32;
        self.stems
            .iter()
            .map(|ds| {
                q.iter()
                    .map(|qt| {
                        let hit = ds.iter().any(|d| d == qt || (qt.len() >= 4 && d.starts_with(qt.as_str())) || (d.len() >= 4 && qt.starts_with(d.as_str())));
                        if !hit {
                            return 0.0;
                        }
                        let df = *self.df.get(qt).unwrap_or(&1) as f32;
                        ((n - df + 0.5) / (df + 0.5) + 1.0).ln()
                    })
                    .sum::<f32>()
                    / (1.0 + 0.05 * ds.len() as f32)
            })
            .collect()
    }

    /// Los mejores resultados. `qvec`: el vector de la búsqueda, si hay buscador.
    pub fn search(&self, query: &str, qvec: Option<&[f32]>, now: i64) -> Vec<(f32, &Doc)> {
        let q = terms(query);
        let w = self.by_words(&q);
        let wmax = w.iter().cloned().fold(0.0f32, f32::max);
        let mut scored: Vec<(f32, usize)> = self
            .docs
            .iter()
            .enumerate()
            .filter_map(|(i, d)| {
                let words = if wmax > 0.0 { w[i] / wmax } else { 0.0 };
                let sem = qvec.and_then(|qv| self.vectors.get(&d.key()).map(|v| cosine(qv, v)));
                let score = match sem {
                    // El significado manda; las palabras exactas desempatan.
                    Some(c) => 0.65 * c + 0.35 * words,
                    None => words,
                };
                // Un poco de ventaja a lo reciente (hasta un año).
                let age = ((now - d.time).max(0) as f32 / (365.0 * 86_400.0)).min(1.0);
                let score = score + 0.04 * (1.0 - age);
                let enough = match sem {
                    Some(c) => c >= 0.45 || words >= 0.5,
                    None => words > 0.0,
                };
                enough.then_some((score, i))
            })
            .collect();
        scored.sort_by(|a, b| b.0.total_cmp(&a.0));
        scored.into_iter().take(SHOW).map(|(s, i)| (s, &self.docs[i])).collect()
    }

    /// Archivos que tienen que ver con un evento («Revisión contrato Acme»).
    /// Solo por palabras, y solo si se parecen de verdad.
    pub fn related(&self, title: &str) -> Vec<&Doc> {
        let q = terms(title);
        if q.is_empty() {
            return Vec::new();
        }
        let w = self.by_words(&q);
        let need = (q.len() as f32 * 0.6).ceil() as usize;
        let mut v: Vec<(f32, usize)> = w
            .iter()
            .enumerate()
            .filter(|(i, s)| **s > 0.0 && self.docs[*i].kind == Kind::File && q.iter().filter(|t| self.stems[*i].contains(t)).count() >= need.max(1))
            .map(|(i, s)| (*s, i))
            .collect();
        v.sort_by(|a, b| b.0.total_cmp(&a.0));
        v.into_iter().take(2).map(|(_, i)| &self.docs[i]).collect()
    }
}

pub fn index() -> Option<Arc<Index>> {
    INDEX.read().unwrap().clone()
}

// ---------------------------------------------------------------------------
// Construcción

struct Root {
    path: PathBuf,
    label: &'static str,
}

fn roots(app: &AppHandle) -> Vec<Root> {
    let p = app.path();
    let mut v = Vec::new();
    if let Ok(d) = p.document_dir() {
        v.push(Root { path: d, label: "Documentos" });
    }
    if let Ok(d) = p.download_dir() {
        v.push(Root { path: d, label: "Descargas" });
    }
    if let Ok(d) = p.desktop_dir() {
        v.push(Root { path: d, label: "Escritorio" });
    }
    v
}

const SKIP_DIRS: &[&str] = &["node_modules", "target", "appdata", "$recycle.bin", "venv", ".venv", "__pycache__", "bin", "obj", "dist", "build", "my games", "juegos"];

fn walk(dir: &Path, label: &str, rel: &mut Vec<String>, depth: usize, out: &mut Vec<Doc>) {
    if out.len() >= MAX_FILES {
        return;
    }
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    for e in rd.flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        if name.starts_with('.') || name.starts_with('~') || name.starts_with('$') || name.eq_ignore_ascii_case("desktop.ini") {
            continue;
        }
        let Ok(ft) = e.file_type() else { continue };
        if ft.is_symlink() {
            continue;
        }
        if ft.is_dir() {
            if depth < MAX_DEPTH && !SKIP_DIRS.contains(&name.to_lowercase().as_str()) {
                rel.push(name);
                walk(&e.path(), label, rel, depth + 1, out);
                rel.pop();
            }
            continue;
        }
        let Ok(meta) = e.metadata() else { continue };
        let mut place = vec![label.to_string()];
        place.extend(rel.iter().cloned());
        out.push(Doc { kind: Kind::File, title: name, target: e.path().to_string_lossy().into_owned(), place: place.join(" › "), time: files::mtime(&meta) });
        if out.len() >= MAX_FILES {
            return;
        }
    }
}

fn domain(url: &str) -> String {
    let rest = url.split("://").nth(1).unwrap_or(url);
    let host = rest.split(['/', '?', '#']).next().unwrap_or(rest);
    host.trim_start_matches("www.").to_string()
}

fn vectors_path(app: &AppHandle) -> Option<PathBuf> {
    files::data_file(app, "vectores.bin")
}

/// Vectores guardados: [clave u64][n u32][n × f32], todo en little endian.
fn load_vectors(path: Option<&Path>) -> HashMap<u64, Vec<f32>> {
    let mut map = HashMap::new();
    let Some(Ok(mut f)) = path.map(std::fs::File::open) else { return map };
    let mut buf = Vec::new();
    if f.read_to_end(&mut buf).is_err() {
        return map;
    }
    let mut i = 0;
    while i + 12 <= buf.len() {
        let key = u64::from_le_bytes(buf[i..i + 8].try_into().unwrap());
        let n = u32::from_le_bytes(buf[i + 8..i + 12].try_into().unwrap()) as usize;
        i += 12;
        if i + n * 4 > buf.len() {
            break;
        }
        let v = buf[i..i + n * 4].chunks_exact(4).map(|c| f32::from_le_bytes(c.try_into().unwrap())).collect();
        i += n * 4;
        map.insert(key, v);
    }
    map
}

fn save_vectors(path: Option<&Path>, map: &HashMap<u64, Vec<f32>>) {
    let Some(p) = path else { return };
    let mut buf = Vec::with_capacity(map.len() * (12 + 384 * 4));
    for (k, v) in map {
        buf.extend(k.to_le_bytes());
        buf.extend((v.len() as u32).to_le_bytes());
        for x in v {
            buf.extend(x.to_le_bytes());
        }
    }
    let tmp = p.with_extension("tmp");
    if let Ok(mut f) = std::fs::File::create(&tmp) {
        if f.write_all(&buf).is_ok() {
            drop(f);
            let _ = std::fs::rename(&tmp, p);
        }
    }
}

async fn rebuild(app: &AppHandle) {
    let roots = roots(app);
    let excluded = settings::load(app).excluded_apps;
    let mut docs = tauri::async_runtime::spawn_blocking(move || {
        let mut out = Vec::new();
        for r in &roots {
            walk(&r.path, r.label, &mut Vec::new(), 0, &mut out);
        }
        let since = cards::now() - 90 * 86_400;
        out.extend(historial::read(since, 5_000, &excluded).into_iter().map(|v| Doc {
            kind: Kind::Web,
            place: format!("{} · {}", domain(&v.url), v.browser),
            title: v.title,
            target: v.url,
            time: v.time,
        }));
        out
    })
    .await
    .unwrap_or_default();
    docs.sort_by(|a, b| b.time.cmp(&a.time));

    // Primero, el índice por palabras: ya se puede buscar.
    let vpath = vectors_path(app);
    let old = index().map(|i| i.vectors.clone()).unwrap_or_else(|| load_vectors(vpath.as_deref()));
    let wanted: Vec<u64> = docs.iter().take(MAX_VECTORS).map(Doc::key).collect();
    let mut vectors: HashMap<u64, Vec<f32>> = wanted.iter().filter_map(|k| old.get(k).map(|v| (*k, v.clone()))).collect();
    *INDEX.write().unwrap() = Some(Arc::new(Index::new(docs.clone(), vectors.clone())));

    // Luego, por significado, lo que falte. A trozos y sin prisa.
    let Some(emb) = app.state::<Coma>().brains.embedder().cloned() else { return };
    let missing: Vec<&Doc> = docs.iter().take(MAX_VECTORS).filter(|d| !vectors.contains_key(&d.key())).collect();
    if missing.is_empty() {
        return;
    }
    for chunk in missing.chunks(32) {
        let texts: Vec<String> = chunk.iter().map(|d| d.text()).collect();
        match emb.embed(&texts).await {
            Ok(vs) => {
                for (d, v) in chunk.iter().zip(vs) {
                    vectors.insert(d.key(), v);
                }
            }
            Err(e) => {
                eprintln!("buscador: {e}");
                break;
            }
        }
        tokio::time::sleep(Duration::from_millis(30)).await;
    }
    save_vectors(vpath.as_deref(), &vectors);
    *INDEX.write().unwrap() = Some(Arc::new(Index::new(docs, vectors)));
}

static RUNNING: AtomicBool = AtomicBool::new(false);

pub fn start(app: &AppHandle) {
    if RUNNING.swap(true, Ordering::SeqCst) {
        return;
    }
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(Duration::from_secs(45)).await;
        loop {
            if !app.state::<Coma>().paused.load(Ordering::Relaxed) {
                rebuild(&app).await;
            }
            tokio::time::sleep(REBUILD).await;
        }
    });
}

// ---------------------------------------------------------------------------
// La receta

fn when(t: i64, now: i64) -> String {
    let days = (now - t) / 86_400;
    let d = chrono::DateTime::from_timestamp(t, 0).map(|d| d.with_timezone(&chrono::Local));
    match days {
        0 => "hoy".into(),
        1 => "ayer".into(),
        2..=6 => format!("hace {days} días"),
        _ => d.map(|d| {
            const MO: [&str; 12] = ["ene", "feb", "mar", "abr", "may", "jun", "jul", "ago", "sep", "oct", "nov", "dic"];
            format!("{} {}", MO[chrono::Datelike::month0(&d) as usize], chrono::Datelike::year(&d))
        })
        .unwrap_or_default(),
    }
}

impl Recipe for Buscar {
    fn id(&self) -> &'static str {
        ID
    }

    fn act<'a>(&'a self, app: &'a AppHandle, card: &'a Card, action: &'a str) -> BoxFuture<'a, Outcome> {
        Box::pin(async move {
            if action == "web" {
                let q = card.data["query"].as_str().unwrap_or_default().to_string();
                super::internet::search_on(app, card.id, &q).await;
                return Outcome::Keep;
            }
            let items = card.data["items"].as_array().cloned().unwrap_or_default();
            let (verb, i) = action.split_once(':').unwrap_or((action, "0"));
            let Some(item) = i.parse::<usize>().ok().and_then(|i| items.get(i)) else { return Outcome::Close };
            let target = item["target"].as_str().unwrap_or_default();
            let file = item["kind"] == "File";
            if file && !Path::new(target).exists() {
                return Outcome::Fail("Ese archivo ya no está ahí.".into());
            }
            let r = match verb {
                "reveal" if file => files::reveal(Path::new(target)),
                _ => files::open(target),
            };
            match r {
                Ok(()) => Outcome::Keep,
                Err(e) => Outcome::Fail(e),
            }
        })
    }
}

/// Busca y deja la tarjeta con lo encontrado.
pub async fn find(app: AppHandle, query: String) {
    let Some(ix) = index() else {
        cards::push(
            &app,
            Card {
                recipe: ID.into(),
                source: "Buscar".into(),
                brain: "reglas".into(),
                title: format!("Buscar «{query}»"),
                body: "Todavía estoy repasando tus carpetas. Pregúntamelo otra vez en un minuto.".into(),
                actions: vec![Action::main("ok", "Vale")],
                quiet: true,
                ..Default::default()
            },
        );
        return;
    };
    let emb = app.state::<Coma>().brains.embedder().cloned();
    let qvec = match &emb {
        Some(e) => e.embed(&[query.clone()]).await.ok().and_then(|mut v| v.pop()),
        None => None,
    };
    let now = cards::now();
    let found = ix.search(&query, qvec.as_deref(), now);
    let brain = if qvec.is_some() { "buscador" } else { "reglas" };
    let items: Vec<_> = found.iter().map(|(_, d)| json!({ "kind": d.kind, "target": d.target })).collect();
    let lines: Vec<String> = found.iter().map(|(_, d)| format!("{} · {} · {}", d.title, d.place, when(d.time, now))).collect();
    let line_actions = (0..found.len()).map(|i| format!("open:{i}")).collect();
    let first_is_file = found.first().is_some_and(|(_, d)| d.kind == Kind::File);
    let mut actions = Vec::new();
    if first_is_file {
        actions.push(Action::main("reveal:0", "Ver el primero en su carpeta"));
    }
    actions.push(Action::other("ok", "Vale"));
    // Nada en tu equipo: quizá está en internet.
    if found.is_empty() && settings::load(&app).web {
        actions.insert(0, Action::main("web", "Buscar en internet"));
    }
    cards::push(
        &app,
        Card {
            recipe: ID.into(),
            source: "Buscar".into(),
            brain: brain.into(),
            title: if found.is_empty() { format!("No encuentro «{query}»") } else { format!("Lo que he encontrado de «{query}»") },
            body: if found.is_empty() {
                "Miro los nombres de lo que hay en Documentos, Descargas y Escritorio, y las webs que visitaste estos tres meses. Prueba con otras palabras.".into()
            } else {
                "Toca uno para abrirlo.".into()
            },
            lines,
            line_actions,
            actions,
            data: json!({ "items": items, "query": query }),
            quiet: true,
            expires: Some(now + 2 * 3600),
            ..Default::default()
        },
    );
}

#[cfg(test)]
pub mod tests {
    use super::*;

    #[derive(Deserialize)]
    pub struct Eval {
        pub docs: Vec<(String, String, String)>,
        pub queries: Vec<(String, String)>,
    }

    pub fn eval() -> (Vec<Doc>, Vec<(String, String)>) {
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../eval/busqueda.json");
        let e: Eval = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
        let docs = e
            .docs
            .into_iter()
            .map(|(kind, title, place)| Doc { kind: if kind == "web" { Kind::Web } else { Kind::File }, target: title.clone(), title, place, time: 1_780_000_000 })
            .collect();
        (docs, e.queries)
    }

    fn hits(ix: &Index, queries: &[(String, String)], vecs: Option<&[Vec<f32>]>) -> usize {
        queries
            .iter()
            .enumerate()
            .filter(|(i, (q, want))| {
                let r = ix.search(q, vecs.map(|v| v[*i].as_slice()), 1_780_000_000);
                let ok = r.iter().take(3).any(|(_, d)| &d.title == want);
                if !ok {
                    println!("  fallo: «{q}» quería «{want}», dio {:?}", r.iter().take(3).map(|(_, d)| &d.title).collect::<Vec<_>>());
                }
                ok
            })
            .count()
    }

    #[test]
    fn stems_are_forgiving() {
        assert_eq!(stem("Facturas"), stem("factura"));
        assert_eq!(stem("Hipotecas"), "hipote");
        assert_eq!(stem("móviles"), stem("movil"));
    }

    #[test]
    fn words_on_the_eval_set() {
        let (docs, queries) = eval();
        let ix = Index::new(docs, HashMap::new());
        let n = hits(&ix, &queries, None);
        println!("EVAL busqueda palabras: {n}/{} en los 3 primeros", queries.len());
        assert!(n * 2 >= queries.len(), "por palabras debería acertar al menos la mitad");
    }

    #[test]
    fn vectors_round_trip() {
        let p = std::env::temp_dir().join(format!("coma-vec-{}.bin", std::process::id()));
        let mut m = HashMap::new();
        m.insert(7u64, vec![0.5f32, -0.25, 1.0]);
        save_vectors(Some(&p), &m);
        assert_eq!(load_vectors(Some(&p)), m);
        let _ = std::fs::remove_file(p);
    }

    /// Con el buscador de verdad (lo ejecuta la CI).
    #[tokio::test]
    #[ignore]
    async fn meaning_on_the_eval_set() {
        let (docs, queries) = eval();
        let dir = std::env::var("MINIMIN_LLAMA_DIR").expect("MINIMIN_LLAMA_DIR");
        let models = std::env::var("MINIMIN_MODEL_DIR").expect("MINIMIN_MODEL_DIR");
        let exe = PathBuf::from(dir).join(if cfg!(windows) { "llama-server.exe" } else { "llama-server" });
        let emb = crate::brain::embed::Embedder {
            server: crate::brain::server::LlamaServer::new(crate::brain::server::ServerConfig {
                exe,
                model: crate::model::model_path(Path::new(&models), &crate::model::EMBED),
                args: ["--embedding", "-c", "2048", "-b", "2048", "-ub", "2048"].map(String::from).to_vec(),
                gpu: false,
                unload_after: Duration::from_secs(60),
            }),
        };
        let t0 = std::time::Instant::now();
        let dv = emb.embed(&docs.iter().map(Doc::text).collect::<Vec<_>>()).await.expect("vectores");
        let per_doc = t0.elapsed().as_secs_f32() * 1000.0 / docs.len() as f32;
        let qv = emb.embed(&queries.iter().map(|q| q.0.clone()).collect::<Vec<_>>()).await.unwrap();
        let ram = emb.server.ram_mb().await;
        let vectors: HashMap<u64, Vec<f32>> = docs.iter().map(Doc::key).zip(dv).collect();
        let ix = Index::new(docs, vectors);
        let n = hits(&ix, &queries, Some(&qv));
        println!("EVAL busqueda con buscador: {n}/{} en los 3 primeros · {per_doc:.1} ms por documento · RAM {:?} MB", queries.len(), ram);
        emb.server.stop();
        assert!(n * 10 >= queries.len() * 8, "con el buscador debería acertar al menos el 80%");
    }
}
