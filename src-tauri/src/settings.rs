//! Ajustes que Coma recuerda entre sesiones, en un JSON pequeño.

use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Manager};

#[derive(Default, Serialize, Deserialize, Clone)]
pub struct Settings {
    /// Ya respondió a la bienvenida.
    #[serde(default)]
    pub onboarded: bool,
    /// Solo se descarga o reanuda el modelo después de aceptar.
    #[serde(default)]
    pub download_allowed: bool,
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
    /// Espejo opcional del mismo modelo verificado.
    #[serde(default)]
    pub model_url: Option<String>,
}

pub struct Store {
    path: PathBuf,
    current: Mutex<io::Result<Settings>>,
}

fn read(path: &Path) -> io::Result<Settings> {
    match std::fs::File::open(path) {
        Ok(file) => serde_json::from_reader(file).map_err(io::Error::other),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(Settings::default()),
        Err(e) => Err(e),
    }
}

impl Store {
    pub fn open(dir: PathBuf) -> Self {
        let path = dir.join("settings.json");
        let current = read(&path);
        if let Err(e) = &current {
            eprintln!("no se pudieron leer los ajustes: {e}");
        }
        Self { path, current: Mutex::new(current) }
    }

    fn write(&self, s: &Settings) -> io::Result<()> {
        let dir = self.path.parent().expect("carpeta de ajustes");
        std::fs::create_dir_all(dir)?;
        let mut tmp = tempfile::NamedTempFile::new_in(dir)?;
        serde_json::to_writer_pretty(&mut tmp, s)?;
        tmp.flush()?;
        tmp.as_file().sync_all()?;
        tmp.persist(&self.path)?;
        Ok(())
    }

    fn update(&self, edit: impl FnOnce(&mut Settings)) -> io::Result<()> {
        let mut current = self.current.lock().unwrap();
        let mut next = current.as_ref().map_err(|e| io::Error::other(e.to_string()))?.clone();
        edit(&mut next);
        self.write(&next)?;
        *current = Ok(next);
        Ok(())
    }

    pub fn restore(&self) -> io::Result<()> {
        let mut current = self.current.lock().unwrap();
        if current.is_ok() {
            return Ok(());
        }
        // Nunca borrar la única copia de las exclusiones anteriores.
        let mut backup = tempfile::Builder::new().prefix("settings-backup-").tempfile_in(self.path.parent().unwrap())?;
        io::copy(&mut std::fs::File::open(&self.path)?, &mut backup)?;
        backup.as_file().sync_all()?;
        backup.keep()?;
        let defaults = Settings::default();
        self.write(&defaults)?;
        *current = Ok(defaults);
        Ok(())
    }
}

pub fn load(app: &AppHandle) -> Option<Settings> {
    app.state::<Store>().current.lock().unwrap().as_ref().ok().cloned()
}

pub fn update(app: &AppHandle, edit: impl FnOnce(&mut Settings)) -> io::Result<()> {
    app.state::<Store>().update(edit)
}

pub fn report_error(app: &AppHandle, e: io::Error) {
    eprintln!("ajustes: {e}");
    crate::bubble::say(app, "No he podido guardar el cambio. Tus ajustes anteriores siguen en uso.");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn damaged_settings_are_not_replaced_by_an_update() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        std::fs::write(&path, "{").unwrap();
        let store = Store::open(dir.path().into());
        assert!(store.update(|s| s.cpu_only = true).is_err());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "{");
        store.restore().unwrap();
        store.update(|s| s.excluded_apps.push("example.exe".into())).unwrap();
        assert_eq!(read(&path).unwrap().excluded_apps, ["example.exe"]);
    }

    #[test]
    fn failed_write_keeps_last_saved_preferences() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(dir.path().into());
        store.update(|s| s.excluded_apps.push("example.exe".into())).unwrap();
        // Una carpeta en el destino impide el reemplazo, incluso como administrador.
        std::fs::remove_file(&store.path).unwrap();
        std::fs::create_dir(&store.path).unwrap();
        assert!(store.update(|s| s.excluded_apps.clear()).is_err());
        assert_eq!(store.current.lock().unwrap().as_ref().unwrap().excluded_apps, ["example.exe"]);
    }
}
