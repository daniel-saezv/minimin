//! Lo que Coma sabe de ti: tu nombre, a qué hora empiezas y lo que le pides
//! que recuerde («acuérdate de que mi gestor es Luis»). Todo en un JSON
//! local; se le pasa al modelo cuando redacta, nunca sale del equipo.

use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Manager};

use crate::settings;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Fact {
    pub id: u64,
    pub text: String,
    pub created: i64,
}

#[derive(Default, Serialize, Deserialize)]
struct Store {
    facts: Vec<Fact>,
    next: u64,
}

/// Tope de hechos que entran en el prompt: cada uno cuesta tiempo en CPU.
const MAX_IN_PROMPT: usize = 20;

fn path(app: &AppHandle) -> Option<std::path::PathBuf> {
    app.path().app_local_data_dir().ok().map(|d| d.join("memoria.json"))
}

fn load(app: &AppHandle) -> Store {
    path(app)
        .and_then(|p| std::fs::read_to_string(p).ok())
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_default()
}

fn save(app: &AppHandle, s: &Store) {
    let Some(p) = path(app) else { return };
    if let Some(d) = p.parent() {
        let _ = std::fs::create_dir_all(d);
    }
    if let Ok(t) = serde_json::to_string_pretty(s) {
        let _ = std::fs::write(p, t);
    }
}

pub fn facts(app: &AppHandle) -> Vec<Fact> {
    load(app).facts
}

pub fn remember(app: &AppHandle, text: &str) -> Fact {
    let mut s = load(app);
    s.next += 1;
    let f = Fact { id: s.next, text: text.trim().trim_end_matches('.').to_string(), created: crate::cards::now() };
    s.facts.push(f.clone());
    save(app, &s);
    f
}

pub fn forget(app: &AppHandle, id: u64) -> Option<Fact> {
    let mut s = load(app);
    let pos = s.facts.iter().position(|f| f.id == id)?;
    let f = s.facts.remove(pos);
    save(app, &s);
    Some(f)
}

/// Olvida el hecho que más se parece a lo que se pide olvidar.
pub fn forget_like(app: &AppHandle, what: &str) -> Option<Fact> {
    let what = crate::text::fold(what);
    let words: Vec<&str> = what.split_whitespace().filter(|w| w.len() > 2).collect();
    let s = load(app);
    let best = s
        .facts
        .iter()
        .map(|f| {
            let t = crate::text::fold(&f.text);
            (words.iter().filter(|w| t.contains(**w)).count(), f.id)
        })
        .filter(|(n, _)| *n > 0)
        .max_by_key(|(n, _)| *n)?;
    forget(app, best.1)
}

/// El prompt de sistema con lo que Coma sabe de ti.
pub fn system_prompt(app: &AppHandle, base: &str) -> String {
    let s = settings::load(app);
    let mut out = base.to_string();
    if let Some(name) = s.name.as_deref().filter(|n| !n.trim().is_empty()) {
        out.push_str(&format!(" Se llama {}.", name.trim()));
    }
    let facts = facts(app);
    if !facts.is_empty() {
        out.push_str("\nLo que te ha pedido que recuerdes:");
        for f in facts.iter().rev().take(MAX_IN_PROMPT) {
            out.push_str("\n- ");
            out.push_str(&f.text);
        }
    }
    out
}
