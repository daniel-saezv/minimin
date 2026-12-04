//! Descarga del modelo en el primer arranque. Es la única conexión de red
//! de la app. Se puede reanudar si se corta y se verifica con SHA-256.

use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use futures_util::StreamExt;
use sha2::{Digest, Sha256};
use tokio::io::AsyncWriteExt;

use crate::hardware::Tier;

pub struct ModelSpec {
    /// Nombre corto que se guarda en los ajustes.
    pub id: &'static str,
    /// Cómo se ve en el menú de la bandeja.
    pub label: &'static str,
    pub file: &'static str,
    pub url: &'static str,
    /// OID SHA-256 y tamaño del puntero LFS en la revisión de `url`.
    pub sha256: &'static str,
    pub bytes: u64,
}

/// Qwen3.5 0.8B instruct, Q4_K_M (~530 MB, Apache-2.0).
pub const SMALL: ModelSpec = ModelSpec {
    id: "0.8b",
    label: "Cerebro pequeño (0,8B · 0,5 GB)",
    file: "Qwen3.5-0.8B-Q4_K_M.gguf",
    url: "https://huggingface.co/unsloth/Qwen3.5-0.8B-GGUF/resolve/6ab461498e2023f6e3c1baea90a8f0fe38ab64d0/Qwen3.5-0.8B-Q4_K_M.gguf",
    sha256: "bd258782e35f7f458f8aced1adc053e6e92e89bc735ba3be89d38a06121dc517",
    bytes: 532_517_120,
};

/// Qwen3.5 2B instruct, Q4_K_M (~1,3 GB, Apache-2.0).
pub const MEDIUM: ModelSpec = ModelSpec {
    id: "2b",
    label: "Cerebro mediano (2B · 1,3 GB)",
    file: "Qwen3.5-2B-Q4_K_M.gguf",
    url: "https://huggingface.co/unsloth/Qwen3.5-2B-GGUF/resolve/1c466474d208da1a7c4b8cb87ebcdac78f160e34/Qwen3.5-2B-Q4_K_M.gguf",
    sha256: "aaf42c8b7c3cab2bf3d69c355048d4a0ee9973d48f16c731c0520ee914699223",
    bytes: 1_280_835_840,
};

/// Los modelos entre los que se puede elegir desde la bandeja. Por defecto
/// se elige solo según la RAM (ver `choose`).
pub const MODELS: [&ModelSpec; 2] = [&SMALL, &MEDIUM];
pub const DEFAULT_MODEL: &ModelSpec = &MEDIUM;

pub fn by_id(id: Option<&str>) -> &'static ModelSpec {
    MODELS
        .iter()
        .copied()
        .find(|m| Some(m.id) == id)
        .unwrap_or(DEFAULT_MODEL)
}

/// El cerebro que toca para este equipo.
pub fn for_tier(tier: Tier) -> &'static ModelSpec {
    match tier {
        Tier::Low => &SMALL,
        Tier::Mid => &MEDIUM,
    }
}

/// Lo elegido en la bandeja o, en automático (sin elección), según la RAM.
pub fn choose(setting: Option<&str>, tier: Tier) -> &'static ModelSpec {
    match setting {
        Some(id) if id != "auto" => by_id(Some(id)),
        _ => for_tier(tier),
    }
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

/// Verifica sin red, sin bloquear el hilo de la interfaz y sin confiar en `.ok`.
pub async fn verify_installed(dir: &Path, spec: &ModelSpec) -> Result<bool, String> {
    let marker = dir.join(format!("{}.ok", spec.file));
    if !verified(&model_path(dir, spec), spec).await? {
        remove_if_present(&marker).await?;
        return Ok(false);
    }
    if !tokio::fs::read(&marker)
        .await
        .is_ok_and(|s| s == spec.sha256.as_bytes())
    {
        tokio::fs::write(&marker, spec.sha256)
            .await
            .map_err(|e| e.to_string())?;
    }
    Ok(true)
}

