//! `LlamaCppBrain`: lanza `llama-server` como proceso aparte y le habla por su
//! API compatible con OpenAI en 127.0.0.1. El proceso solo vive mientras se usa:
//! si Coma lleva unos minutos sin hablar, se cierra y libera la memoria.

use std::net::TcpListener;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use futures_util::StreamExt;

use super::sse::{SseParser, ThinkFilter};
use super::{Brain, BrainError, BoxFuture, Turn, TokenSink, SYSTEM_PROMPT};

/// Tras este tiempo sin preguntas, se apaga el motor.
const UNLOAD_AFTER: Duration = Duration::from_secs(5 * 60);
/// Tiempo máximo para cargar el modelo al arrancar.
const START_TIMEOUT: Duration = Duration::from_secs(90);

pub struct LlamaCppConfig {
    pub server_exe: PathBuf,
    pub model: PathBuf,
    pub context: u32,
    pub threads: Option<u32>,
    /// Usar la gráfica si llama.cpp encuentra una (Vulkan en Windows,
    /// Metal en Mac). Sin gráfica, sigue en el procesador.
    pub gpu: bool,
}

struct Running {
    child: Child,
    port: u16,
}

impl Drop for Running {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

struct Activity {
    active: usize,
    last_used: Instant,
}

struct RequestGuard<'a>(&'a Mutex<Activity>);

impl Drop for RequestGuard<'_> {
    fn drop(&mut self) {
        let mut activity = self.0.lock().unwrap();
        activity.active -= 1;
        activity.last_used = Instant::now();
    }
}

pub struct LlamaCppBrain {
    cfg: LlamaCppConfig,
    running: tokio::sync::Mutex<Option<Running>>,
    activity: Mutex<Activity>,
    http: reqwest::Client,
}

impl LlamaCppBrain {
    pub fn new(cfg: LlamaCppConfig) -> Self {
        Self {
            cfg,
            running: tokio::sync::Mutex::new(None),
            activity: Mutex::new(Activity { active: 0, last_used: Instant::now() }),
            http: reqwest::Client::builder()
                .no_proxy()
                .build()
                .expect("cliente HTTP local"),
        }
    }

    fn begin_request(&self) -> RequestGuard<'_> {
        self.activity.lock().unwrap().active += 1;
        RequestGuard(&self.activity)
    }

    /// Devuelve el puerto de un llama-server vivo, arrancándolo si hace falta.
    async fn ensure_started(&self) -> Result<u16, BrainError> {
        if !self.cfg.model.exists() {
            return Err(BrainError::NotReady);
        }
        let mut guard = self.running.lock().await;
        if let Some(r) = guard.as_mut() {
            match r.child.try_wait() {
                Ok(None) => return Ok(r.port),
                _ => *guard = None,
            }
        }

        let port = free_port().map_err(|e| BrainError::Engine(format!("sin puerto libre: {e}")))?;
        let mut cmd = Command::new(&self.cfg.server_exe);
        cmd.arg("-m")
            .arg(&self.cfg.model)
            .args(["--host", "127.0.0.1", "--port", &port.to_string()])
            .args(["-c", &self.cfg.context.to_string(), "-np", "1"])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        if self.cfg.gpu {
            cmd.args(["-ngl", "99"]);
        } else {
            cmd.args(["-ngl", "0", "--device", "none"]);
        }
        if let Some(t) = self.cfg.threads {
            cmd.args(["-t", &t.to_string()]);
        }
        if let Some(dir) = self.cfg.server_exe.parent() {
            cmd.current_dir(dir);
        }
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            cmd.creation_flags(CREATE_NO_WINDOW);
        }
        let child = cmd
            .spawn()
            .map_err(|e| BrainError::Engine(format!("no se pudo lanzar llama-server: {e}")))?;
        #[cfg(windows)]
        super::job::tie_to_app(&child);
        // También se recoge el proceso si se cancela la espera de /health.
        let mut running = Running { child, port };

        let health = format!("http://127.0.0.1:{port}/health");
        let deadline = Instant::now() + START_TIMEOUT;
        loop {
            if let Some(status) = running.child.try_wait().map_err(|e| {
                BrainError::Engine(format!("no se pudo consultar llama-server: {e}"))
            })? {
                return Err(BrainError::Engine(format!("llama-server se cerró al arrancar ({status})")));
            }
            let remaining = deadline.saturating_duration_since(Instant::now());
            if let Ok(r) = self.http.get(&health).timeout(remaining).send().await {
                if r.status().is_success() {
                    break;
                }
            }
            if Instant::now() > deadline {
                return Err(BrainError::Engine("llama-server tardó demasiado en cargar el modelo".into()));
            }
            tokio::time::sleep(Duration::from_millis(200)).await;
        }
        *guard = Some(running);
        Ok(port)
    }

    async fn stream_reply(&self, port: u16, turns: Vec<Turn>, mut on_token: TokenSink<'_>) -> Result<(), BrainError> {
        let mut messages = vec![serde_json::json!({ "role": "system", "content": SYSTEM_PROMPT })];
        messages.extend(
            turns
                .iter()
                .map(|t| serde_json::json!({ "role": t.role.as_str(), "content": t.content })),
        );
        // Sin tope de longitud. Muestreo recomendado por Qwen para Qwen3.5
        // sin razonamiento (tareas generales).
        let body = serde_json::json!({
            "messages": messages,
            "stream": true,
            "temperature": 0.7,
            "top_p": 0.8,
            "top_k": 20,
            "min_p": 0.0,
            "presence_penalty": 1.5,
            "cache_prompt": true,
            // El razonamiento haría esperar demasiado en CPU.
            "chat_template_kwargs": { "enable_thinking": false },
        });
        let resp = self
            .http
            .post(format!("http://127.0.0.1:{port}/v1/chat/completions"))
            .header("content-type", "application/json")
            .body(body.to_string())
            .send()
            .await
            .map_err(|e| BrainError::Engine(format!("falló la solicitud a llama-server: {e}")))?;
        if !resp.status().is_success() {
            let status = resp.status();
            let text = resp.text().await.unwrap_or_default();
            return Err(BrainError::Engine(format!("llama-server respondió {status}: {text}")));
        }

        let mut parser = SseParser::default();
        let mut think = ThinkFilter::default();
        let mut started = false;
        let mut output = |text: &str| {
            let text = if started { text } else { text.trim_start() };
            if !text.is_empty() {
                started = true;
                on_token(text);
            }
        };
        let mut emit = |piece: &str| output(&think.push(piece));
        let mut stream = resp.bytes_stream();
        while let Some(chunk) = stream.next().await {
            let chunk = chunk.map_err(|e| {
                BrainError::Engine(format!("falló la lectura del stream de llama-server: {e}"))
            })?;
            if parser.push(&chunk, &mut emit).map_err(BrainError::Engine)? {
                break;
            }
        }
        parser.finish(emit).map_err(BrainError::Engine)?;
        output(&think.finish());
        Ok(())
    }
}

