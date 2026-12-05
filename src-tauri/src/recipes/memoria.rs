//! «Acuérdate de que…»: Coma lo apunta y lo tiene en cuenta cuando redacta.

use serde_json::json;
use tauri::AppHandle;

use super::{Outcome, Recipe};
use crate::brain::BoxFuture;
use crate::cards::{self, Action, Card};
use crate::memory;

pub struct Memoria;

impl Recipe for Memoria {
    fn id(&self) -> &'static str {
        "memoria"
    }

    fn act<'a>(&'a self, app: &'a AppHandle, card: &'a Card, action: &'a str) -> BoxFuture<'a, Outcome> {
        Box::pin(async move {
            match action {
                "forget" => {
                    let id = card.data["id"].as_u64().unwrap_or_default();
                    match memory::forget(app, id) {
                        Some(f) => Outcome::done(format!("Olvidado: «{}».", f.text)),
                        None => Outcome::Close,
                    }
                }
                _ => Outcome::Close,
            }
        })
    }
}

pub fn remembered(app: &AppHandle, fact: &str) {
    let f = memory::remember(app, fact);
    cards::note(app, "memoria", format!("Apuntado: «{}».", f.text), None);
    cards::push(
        app,
        Card {
            recipe: "memoria".into(),
            source: "Memoria".into(),
            brain: "reglas".into(),
            title: format!("Apuntado: {}", f.text),
            body: "Lo tendré en cuenta cuando te escriba algo.".into(),
            actions: vec![Action::main("ok", "Vale"), Action::other("forget", "Olvídalo")],
            data: json!({ "id": f.id }),
            quiet: true,
            ..Default::default()
        },
    );
}

pub fn forgot(app: &AppHandle, what: &str) {
    let (title, body) = match memory::forget_like(app, what) {
        Some(f) => (format!("Olvidado: {}", f.text), String::new()),
        None => ("No tenía nada apuntado sobre eso".to_string(), "Para ver lo que recuerdo, pregúntame «¿qué sabes de mí?».".to_string()),
    };
    cards::push(
        app,
        Card {
            recipe: "memoria".into(),
            source: "Memoria".into(),
            brain: "reglas".into(),
            title,
            body,
            actions: vec![Action::main("ok", "Vale")],
            quiet: true,
            ..Default::default()
        },
    );
}

pub fn list(app: &AppHandle) {
    let facts = memory::facts(app);
    let name = crate::settings::load(app).name;
    let mut lines: Vec<String> = name.map(|n| format!("Te llamas {n}.")).into_iter().collect();
    lines.extend(facts.iter().map(|f| f.text.clone()));
    let empty = lines.is_empty();
    cards::push(
        app,
        Card {
            recipe: "memoria".into(),
            source: "Memoria".into(),
            brain: "reglas".into(),
            title: if empty { "Aún no me has pedido que recuerde nada".into() } else { "Esto es lo que sé de ti".into() },
            body: "Dime «acuérdate de que…» para apuntar algo, u «olvida…» para borrarlo.".into(),
            lines,
            actions: vec![Action::main("ok", "Vale")],
            quiet: true,
            ..Default::default()
        },
    );
}