pub async fn download(
    dir: &Path,
    spec: &ModelSpec,
    url_override: Option<&str>,
    mut on_progress: impl FnMut(Progress),
) -> Result<PathBuf, String> {
    let url = url_override.unwrap_or(spec.url);
    tokio::fs::create_dir_all(dir)
        .await
        .map_err(|e| e.to_string())?;
    let final_path = model_path(dir, spec);
    let part = dir.join(format!("{}.part", spec.file));
    let marker = dir.join(format!("{}.ok", spec.file));
    if verify_installed(dir, spec).await? {
        return Ok(final_path);
    }

    let client = reqwest::Client::builder()
        .connect_timeout(Duration::from_secs(20))
        .read_timeout(Duration::from_secs(60))
        .build()
        .map_err(|e| e.to_string())?;

    // Puede haberse interrumpido entre la última escritura y el rename.
    let mut attempt = 0;
    loop {
        attempt += 1;
        let mut have = match tokio::fs::metadata(&part).await {
            Ok(m) => m.len(),
            Err(e) if e.kind() == io::ErrorKind::NotFound => 0,
            Err(e) => return Err(e.to_string()),
        };
        if have >= spec.bytes {
            if verified(&part, spec).await? {
                break;
            }
            remove_if_present(&part).await?;
            have = 0;
        }
        match fetch(&client, url, &part, have, spec.bytes, &mut on_progress).await {
            Ok(Fetched::Complete { resumed }) => {
                if verified(&part, spec).await? {
                    break;
                }
                remove_if_present(&part).await?;
                if !resumed || attempt == 6 {
                    return Err("el modelo descargado no coincide (SHA-256)".into());
                }
            }
            Ok(Fetched::Restart) => {
                remove_if_present(&part).await?;
                if have == 0 || attempt == 6 {
                    return Err("el servidor devolvió un rango no válido".into());
                }
            }
            Err(e) if attempt < 6 => {
                eprintln!("descarga interrumpida ({e}); reintento {attempt}");
                tokio::time::sleep(Duration::from_secs(2u64.pow(attempt))).await;
            }
            Err(e) => return Err(e),
        }
    }
    tokio::fs::rename(&part, &final_path)
        .await
        .map_err(|e| e.to_string())?;
    tokio::fs::write(&marker, spec.sha256)
        .await
        .map_err(|e| e.to_string())?;
    Ok(final_path)
}

async fn remove_if_present(path: &Path) -> Result<(), String> {
    match tokio::fs::remove_file(path).await {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e.to_string()),
    }
}

enum Fetched {
    Complete { resumed: bool },
    Restart,
}

/// Descarga (o continúa) el archivo `.part`.
async fn fetch(
    client: &reqwest::Client,
    url: &str,
    part: &Path,
    have: u64,
    total: u64,
    on_progress: &mut impl FnMut(Progress),
) -> Result<Fetched, String> {
    let mut req = client.get(url);
    if have > 0 {
        req = req.header("range", format!("bytes={have}-"));
    }
    let resp = req.send().await.map_err(|e| e.to_string())?;
    let status = resp.status();
    if status == reqwest::StatusCode::RANGE_NOT_SATISFIABLE {
        return Ok(Fetched::Restart);
    }
    let resumed = status == reqwest::StatusCode::PARTIAL_CONTENT;
    if !resumed && status != reqwest::StatusCode::OK {
        return Err(format!("el servidor respondió {status}"));
    }
    let start = if resumed { have } else { 0 };
    if resumed {
        let expected = format!("bytes {start}-{}/{total}", total - 1);
        if have == 0
            || resp
                .headers()
                .get("content-range")
                .and_then(|v| v.to_str().ok())
                != Some(expected.as_str())
        {
            return Ok(Fetched::Restart);
        }
    }
    if resp
        .content_length()
        .is_some_and(|len| len != total - start)
    {
        if resumed {
            return Ok(Fetched::Restart);
        }
        return Err("el tamaño publicado no coincide con el del modelo".into());
    }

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
        if chunk.len() as u64 > total - done {
            return Err("la descarga supera el tamaño del modelo".into());
        }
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
    Ok(Fetched::Complete { resumed })
}

async fn verified(path: &Path, spec: &ModelSpec) -> Result<bool, String> {
    let (path, size, hash) = (path.to_owned(), spec.bytes, spec.sha256);
    tokio::task::spawn_blocking(move || matches_file(&path, size, hash))
        .await
        .map_err(|e| e.to_string())?
        .map_err(|e| e.to_string())
}