impl Brain for LlamaCppBrain {
    fn reply<'a>(&'a self, turns: Vec<Turn>, on_token: TokenSink<'a>) -> BoxFuture<'a, Result<(), BrainError>> {
        Box::pin(async move {
            let _request = self.begin_request();
            let port = self.ensure_started().await?;
            self.stream_reply(port, turns, on_token).await
        })
    }

    fn idle_tick(&self) {
        // Decidir y retirar el proceso bajo los mismos cerrojos: una petición
        // nueva o bien protege este motor o bien arrancará el siguiente.
        if let Ok(mut guard) = self.running.try_lock() {
            let activity = self.activity.lock().unwrap();
            if activity.active == 0 && activity.last_used.elapsed() >= UNLOAD_AFTER {
                let old = guard.take();
                drop(activity);
                drop(old);
            }
        }
    }

    fn shutdown(&self) {
        if let Ok(mut guard) = self.running.try_lock() {
            *guard = None;
        }
    }
}

impl Drop for LlamaCppBrain {
    fn drop(&mut self) {
        self.shutdown();
    }
}

fn free_port() -> std::io::Result<u16> {
    Ok(TcpListener::bind("127.0.0.1:0")?.local_addr()?.port())
}

/// Ruta del ejecutable dentro de la carpeta de recursos de la app.
pub fn server_exe_in(dir: &std::path::Path) -> PathBuf {
    let name = if cfg!(windows) { "llama-server.exe" } else { "llama-server" };
    dir.join("llama").join(name)
}

