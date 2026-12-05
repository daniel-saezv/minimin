//! El catálogo de recetas. Cada receta es código: sabe cuándo tiene algo que
//! ofrecer (disparador y filtro, con reglas baratas), cómo prepararlo (a
//! veces con ayuda de un modelo, que solo rellena huecos) y qué hacer con
//! cada botón de su tarjeta. El modelo nunca decide qué hacer.

pub mod bienvenida;
pub mod buscar;
pub mod calendario;
pub mod capturas;
pub mod descargas;
pub mod dia;
pub mod internet;
pub mod memoria;
pub mod portapapeles;
pub mod pregunta;
pub mod recordatorios;

use serde_json::Value;
use tauri::AppHandle;

use crate::brain::BoxFuture;
use crate::cards::Card;

/// Qué pasó al pulsar un botón.
pub enum Outcome {
    /// Hecho: la tarjeta se va y, si hay nota, queda en «Lo que hice hoy».
    Done { note: Option<String>, undo: Option<Value> },
    /// Se quita sin apuntar nada.
    Close,
    /// La receta ya cambió la tarjeta (o no hay nada que cambiar).
    Keep,
    /// Un aviso corto en el Hilo; la tarjeta se queda.
    Toast(String),
    /// No se pudo; se enseña en la tarjeta.
    Fail(String),
}

impl Outcome {
    pub fn done(note: impl Into<String>) -> Self {
        Outcome::Done { note: Some(note.into()), undo: None }
    }
    pub fn undoable(note: impl Into<String>, undo: Value) -> Self {
        Outcome::Done { note: Some(note.into()), undo: Some(undo) }
    }
}

pub trait Recipe: Send + Sync {
    fn id(&self) -> &'static str;
    /// Nombre en el menú «Avisos» de la bandeja. `None`: no se puede silenciar.
    fn label(&self) -> Option<&'static str> {
        None
    }
    /// Una línea en Ajustes: qué te deja hecho.
    fn hint(&self) -> &'static str {
        ""
    }
    fn act<'a>(&'a self, app: &'a AppHandle, card: &'a Card, action: &'a str) -> BoxFuture<'a, Outcome>;
    fn undo(&self, _app: &AppHandle, _data: &Value) -> Result<(), String> {
        Err("Eso no se puede deshacer.".into())
    }
}

static ALL: &[&dyn Recipe] = &[
    &bienvenida::Bienvenida,
    &pregunta::Pregunta,
    &memoria::Memoria,
    &descargas::Descargas,
    &capturas::Capturas,
    &portapapeles::Portapapeles,
    &recordatorios::Recordatorios,
    &calendario::Calendario,
    &dia::Dia,
    &buscar::Buscar,
    &internet::Internet,
];

/// Tras la bienvenida: cada receta con vigilante empieza a mirar lo suyo.
pub fn start_watchers(app: &AppHandle) {
    descargas::start(app);
    capturas::start(app);
    portapapeles::start(app);
    recordatorios::start(app);
    calendario::start(app);
    dia::start(app);
    buscar::start(app);
}

pub fn all() -> &'static [&'static dyn Recipe] {
    ALL
}

pub fn get(id: &str) -> Option<&'static dyn Recipe> {
    ALL.iter().copied().find(|r| r.id() == id)
}

/// Las que se pueden silenciar, para el menú de la bandeja.
pub fn mutable() -> impl Iterator<Item = &'static dyn Recipe> {
    ALL.iter().copied().filter(|r| r.label().is_some())
}
