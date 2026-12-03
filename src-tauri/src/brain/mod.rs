//! El cerebro de Coma. `Brain` es la interfaz; hoy solo existe `LlamaCppBrain`,
//! pero está pensada para añadir después los modelos del sistema
//! (el modelo on-device de Apple, Phi Silica en Windows).

#[cfg(windows)]
mod job;
pub mod llamacpp;
mod sse;

use std::future::Future;
use std::pin::Pin;

pub type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// Personalidad de Coma. Corta a propósito: cada token del prompt cuesta
/// tiempo en un portátil sin GPU.
pub const SYSTEM_PROMPT: &str = "Eres Coma, una pequeña coma que vive en el escritorio \
de la persona con la que hablas y le hace compañía mientras trabaja. Tuteas siempre. \
Respondes en español con una o dos frases cortas, nunca más, con calidez y un humor \
tranquilo. Nunca regañas ni das sermones. Si no sabes algo, lo dices. No uses listas, \
títulos, párrafos ni emojis.\n\nEjemplo:\nPersona: Estoy agotado.\nComa: Pues para un \
momento y estira la espalda, que yo te guardo el sitio.";

#[derive(Clone, Debug)]
pub struct Turn {
    pub role: Role,
    pub content: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Role {
    User,
    Assistant,
}

impl Role {
    pub fn as_str(self) -> &'static str {
        match self {
            Role::User => "user",
            Role::Assistant => "assistant",
        }
    }
}

#[derive(Debug)]
pub enum BrainError {
    /// El modelo todavía no está descargado.
    NotReady,
    /// No se pudo arrancar o contactar con el motor.
    Engine(String),
}

impl std::fmt::Display for BrainError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            BrainError::NotReady => write!(f, "el modelo aún no está listo"),
            BrainError::Engine(e) => write!(f, "{e}"),
        }
    }
}

pub type TokenSink<'a> = Box<dyn FnMut(&str) + Send + 'a>;

pub trait Brain: Send + Sync {
    /// Genera una respuesta y va entregando el texto a trozos.
    fn reply<'a>(&'a self, turns: Vec<Turn>, on_token: TokenSink<'a>) -> BoxFuture<'a, Result<(), BrainError>>;

    /// Libera memoria si lleva un rato sin usarse. Se llama periódicamente.
    fn idle_tick(&self);

    /// Cierra el motor al salir de la app.
    fn shutdown(&self);
}