impl LlamaCppBrain {
    /// Memoria que usa llama-server ahora mismo (solo Windows, para la CI).
    #[cfg(test)]
    async fn server_ram_mb(&self) -> Option<u64> {
        let pid = self.running.lock().await.as_ref()?.child.id();
        if !cfg!(windows) {
            return None;
        }
        // tasklist /FO CSV: "llama-server.exe","1234","Console","1","1.234.567 K"
        let out = Command::new("tasklist")
            .args(["/FI", &format!("PID eq {pid}"), "/FO", "CSV", "/NH"])
            .output()
            .ok()?;
        let line = String::from_utf8_lossy(&out.stdout).into_owned();
        let kb: String = line.rsplit("\",\"").next()?.chars().filter(|c| c.is_ascii_digit()).collect();
        Some(kb.parse::<u64>().ok()? / 1024)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::brain::Role;

    #[tokio::test]
    async fn idle_tick_waits_for_all_requests_and_restarts_timeout_after_cancellation() {
        let exe = std::env::current_exe().unwrap();
        let brain = LlamaCppBrain::new(LlamaCppConfig {
            server_exe: exe.clone(),
            model: exe.clone(),
            context: 0,
            threads: None,
            gpu: false,
        });
        let mut running = brain.running.lock().await;
        // Proceso de prueba, sin modelo ni dependencia de comandos del sistema.
        let child = Command::new(exe).arg("--list").stdout(Stdio::null()).spawn().unwrap();
        *running = Some(Running { child, port: 0 });
        let streaming = brain.begin_request();
        let mut queued = brain.reply(vec![], Box::new(|_| {}));
        assert!(futures_util::poll!(&mut queued).is_pending());
        assert_eq!(brain.activity.lock().unwrap().active, 2);
        drop(queued);
        drop(running);

        brain.activity.lock().unwrap().last_used = Instant::now() - UNLOAD_AFTER;
        brain.idle_tick();
        assert!(brain.running.lock().await.is_some());
        drop(streaming);
        brain.idle_tick();
        assert!(brain.running.lock().await.is_some());

        brain.activity.lock().unwrap().last_used = Instant::now() - UNLOAD_AFTER;
        brain.idle_tick();
        assert!(brain.running.lock().await.is_none());
    }

    /// Prueba real: necesita `MINIMIN_LLAMA_DIR` (carpeta con llama-server)
    /// y `MINIMIN_MODEL` (ruta al .gguf). La ejecuta la CI.
    const CONTEXT_QUESTION: &str = "¿Me lo resumes en una frase?";

    /// Igual que en la app: app activa y texto copiado delante de la pregunta.
    fn with_context(question: &str) -> String {
        let app = crate::sensors::ActiveApp {
            name: "Microsoft Outlook".into(),
            process: "outlook.exe".into(),
            title: "Re: Cambio de fecha de la entrega".into(),
            ..Default::default()
        };
        let extra = crate::context::Extra {
            clipboard: Some(
                "Hola equipo: el cliente nos pide adelantar la entrega del proyecto al viernes 12. \
                 Necesitamos cerrar las pruebas el miércoles y dejar el jueves para corregir errores. \
                 Si alguien no puede, que avise hoy. Gracias, Marta"
                    .into(),
            ),
            screen: None,
        };
        crate::context::compose(Some(&app), &extra, question)
    }

    #[tokio::test]
    #[ignore]
    async fn answers_a_short_question_quickly() {
        let dir = std::env::var("MINIMIN_LLAMA_DIR").expect("MINIMIN_LLAMA_DIR");
        let model = std::env::var("MINIMIN_MODEL").expect("MINIMIN_MODEL");
        let brain = LlamaCppBrain::new(LlamaCppConfig {
            server_exe: PathBuf::from(dir).join(if cfg!(windows) { "llama-server.exe" } else { "llama-server" }),
            model: PathBuf::from(model),
            context: 4096,
            threads: None,
            gpu: std::env::var("MINIMIN_CPU_ONLY").is_err(),
        });

        let t0 = Instant::now();
        brain.ensure_started().await.expect("arranque");
        let load = t0.elapsed();

        // Preguntas sueltas y una conversación de dos turnos.
        let chats: &[&[&str]] = &[
            &["Hola, ¿quién eres?"],
            &["Llevo dos horas programando, ¿qué me recomiendas?"],
            &["¿Me ayudas a escribir un asunto para un correo pidiendo un día libre?"],
            &["Hoy estoy un poco triste", "Gracias, ¿me cuentas algo para animarme?"],
            &["¿Cuánto es 15 por 12?"],
            &[CONTEXT_QUESTION],
        ];
        for chat in chats {
            let mut turns = Vec::new();
            for question in chat.iter() {
                let content = if *question == CONTEXT_QUESTION {
                    with_context(question)
                } else {
                    question.to_string()
                };
                turns.push(Turn { role: Role::User, content });
                let t1 = Instant::now();
                let mut first: Option<Duration> = None;
                let mut text = String::new();
                brain
                    .reply(
                        turns.clone(),
                        Box::new(|t: &str| {
                            if first.is_none() {
                                first = Some(t1.elapsed());
                            }
                            text.push_str(t);
                        }),
                    )
                    .await
                    .expect("respuesta");
                let tokens = text.split_whitespace().count();
                println!(
                    "P: {question}\nR: {}\n   primer texto: {:.2}s · total: {:.2}s · {tokens} palabras",
                    text.trim().replace('\n', " ⏎ "),
                    first.unwrap_or_default().as_secs_f32(),
                    t1.elapsed().as_secs_f32()
                );
                assert!(!text.trim().is_empty());
                turns.push(Turn { role: Role::Assistant, content: text });
            }
        }
        if let Some(mb) = brain.server_ram_mb().await {
            println!("RAM de llama-server: {mb} MB");
        }
        println!("carga del modelo: {:.2}s", load.as_secs_f32());
        brain.shutdown();
    }
}
