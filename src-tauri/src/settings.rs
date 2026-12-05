//! Ajustes que Coma recuerda entre sesiones, en un JSON pequeño.

use std::path::PathBuf;

use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Manager};

#[derive(Serialize, Deserialize, Clone)]
pub struct Settings {
    /// Ya respondió a la bienvenida de la burbuja.
    #[serde(default)]
    pub onboarded: bool,
    /// Ya rellenó las tres preguntas del Hilo.
    #[serde(default)]
    pub welcomed: bool,
    /// Cómo se llama la persona.
    #[serde(default)]
    pub name: Option<String>,
    /// Hora a la que suele empezar el día (para los buenos días).
    #[serde(default = "default_day_start")]
    pub day_start: u8,
    /// Ordenar Descargas y capturas.
    #[serde(default = "yes")]
    pub organize: bool,
    /// Calendarios por su dirección iCal secreta (solo lectura).
    #[serde(default)]
    pub calendars: Vec<String>,
    /// Recetas de las que no quiere avisos.
    #[serde(default)]
    pub muted: Vec<String>,
    /// Usar solo el procesador aunque haya gráfica. Oculto: solo en el JSON.
    #[serde(default)]
    pub cpu_only: bool,
    /// Apps (ejecutable en minúsculas) que Coma no debe mirar, además de las
    /// que nunca mira (gestores de contraseñas, ventanas privadas).
    #[serde(default)]
    pub excluded_apps: Vec<String>,
    /// Buscar en internet cuando hace falta (solo sale la consulta).
    #[serde(default = "yes")]
    pub web: bool,
    /// Ciudad para el tiempo (buenos días y «¿va a llover?»).
    #[serde(default)]
    pub city: Option<String>,
    /// URL de un modelo distinto al de serie (opcional).
    #[serde(default)]
    pub model_url: Option<String>,
}

fn default_day_start() -> u8 {
    9
}

fn yes() -> bool {
    true
}

impl Default for Settings {
    fn default() -> Self {
        serde_json::from_str("{}").expect("ajustes por defecto")
    }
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_are_sensible_and_old_files_still_load() {
        let s = Settings::default();
        assert_eq!(s.day_start, 9);
        assert!(s.organize);
        assert!(s.web, "buscar en internet viene activado");
        // Un ajuste de versiones anteriores (con "model") se sigue leyendo.
        let old: Settings = serde_json::from_str(r#"{"onboarded":true,"model":"2b"}"#).unwrap();
        assert!(old.onboarded);
    }
}
