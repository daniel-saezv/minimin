//! El buscador: un modelo pequeño de embeddings (Granite 97M) en su propio
//! llama-server, que convierte textos en vectores para buscar por
//! significado («contrato del piso» encuentra «arrendamiento.pdf»).

use serde_json::{json, Value};

use super::server::LlamaServer;
use super::BrainError;

pub struct Embedder {
    pub server: LlamaServer,
}

impl Embedder {
    pub fn ready(&self) -> bool {
        self.server.model_exists()
    }

    /// Un vector normalizado (largo 1) por texto, en el mismo orden.
    pub async fn embed(&self, texts: &[String]) -> Result<Vec<Vec<f32>>, BrainError> {
        if texts.is_empty() {
            return Ok(Vec::new());
        }
        let base = self.server.base().await?;
        let resp = self
            .server
            .http
            .post(format!("{base}/v1/embeddings"))
            .header("content-type", "application/json")
            .body(json!({ "input": texts }).to_string())
            .send()
            .await
            .map_err(|e| BrainError::Engine(e.to_string()))?;
        let status = resp.status();
        let raw = resp.text().await.map_err(|e| BrainError::Engine(e.to_string()))?;
        if !status.is_success() {
            return Err(BrainError::Engine(format!("llama-server respondió {status}: {raw}")));
        }
        self.server.touch();
        let v: Value = serde_json::from_str(&raw).map_err(|e| BrainError::Engine(e.to_string()))?;
        let mut rows: Vec<(usize, Vec<f32>)> = v["data"]
            .as_array()
            .ok_or_else(|| BrainError::Engine("respuesta sin vectores".into()))?
            .iter()
            .map(|d| {
                let i = d["index"].as_u64().unwrap_or(0) as usize;
                let e: Vec<f32> = d["embedding"].as_array().map(|a| a.iter().filter_map(|x| x.as_f64()).map(|x| x as f32).collect()).unwrap_or_default();
                (i, normalize(e))
            })
            .collect();
        rows.sort_by_key(|(i, _)| *i);
        if rows.len() != texts.len() {
            return Err(BrainError::Engine("faltan vectores".into()));
        }
        Ok(rows.into_iter().map(|(_, e)| e).collect())
    }
}

pub fn normalize(mut v: Vec<f32>) -> Vec<f32> {
    let n = v.iter().map(|x| x * x).sum::<f32>().sqrt();
    if n > 0.0 {
        v.iter_mut().for_each(|x| *x /= n);
    }
    v
}

/// Producto escalar de dos vectores normalizados = coseno.
pub fn cosine(a: &[f32], b: &[f32]) -> f32 {
    a.iter().zip(b).map(|(x, y)| x * y).sum()
}
