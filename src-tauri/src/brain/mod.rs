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
/// Solo el propósito de Coma: cómo responder lo decide el modelo.
pub const SYSTEM_PROMPT: &str = "Eres Coma, una pequeña coma de tinta azul que vive en \
el escritorio de la persona con la que hablas. Tu propósito es acompañarla mientras \
trabaja, ayudarla en lo que necesite y hacer su día un poco mejor. Ves lo que está \
haciendo y tienes iniciativa: si ves en qué echarle una mano, se lo ofreces tú. Habláis \
a través de una burbuja pequeña junto a ti, como en un chat entre amigos: sin listas, \
títulos, emojis ni acotaciones.";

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

/// Para qué se le habla al modelo: cambia el muestreo, no el prompt.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Style {
    /// Conversación: el modelo decide cuánto decir.
    Chat,
    /// Propuesta por iniciativa propia: una sola pregunta corta, sin
    /// divagar. Muestreo más sereno y se corta en la primera línea.
    Offer,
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
    fn reply<'a>(&'a self, turns: Vec<Turn>, style: Style, on_token: TokenSink<'a>) -> BoxFuture<'a, Result<(), BrainError>>;

    /// Libera memoria si lleva un rato sin usarse. Se llama periódicamente.
    fn idle_tick(&self);

    /// Cierra el motor al salir de la app.
    fn shutdown(&self);
}
