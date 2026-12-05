//! Los cerebros de Coma, en cascada: cada tarea baja al más barato que la
//! resuelve. Reglas (código, sin modelo) → `filler` (rellena huecos con
//! JSON forzado por gramática) → `writer` (redacta). En equipos modestos
//! los dos son el mismo modelo pequeño y comparten proceso.

#[cfg(windows)]
mod job;
pub mod embed;
pub mod llm;
pub mod server;
mod sse;

use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use llm::Llm;
use server::{LlamaServer, ServerConfig};

use crate::model::ModelSpec;

/// Propósito de Coma. Cómo responder lo decide el modelo; la última frase
/// solo describe el medio (un panel pequeño de texto plano).
pub const SYSTEM_PROMPT: &str = "Eres Coma, una pequeña coma de tinta azul que vive en \
el escritorio de la persona con la que hablas. Tu propósito es acompañarla mientras \
trabaja, ayudarla en lo que necesite y hacer su día un poco mejor. Le escribes en una \
tarjeta pequeña de texto plano: sin listas, títulos, emojis ni acotaciones.";

#[derive(Clone, Debug)]
pub struct Turn {
    pub role: Role,
    pub content: String,
}

impl Turn {
    pub fn system(c: impl Into<String>) -> Self {
        Self { role: Role::System, content: c.into() }
    }
    pub fn user(c: impl Into<String>) -> Self {
        Self { role: Role::User, content: c.into() }
    }
    pub fn assistant(c: impl Into<String>) -> Self {
        Self { role: Role::Assistant, content: c.into() }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Role {
    System,
    User,
    Assistant,
}

impl Role {
    pub fn as_str(self) -> &'static str {
        match self {
            Role::System => "system",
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
pub type BoxFuture<'a, T> = std::pin::Pin<Box<dyn std::future::Future<Output = T> + Send + 'a>>;

/// Tras este tiempo sin usarse, cada motor se cierra y libera su memoria.
const UNLOAD_AFTER: Duration = Duration::from_secs(5 * 60);

pub struct Brains {
    pub filler: Arc<Llm>,
    pub writer: Arc<Llm>,
    pub embedder: Arc<embed::Embedder>,
    /// Mientras baja el que redacta, el que ya hubiera en el disco (p. ej.
    /// el 2B mientras se descarga el 4B), antes que el pequeño.
    pub backup: Option<Arc<Llm>>,
}

pub struct BrainSetup<'a> {
    pub server_exe: &'a Path,
    pub model_dir: &'a Path,
    pub filler: &'static ModelSpec,
    pub writer: &'static ModelSpec,
    pub embed: &'static ModelSpec,
    pub backup: Option<&'static ModelSpec>,
    pub context: u32,
    pub gpu: bool,
}

impl Brains {
    pub fn new(s: BrainSetup<'_>) -> Self {
        let make = |spec: &'static ModelSpec, ctx: u32| {
            Arc::new(Llm::new(
                spec.short,
                LlamaServer::new(ServerConfig {
                    exe: s.server_exe.to_path_buf(),
                    model: crate::model::model_path(s.model_dir, spec),
                    args: vec!["-c".into(), ctx.to_string()],
                    gpu: s.gpu,
                    unload_after: UNLOAD_AFTER,
                }),
            ))
        };
        let writer = make(s.writer, s.context);
        let filler = if s.filler.id == s.writer.id { writer.clone() } else { make(s.filler, 4096) };
        // Pequeño y rápido en CPU: no ocupa la gráfica que usan los otros.
        let embedder = Arc::new(embed::Embedder {
            server: LlamaServer::new(ServerConfig {
                exe: s.server_exe.to_path_buf(),
                model: crate::model::model_path(s.model_dir, s.embed),
                args: ["--embedding", "-c", "2048", "-b", "2048", "-ub", "2048"].map(String::from).to_vec(),
                gpu: false,
                unload_after: UNLOAD_AFTER,
            }),
        });
        let backup = s.backup.filter(|b| b.id != s.writer.id && b.id != s.filler.id).map(|b| make(b, s.context));
        Self { filler, writer, embedder, backup }
    }

    /// El que redacta; si aún no está descargado, el pequeño hace de los dos.
    pub fn writer(&self) -> Option<&Arc<Llm>> {
        if self.writer.ready() {
            Some(&self.writer)
        } else if let Some(b) = self.backup.as_ref().filter(|b| b.ready()) {
            Some(b)
        } else if self.filler.ready() {
            Some(&self.filler)
        } else {
            None
        }
    }

    /// El que rellena huecos; si solo está el grande, lo hace él.
    pub fn filler(&self) -> Option<&Arc<Llm>> {
        if self.filler.ready() {
            Some(&self.filler)
        } else if self.writer.ready() {
            Some(&self.writer)
        } else {
            None
        }
    }

    pub fn idle_tick(&self) {
        self.filler.server.idle_tick();
        self.writer.server.idle_tick();
        self.embedder.server.idle_tick();
        if let Some(b) = &self.backup {
            b.server.idle_tick();
        }
    }

    pub fn embedder(&self) -> Option<&Arc<embed::Embedder>> {
        self.embedder.ready().then_some(&self.embedder)
    }

    pub fn shutdown(&self) {
        self.filler.server.stop();
        self.writer.server.stop();
        self.embedder.server.stop();
        if let Some(b) = &self.backup {
            b.server.stop();
        }
    }
}

#[cfg(test)]
pub mod tests {
    //! Pruebas reales con llama-server. Necesitan `MINIMIN_LLAMA_DIR`
    //! (carpeta con llama-server) y `MINIMIN_MODEL_DIR` (modelos). La CI
    //! las ejecuta en Windows tras descargar los modelos.

    use super::*;
    use std::path::PathBuf;
    use std::time::Instant;

    pub fn llm_for(spec: &'static ModelSpec) -> Option<Llm> {
        let dir = std::env::var("MINIMIN_LLAMA_DIR").ok()?;
        let models = std::env::var("MINIMIN_MODEL_DIR").ok()?;
        let exe = PathBuf::from(dir).join(if cfg!(windows) { "llama-server.exe" } else { "llama-server" });
        let model = crate::model::model_path(Path::new(&models), spec);
        if !model.exists() {
            return None;
        }
        Some(Llm::new(
            spec.short,
            LlamaServer::new(ServerConfig {
                exe,
                model,
                args: vec!["-c".into(), "4096".into()],
                gpu: std::env::var("MINIMIN_CPU_ONLY").is_err(),
                unload_after: UNLOAD_AFTER,
            }),
        ))
    }

    /// Una pregunta suelta y otra con contexto, para medir tiempos y RAM.
    #[tokio::test]
    #[ignore]
    async fn answers_questions_quickly() {
        for spec in crate::model::TEXT_MODELS {
            let Some(llm) = llm_for(spec) else { continue };
            let t0 = Instant::now();
            llm.server.base().await.expect("arranque");
            let load = t0.elapsed();
            for q in [
                "Hola, ¿quién eres?",
                "¿Me ayudas a escribir un asunto para un correo pidiendo un día libre?",
                "[Texto que he copiado]\nHola equipo: el cliente nos pide adelantar la entrega al viernes 12. Cerramos pruebas el miércoles. Marta\n[Fin del texto copiado]\n\n¿Me lo resumes en una frase?",
            ] {
                let t1 = Instant::now();
                let turns = [Turn::system(SYSTEM_PROMPT), Turn::user(q)];
                let text = llm.write(&turns).await.expect("respuesta");
                println!("{} P: {}\n{} R: {}\n   total: {:.2}s", spec.short, q.lines().last().unwrap(), spec.short, text.replace('\n', " ⏎ "), t1.elapsed().as_secs_f32());
                assert!(!text.is_empty());
            }
            if let Some(mb) = llm.server.ram_mb().await {
                println!("RAM {}: {mb} MB", spec.short);
            }
            println!("carga {}: {:.2}s", spec.short, load.as_secs_f32());
            llm.server.stop();
        }
    }
}
