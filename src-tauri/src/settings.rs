//! Ajustes que Coma recuerda entre sesiones, en un JSON pequeño.

use std::path::PathBuf;

use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Manager};

#[derive(Default, Serialize, Deserialize, Clone)]
pub struct Settings {
    /// Ya respondió a la bienvenida.
    #[serde(default)]
    pub onboarded: bool,
    /// Usar solo el procesador aunque haya gráfica (como un portátil básico).
    #[serde(default)]
    pub cpu_only: bool,
    /// Modelo elegido en la bandeja ("0.8b" o "2b"). Sin valor o "auto", según la RAM.
    #[serde(default)]
    pub model: Option<String>,
    /// Apps (ejecutable en minúsculas) que Coma no debe mirar, además de las
    /// que nunca mira (gestores de contraseñas, ventanas privadas).
    #[serde(default)]
    pub excluded_apps: Vec<String>,
    /// Opción avanzada: Coma no ve lo que haces (ni la app, ni la pantalla,
    /// ni lo copiado) y no toma la iniciativa; solo charla cuando le hablas.
    #[serde(default)]
    pub blind: bool,
    /// URL de un modelo distinto al de serie (opcional).
    #[serde(default)]
    pub model_url: Option<String>,
}

fn path(app: &AppHandle) -> Option<PathBuf> {
    app.path().app_config_dir().ok().map(|d| d.join("settings.json"))
}

pub fn load(app: &AppHandle) -> Settings {
    path(app)
        .and_then(|p| std::fs::read_to_string(p).ok())
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default()
}

pub fn save(app: &AppHandle, s: &Settings) {
    if let Some(p) = path(app) {
        if let Some(dir) = p.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        if let Ok(json) = serde_json::to_string_pretty(s) {
            let _ = std::fs::write(p, json);
        }
    }
}
