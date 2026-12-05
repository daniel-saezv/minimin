//! Descarga de los modelos en el primer arranque. Se puede reanudar si se
//! corta y se verifica con SHA-256.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use futures_util::StreamExt;
use sha2::{Digest, Sha256};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

use crate::hardware::Tier;

pub struct ModelSpec {
    /// Nombre corto que se guarda y se enseña en las tarjetas: "0.8B".
    pub id: &'static str,
    pub short: &'static str,
    pub file: &'static str,
    pub url: &'static str,
    /// SHA-256 esperado. Si es `None`, se usa el que publica Hugging Face.
    pub sha256: Option<&'static str>,
}

/// Qwen3.5 0.8B instruct, Q4_K_M (~530 MB, Apache-2.0). Rellena huecos.
pub const SMALL: ModelSpec = ModelSpec {
    id: "0.8b",
    short: "0.8B",
    file: "Qwen3.5-0.8B-Q4_K_M.gguf",
    url: "https://huggingface.co/unsloth/Qwen3.5-0.8B-GGUF/resolve/main/Qwen3.5-0.8B-Q4_K_M.gguf",
    sha256: None,
};

/// Qwen3.5 2B instruct, Q4_K_M (~1,3 GB, Apache-2.0). Redacta.
pub const MEDIUM: ModelSpec = ModelSpec {
    id: "2b",
    short: "2B",
    file: "Qwen3.5-2B-Q4_K_M.gguf",
    url: "https://huggingface.co/unsloth/Qwen3.5-2B-GGUF/resolve/main/Qwen3.5-2B-Q4_K_M.gguf",
    sha256: Some("aaf42c8b7c3cab2bf3d69c355048d4a0ee9973d48f16c731c0520ee914699223"),
};

/// Qwen3.5 4B instruct, Q4_K_M (~2,7 GB, Apache-2.0). Redacta en equipos con
/// gráfica de 6 GB o más.
pub const LARGE: ModelSpec = ModelSpec {
    id: "4b",
    short: "4B",
    file: "Qwen3.5-4B-Q4_K_M.gguf",
    url: "https://huggingface.co/unsloth/Qwen3.5-4B-GGUF/resolve/main/Qwen3.5-4B-Q4_K_M.gguf",
    sha256: None,
};

/// Granite Embedding 97M multilingüe r2 (IBM, Apache-2.0), Q8_0 (~115 MB).
/// No escribe: convierte textos en vectores para buscar por significado.
/// Fijado a un commit concreto del repositorio.
pub const EMBED: ModelSpec = ModelSpec {
    id: "embed",
    short: "buscador",
    file: "granite-embedding-97M-multilingual-r2-Q8_0.gguf",
    url: "https://huggingface.co/mykor/granite-embedding-97m-multilingual-r2-GGUF/resolve/45ce642d3fab2033d167ec09641a159010f7d9d9/granite-embedding-97M-multilingual-r2-Q8_0.gguf",
    sha256: None,
};

/// Los modelos de texto que Coma puede usar.
pub const TEXT_MODELS: [&ModelSpec; 2] = [&SMALL, &MEDIUM];

/// Qué modelo hace cada cosa en este equipo: (rellena huecos, redacta).
/// Con poca RAM, el pequeño hace de los dos.
pub fn plan(tier: Tier) -> (&'static ModelSpec, &'static ModelSpec) {
    match tier {
        Tier::Low => (&SMALL, &SMALL),
        Tier::Mid => (&SMALL, &MEDIUM),
        Tier::High => (&SMALL, &LARGE),
    }
}

/// Lo que hay que descargar, en orden: primero el pequeño, que da servicio antes.
pub fn needed(tier: Tier) -> Vec<&'static ModelSpec> {
    let (filler, writer) = plan(tier);
    let mut v = vec![filler];
    if writer.id != filler.id {
        v.push(writer);
    }
    // El buscador, el último: sin él se busca por palabras.
    v.push(&EMBED);
    v
}

#[derive(Clone, Copy, serde::Serialize)]
pub struct Progress {
    pub done: u64,
    pub total: u64,
}

impl Progress {
    pub fn percent(&self) -> u8 {
        if self.total == 0 {
            0
        } else {
            ((self.done * 100) / self.total).min(100) as u8
        }
    }
}

pub fn model_path(dir: &Path, spec: &ModelSpec) -> PathBuf {
    dir.join(spec.file)
}

/// El modelo está listo si existe el archivo y su marca de verificación.
pub fn is_ready(dir: &Path, spec: &ModelSpec) -> bool {
    model_path(dir, spec).exists() && dir.join(format!("{}.ok", spec.file)).exists()
}