fn matches_file(path: &Path, size: u64, hash: &str) -> io::Result<bool> {
    let mut f = match std::fs::File::open(path) {
        Ok(f) => f,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(false),
        Err(e) => return Err(e),
    };
    if f.metadata()?.len() != size {
        return Ok(false);
    }
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; 1 << 20];
    loop {
        let n = f.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    let actual: String = hasher
        .finalize()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    Ok(actual == hash)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        fs,
        io::{BufRead, BufReader, Write},
        net::TcpListener,
        thread,
    };

    const FIXTURE: ModelSpec = ModelSpec {
        id: "test",
        label: "test",
        file: "test.gguf",
        url: "not-a-url",
        bytes: 3,
        sha256: "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad",
    };

    fn serve(replies: Vec<(bool, &'static str)>) -> (String, thread::JoinHandle<()>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/model", listener.local_addr().unwrap());
        let server = thread::spawn(move || {
            for (ranged, reply) in replies {
                let (mut client, _) = listener.accept().unwrap();
                let headers: Vec<_> = BufReader::new(&client)
                    .lines()
                    .map(Result::unwrap)
                    .take_while(|line| !line.is_empty())
                    .collect();
                assert_eq!(
                    headers
                        .iter()
                        .any(|h| h.eq_ignore_ascii_case("range: bytes=1-")),
                    ranged
                );
                write!(client, "HTTP/1.1 {reply}").unwrap();
            }
        });
        (url, server)
    }

    #[tokio::test]
    async fn legacy_marker_is_migrated_offline_only_after_hashing() {
        let dir = tempfile::tempdir().unwrap();
        let marker = dir.path().join("test.gguf.ok");
        let model = model_path(dir.path(), &FIXTURE);
        fs::write(&model, b"abc").unwrap();
        fs::write(&marker, b"").unwrap();
        assert_eq!(
            download(dir.path(), &FIXTURE, None, |_| {}).await.unwrap(),
            model
        );
        assert_eq!(fs::read_to_string(&marker).unwrap(), FIXTURE.sha256);
        fs::write(&model, b"xyz").unwrap();
        assert!(!verify_installed(dir.path(), &FIXTURE).await.unwrap());
        assert!(!marker.exists());
    }

    #[tokio::test]
    async fn complete_partial_is_promoted_offline() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("test.gguf.part"), b"abc").unwrap();
        download(dir.path(), &FIXTURE, None, |_| {}).await.unwrap();
        assert_eq!(fs::read(dir.path().join(FIXTURE.file)).unwrap(), b"abc");
    }

    #[tokio::test]
    async fn ranges_append_only_if_the_server_resumes() {
        for reply in [
            "206 Partial Content\r\nContent-Range: bytes 1-2/3\r\nContent-Length: 2\r\nConnection: close\r\n\r\nbc",
            "200 OK\r\nContent-Length: 3\r\nConnection: close\r\n\r\nabc",
        ] {
            let dir = tempfile::tempdir().unwrap();
            fs::write(dir.path().join("test.gguf.part"), b"a").unwrap();
            let (url, server) = serve(vec![(true, reply)]);
            download(dir.path(), &FIXTURE, Some(&url), |_| {})
                .await
                .unwrap();
            server.join().unwrap();
            assert_eq!(fs::read(dir.path().join(FIXTURE.file)).unwrap(), b"abc");
        }
    }

    #[tokio::test]
    async fn unusable_ranges_restart_with_a_full_request() {
        const FULL: &str = "200 OK\r\nContent-Length: 3\r\nConnection: close\r\n\r\nabc";
        for (prefix, first) in [
            (
                b'a',
                "416 Range Not Satisfiable\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
            ),
            (
                b'a',
                "206 Partial Content\r\nContent-Range: bytes 0-2/3\r\nContent-Length: 3\r\nConnection: close\r\n\r\nabc",
            ),
            (
                b'x',
                "206 Partial Content\r\nContent-Range: bytes 1-2/3\r\nContent-Length: 2\r\nConnection: close\r\n\r\nbc",
            ),
        ] {
            let dir = tempfile::tempdir().unwrap();
            fs::write(dir.path().join("test.gguf.part"), [prefix]).unwrap();
            let (url, server) = serve(vec![(true, first), (false, FULL)]);
            download(dir.path(), &FIXTURE, Some(&url), |_| {})
                .await
                .unwrap();
            server.join().unwrap();
            assert_eq!(fs::read(dir.path().join(FIXTURE.file)).unwrap(), b"abc");
        }
    }

    #[tokio::test]
    async fn mirror_cannot_bless_corrupt_bytes_or_legacy_marker() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join(FIXTURE.file), b"xyz").unwrap();
        fs::write(dir.path().join("test.gguf.ok"), b"").unwrap();
        let (url, server) = serve(vec![(
            false,
            "200 OK\r\nContent-Length: 3\r\nConnection: close\r\n\r\nxyz",
        )]);
        let err = download(dir.path(), &FIXTURE, Some(&url), |_| {})
            .await
            .unwrap_err();
        server.join().unwrap();
        assert!(err.contains("SHA-256"));
        assert!(!dir.path().join("test.gguf.ok").exists());
        assert!(!dir.path().join("test.gguf.part").exists());
    }

    /// Descarga real (algo más de 1 GB). La ejecuta la CI y deja el modelo en
    /// `MINIMIN_MODEL_DIR` para la prueba del cerebro.
    #[tokio::test]
    #[ignore]
    async fn downloads_and_verifies_the_default_model() {
        let dir = PathBuf::from(std::env::var("MINIMIN_MODEL_DIR").expect("MINIMIN_MODEL_DIR"));
        for spec in MODELS {
            let t0 = Instant::now();
            let path = download(&dir, spec, None, |_| {}).await.expect("descarga");
            let size = std::fs::metadata(&path).unwrap().len();
            println!(
                "modelo: {} ({:.0} MB) en {:.1}s",
                path.display(),
                size as f64 / 1e6,
                t0.elapsed().as_secs_f32()
            );
            assert_eq!(
                std::fs::read_to_string(dir.join(format!("{}.ok", spec.file))).unwrap(),
                spec.sha256
            );
        }
    }

    #[test]
    fn percent_is_bounded() {
        assert_eq!(Progress { done: 5, total: 0 }.percent(), 0);
        assert_eq!(
            Progress {
                done: 50,
                total: 200
            }
            .percent(),
            25
        );
        assert_eq!(
            Progress {
                done: 300,
                total: 200
            }
            .percent(),
            100
        );
    }
}
