//! Un modelo de texto servido por llama.cpp. Dos usos:
//! - `stream`: redactar (respuestas, resúmenes del día), con el texto a trozos.
//! - `json`: rellenar huecos con una salida que cumple un esquema JSON. La
//!   gramática la impone llama.cpp, así que el modelo no puede salirse del
//!   formato aunque sea pequeño.

use futures_util::StreamExt;
use serde_json::{json, Value};

use super::server::LlamaServer;
use super::sse::{SseParser, ThinkFilter};
use super::{BrainError, TokenSink, Turn};

pub struct Llm {
    /// "0.8B", "2B"… Se enseña en cada tarjeta: qué cerebro la hizo.
    pub label: &'static str,
    pub server: LlamaServer,
}

impl Llm {
    pub fn new(label: &'static str, server: LlamaServer) -> Self {
        Self { label, server }
    }

    pub fn ready(&self) -> bool {
        self.server.model_exists()
    }

    fn messages(turns: &[Turn]) -> Vec<Value> {
        turns.iter().map(|t| json!({ "role": t.role.as_str(), "content": t.content })).collect()
    }

    async fn post(&self, body: Value) -> Result<reqwest::Response, BrainError> {
        let base = self.server.base().await?;
        let resp = self
            .server
            .http
            .post(format!("{base}/v1/chat/completions"))
            .header("content-type", "application/json")
            .body(body.to_string())
            .send()
            .await
            .map_err(|e| BrainError::Engine(e.to_string()))?;
        if !resp.status().is_success() {
            let status = resp.status();
            let text = resp.text().await.unwrap_or_default();
            return Err(BrainError::Engine(format!("llama-server respondió {status}: {text}")));
        }
        Ok(resp)
    }

    /// Redacta y va entregando el texto a trozos. Devuelve el texto entero.
    /// Sin tope de longitud: la brevedad la da la tarea, no un recorte.
    pub async fn stream(&self, turns: &[Turn], mut on_token: TokenSink<'_>) -> Result<String, BrainError> {
        // Muestreo recomendado por Qwen para Qwen3.5 sin razonamiento.
        let body = json!({
            "messages": Self::messages(turns),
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
        let resp = self.post(body).await?;
        let mut parser = SseParser::default();
        let mut think = ThinkFilter::default();
        let mut all = String::new();
        let mut stream = resp.bytes_stream();
        while let Some(chunk) = stream.next().await {
            let chunk = chunk.map_err(|e| BrainError::Engine(e.to_string()))?;
            for piece in parser.push(&String::from_utf8_lossy(&chunk)) {
                let mut text = think.push(&piece);
                if all.is_empty() {
                    // Sin espacios ni saltos de línea al principio.
                    text = text.trim_start().to_string();
                }
                if !text.is_empty() {
                    all.push_str(&text);
                    on_token(&text);
                }
            }
            if parser.done {
                break;
            }
        }
        self.server.touch();
        Ok(all.trim_end().to_string())
    }

    /// Lo mismo que `stream`, sin ir enseñando el texto.
    pub async fn write(&self, turns: &[Turn]) -> Result<String, BrainError> {
        self.stream(turns, Box::new(|_| {})).await
    }

    /// Rellena un esquema JSON. Muestreo determinista: misma entrada, misma salida.
    pub async fn json(&self, turns: &[Turn], schema: &Value) -> Result<Value, BrainError> {
        let body = json!({
            "messages": Self::messages(turns),
            "stream": false,
            "temperature": 0.0,
            "top_k": 1,
            "cache_prompt": true,
            "response_format": { "type": "json_schema", "json_schema": { "schema": schema } },
            "chat_template_kwargs": { "enable_thinking": false },
        });
        let resp = self.post(body).await?;
        let raw = resp.text().await.map_err(|e| BrainError::Engine(e.to_string()))?;
        let v: Value = serde_json::from_str(&raw).map_err(|e| BrainError::Engine(e.to_string()))?;
        self.server.touch();
        let text = v["choices"][0]["message"]["content"].as_str().unwrap_or_default();
        serde_json::from_str(text).map_err(|e| BrainError::Engine(format!("JSON inválido del modelo ({e}): {text}")))
    }
}