pub async fn download(
    dir: &Path,
    spec: &ModelSpec,
    url_override: Option<&str>,
    mut on_progress: impl FnMut(Progress),
) -> Result<PathBuf, String> {
    let url = url_override.unwrap_or(spec.url);
    tokio::fs::create_dir_all(dir).await.map_err(|e| e.to_string())?;
    let final_path = model_path(dir, spec);
    let part = dir.join(format!("{}.part", spec.file));
    let marker = dir.join(format!("{}.ok", spec.file));
    if final_path.exists() && marker.exists() {
        return Ok(final_path);
    }

    let expected = match spec.sha256 {
        Some(h) => Some(h.to_ascii_lowercase()),
        None => published_sha256(url).await,
    };

    let client = reqwest::Client::builder()
        .connect_timeout(Duration::from_secs(20))
        .read_timeout(Duration::from_secs(60))
        .build()
        .map_err(|e| e.to_string())?;

    let mut attempt = 0;
    loop {
        attempt += 1;
        match fetch(&client, url, &part, &mut on_progress).await {
            Ok(()) => break,
            Err(e) if attempt < 6 => {
                eprintln!("descarga interrumpida ({e}); reintento {attempt}");
                tokio::time::sleep(Duration::from_secs(2u64.pow(attempt))).await;
            }
            Err(e) => return Err(e),
        }
    }

    if let Some(expected) = expected {
        let got = sha256_file(&part).await?;
        if got != expected {
            let _ = tokio::fs::remove_file(&part).await;
            return Err(format!("el modelo descargado no coincide (sha256 {got})"));
        }
    }
    tokio::fs::rename(&part, &final_path).await.map_err(|e| e.to_string())?;
    tokio::fs::write(&marker, b"").await.map_err(|e| e.to_string())?;
    Ok(final_path)
}

/// Descarga (o continúa) el archivo `.part`.
async fn fetch(
    client: &reqwest::Client,
    url: &str,
    part: &Path,
    on_progress: &mut impl FnMut(Progress),
) -> Result<(), String> {
    let have = tokio::fs::metadata(part).await.map(|m| m.len()).unwrap_or(0);
    let mut req = client.get(url);
    if have > 0 {
        req = req.header("range", format!("bytes={have}-"));
    }
    let resp = req.send().await.map_err(|e| e.to_string())?;
    let status = resp.status();
    if status == reqwest::StatusCode::RANGE_NOT_SATISFIABLE {
        // Ya lo teníamos entero.
        return Ok(());
    }
    if !status.is_success() {
        return Err(format!("el servidor respondió {status}"));
    }
    let resumed = status == reqwest::StatusCode::PARTIAL_CONTENT;
    let start = if resumed { have } else { 0 };
    let total = start + resp.content_length().unwrap_or(0);

    let mut file = tokio::fs::OpenOptions::new()
        .create(true)
        .write(true)
        .append(resumed)
        .truncate(!resumed)
        .open(part)
        .await
        .map_err(|e| e.to_string())?;

    let mut done = start;
    let mut last_report = Instant::now();
    on_progress(Progress { done, total });
    let mut stream = resp.bytes_stream();
    while let Some(chunk) = stream.next().await {
        let chunk = chunk.map_err(|e| e.to_string())?;
        file.write_all(&chunk).await.map_err(|e| e.to_string())?;
        done += chunk.len() as u64;
        // Avisar como mucho dos veces por segundo: no hace falta más.
        if last_report.elapsed() > Duration::from_millis(500) {
            last_report = Instant::now();
            on_progress(Progress { done, total });
        }
    }
    file.flush().await.map_err(|e| e.to_string())?;
    on_progress(Progress { done, total });
    if total > 0 && done < total {
        return Err("la descarga se cortó antes de acabar".into());
    }
    Ok(())
}

/// Hugging Face publica el SHA-256 de los archivos grandes en la cabecera
/// `X-Linked-Etag` de la redirección. La leemos sin seguir la redirección.
async fn published_sha256(url: &str) -> Option<String> {
    let client = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .connect_timeout(Duration::from_secs(20))
        .build()
        .ok()?;
    let resp = client.head(url).send().await.ok()?;
    let etag = resp.headers().get("x-linked-etag")?.to_str().ok()?;
    let etag = etag.trim_start_matches("W/").trim_matches('"').to_ascii_lowercase();
    (etag.len() == 64 && etag.chars().all(|c| c.is_ascii_hexdigit())).then_some(etag)
}

async fn sha256_file(path: &Path) -> Result<String, String> {
    let mut f = tokio::fs::File::open(path).await.map_err(|e| e.to_string())?;
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; 1 << 20];
    loop {
        let n = f.read(&mut buf).await.map_err(|e| e.to_string())?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(hasher
        .finalize()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Descarga real (algo más de 1 GB). La ejecuta la CI y deja el modelo en
    /// `MINIMIN_MODEL_DIR` para la prueba del cerebro.
    #[tokio::test]
    #[ignore]
    async fn downloads_and_verifies_the_default_model() {
        let dir = PathBuf::from(std::env::var("MINIMIN_MODEL_DIR").expect("MINIMIN_MODEL_DIR"));
        // El 4B no se descarga en la CI (2,7 GB): basta con ver que existe.
        for spec in [&SMALL, &LARGE, &EMBED, &crate::voz::EAR] {
            let sha = published_sha256(spec.url).await;
            println!("sha256 publicado {}: {:?}", spec.short, sha);
            assert!(sha.is_some(), "{} no está donde debería: {}", spec.short, spec.url);
        }
        for spec in TEXT_MODELS.into_iter().chain([&EMBED, &crate::voz::EAR]) {
            let t0 = Instant::now();
            let path = download(&dir, spec, None, |_| {}).await.expect("descarga");
            let size = std::fs::metadata(&path).unwrap().len();
            println!("modelo: {} ({:.0} MB) en {:.1}s", path.display(), size as f64 / 1e6, t0.elapsed().as_secs_f32());
            assert!(is_ready(&dir, spec));
        }
    }

    #[test]
    fn percent_is_bounded() {
        assert_eq!(Progress { done: 5, total: 0 }.percent(), 0);
        assert_eq!(Progress { done: 50, total: 200 }.percent(), 25);
        assert_eq!(Progress { done: 300, total: 200 }.percent(), 100);
    }
}
