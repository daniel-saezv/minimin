//! Un `llama-server` como proceso aparte, hablado por HTTP en 127.0.0.1.
//! Solo vive mientras se usa: tras unos minutos sin peticiones se cierra y
//! libera la memoria. Lo usan tanto los modelos de texto como el de
//! embeddings; cada uno con su propio proceso y sus propias opciones.

use std::net::TcpListener;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use super::BrainError;

/// Tiempo máximo para cargar el modelo al arrancar.
const START_TIMEOUT: Duration = Duration::from_secs(90);

#[derive(Clone)]
pub struct ServerConfig {
    pub exe: PathBuf,
    pub model: PathBuf,
    /// Opciones propias de este uso (contexto, embeddings…).
    pub args: Vec<String>,
    /// Usar la gráfica si llama.cpp encuentra una (Vulkan en Windows,
    /// Metal en Mac). Sin gráfica, sigue en el procesador.
    pub gpu: bool,
    /// Tras este tiempo sin peticiones, se cierra.
    pub unload_after: Duration,
}

struct Running {
    child: Child,
    port: u16,
}

pub struct LlamaServer {
    cfg: ServerConfig,
    running: tokio::sync::Mutex<Option<Running>>,
    last_used: Mutex<Instant>,
    pub http: reqwest::Client,
}

impl LlamaServer {
    pub fn new(cfg: ServerConfig) -> Self {
        Self {
            cfg,
            running: tokio::sync::Mutex::new(None),
            last_used: Mutex::new(Instant::now()),
            http: reqwest::Client::builder().no_proxy().build().expect("cliente HTTP local"),
        }
    }

    pub fn model_exists(&self) -> bool {
        self.cfg.model.exists()
    }

    pub fn touch(&self) {
        if let Ok(mut t) = self.last_used.lock() {
            *t = Instant::now();
        }
    }

    /// URL base de un llama-server vivo, arrancándolo si hace falta.
    pub async fn base(&self) -> Result<String, BrainError> {
        self.touch();
        let port = self.ensure_started().await?;
        Ok(format!("http://127.0.0.1:{port}"))
    }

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
        let mut cmd = Command::new(&self.cfg.exe);
        cmd.arg("-m")
            .arg(&self.cfg.model)
            .args(["--host", "127.0.0.1", "--port", &port.to_string(), "-np", "1"])
            .args(&self.cfg.args)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        if self.cfg.gpu {
            cmd.args(["-ngl", "99"]);
        } else {
            cmd.args(["-ngl", "0", "--device", "none"]);
        }
        if let Some(dir) = self.cfg.exe.parent() {
            cmd.current_dir(dir);
        }
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            cmd.creation_flags(CREATE_NO_WINDOW);
        }
        let mut child = cmd
            .spawn()
            .map_err(|e| BrainError::Engine(format!("no se pudo lanzar llama-server: {e}")))?;
        #[cfg(windows)]
        super::job::tie_to_app(&child);

        let health = format!("http://127.0.0.1:{port}/health");
        let deadline = Instant::now() + START_TIMEOUT;
        loop {
            if let Ok(Some(status)) = child.try_wait() {
                return Err(BrainError::Engine(format!("llama-server se cerró al arrancar ({status})")));
            }
            if let Ok(r) = self.http.get(&health).send().await {
                if r.status().is_success() {
                    break;
                }
            }
            if Instant::now() > deadline {
                let _ = child.kill();
                return Err(BrainError::Engine("llama-server tardó demasiado en cargar el modelo".into()));
            }
            tokio::time::sleep(Duration::from_millis(200)).await;
        }
        *guard = Some(Running { child, port });
        Ok(port)
    }

    /// Libera memoria si lleva un rato sin usarse. Se llama periódicamente.
    pub fn idle_tick(&self) {
        let idle = self.last_used.lock().map(|t| t.elapsed()).unwrap_or_default();
        if idle >= self.cfg.unload_after {
            self.stop();
        }
    }

    /// Cierra el proceso (si está respondiendo justo ahora, no lo toca).
    pub fn stop(&self) {
        if let Ok(mut guard) = self.running.try_lock() {
            if let Some(mut r) = guard.take() {
                let _ = r.child.kill();
                let _ = r.child.wait();
            }
        }
    }

    /// Memoria que usa llama-server ahora mismo (solo Windows, para la CI).
    #[cfg(test)]
    pub async fn ram_mb(&self) -> Option<u64> {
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

impl Drop for LlamaServer {
    fn drop(&mut self) {
        self.stop();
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
