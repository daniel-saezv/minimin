//! La bienvenida del Hilo: tres preguntas y listo. Mientras se contestan,
//! el modelo se descarga y Coma ya va mirando Descargas con reglas.

use serde::Deserialize;
use tauri::AppHandle;

use super::{Outcome, Recipe};
use crate::brain::BoxFuture;
use crate::cards::{self, Card};
use crate::settings;

pub struct Bienvenida;

impl Recipe for Bienvenida {
    fn id(&self) -> &'static str {
        "bienvenida"
    }

    fn act<'a>(&'a self, _app: &'a AppHandle, _card: &'a Card, _action: &'a str) -> BoxFuture<'a, Outcome> {
        Box::pin(async { Outcome::Keep })
    }
}

/// La tarjeta con el formulario. Solo una vez.
pub fn show(app: &AppHandle) {
    if settings::load(app).welcomed {
        return;
    }
    cards::push(
        app,
        Card {
            recipe: "bienvenida".into(),
            source: "Coma".into(),
            brain: "reglas".into(),
            title: "Encantada. Tres preguntas y te dejo tranquila".into(),
            key: "bienvenida".into(),
            form: Some("bienvenida".into()),
            quiet: true,
            ..Default::default()
        },
    );
}

#[derive(Deserialize)]
pub struct Answers {
    pub name: String,
    pub day_start: u8,
    pub organize: bool,
    /// Dirección iCal secreta (opcional).
    #[serde(default)]
    pub calendar: String,
}

#[tauri::command]
pub async fn welcome_save(app: AppHandle, id: u64, answers: Answers) -> Result<(), String> {
    // El calendario se prueba antes: si la dirección falla, se dice en el
    // formulario y no se pierde lo demás.
    let calendar = answers.calendar.trim();
    let calendar_note = if calendar.is_empty() { None } else { Some(super::calendario::connect(&app, calendar).await?) };
    let mut s = settings::load(&app);
    let name = answers.name.trim();
    s.name = (!name.is_empty()).then(|| name.chars().take(40).collect());
    s.day_start = answers.day_start.clamp(5, 13);
    s.organize = answers.organize;
    s.welcomed = true;
    settings::save(&app, &s);
    cards::finish(&app, id, None, None);
    let hello = match &s.name {
        Some(n) => format!("¡Hola, {n}! Ya estoy mirando qué puedo dejarte hecho."),
        None => "¡Hecho! Ya estoy mirando qué puedo dejarte hecho.".into(),
    };
    cards::note(&app, "bienvenida", hello, None);
    if let Some(n) = calendar_note {
        cards::note(&app, "calendario", n, None);
    }
    crate::coma::after_welcome(&app);
    Ok(())
}
