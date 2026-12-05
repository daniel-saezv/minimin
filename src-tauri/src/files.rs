//! Operaciones con archivos que Coma hace por ti, siempre con vuelta atrás:
//! mover sin pisar nada, mandar a la Papelera y abrir con la app de siempre.

use std::path::{Path, PathBuf};

/// Quita de un nombre de archivo lo que Windows no admite.
pub fn safe_name(name: &str) -> String {
    let cleaned: String = name
        .chars()
        .map(|c| if matches!(c, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*') || c.is_control() { ' ' } else { c })
        .collect();
    let squeezed = cleaned.split_whitespace().collect::<Vec<_>>().join(" ");
    let trimmed = squeezed.trim_matches(|c: char| c == '.' || c == ' ');
    trimmed.chars().take(120).collect()
}

/// Una ruta libre en `dir` para `name`: si ya existe, añade « (2)», « (3)»…
pub fn free_path(dir: &Path, name: &str) -> PathBuf {
    let first = dir.join(name);
    if !first.exists() {
        return first;
    }
    let p = Path::new(name);
    let stem = p.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    let ext = p.extension().map(|e| format!(".{}", e.to_string_lossy())).unwrap_or_default();
    (2..)
        .map(|i| dir.join(format!("{stem} ({i}){ext}")))
        .find(|p| !p.exists())
        .expect("siempre hay un nombre libre")
}

/// Mueve `from` a `dir/name` sin pisar nada. Devuelve la ruta final.
pub fn move_to(from: &Path, dir: &Path, name: &str) -> Result<PathBuf, String> {
    std::fs::create_dir_all(dir).map_err(|e| format!("no he podido crear {}: {e}", dir.display()))?;
    let to = free_path(dir, name);
    move_file(from, &to)?;
    Ok(to)
}

/// Mueve un archivo; entre discos distintos, copia y borra.
pub fn move_file(from: &Path, to: &Path) -> Result<(), String> {
    if to.exists() {
        return Err(format!("ya existe {}", to.display()));
    }
    if let Some(dir) = to.parent() {
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    match std::fs::rename(from, to) {
        Ok(()) => Ok(()),
        Err(_) => {
            std::fs::copy(from, to).map_err(|e| format!("no he podido mover {}: {e}", from.display()))?;
            std::fs::remove_file(from).map_err(|e| e.to_string())
        }
    }
}

/// Manda archivos a la Papelera (se pueden recuperar desde allí).
#[cfg(windows)]
pub fn trash(paths: &[PathBuf]) -> Result<(), String> {
    use windows::Win32::UI::Shell::{SHFileOperationW, FOF_ALLOWUNDO, FOF_NOCONFIRMATION, FOF_NOERRORUI, FOF_SILENT, FO_DELETE, SHFILEOPSTRUCTW};
    if paths.is_empty() {
        return Ok(());
    }
    // Lista de rutas separadas por \0 y terminada en \0\0.
    let mut from: Vec<u16> = Vec::new();
    for p in paths {
        from.extend(p.as_os_str().encode_wide_compat());
        from.push(0);
    }
    from.push(0);
    let mut op = SHFILEOPSTRUCTW {
        wFunc: FO_DELETE,
        pFrom: windows::core::PCWSTR(from.as_ptr()),
        fFlags: (FOF_ALLOWUNDO | FOF_NOCONFIRMATION | FOF_NOERRORUI | FOF_SILENT).0 as u16,
        ..Default::default()
    };
    let rc = unsafe { SHFileOperationW(&mut op) };
    if rc != 0 || op.fAnyOperationsAborted.as_bool() {
        return Err("Windows no ha podido mandarlos a la Papelera".into());
    }
    Ok(())
}

#[cfg(not(windows))]
pub fn trash(_paths: &[PathBuf]) -> Result<(), String> {
    Err("la Papelera solo está disponible en Windows por ahora".into())
}

#[cfg(windows)]
trait EncodeWide {
    fn encode_wide_compat(&self) -> Vec<u16>;
}

#[cfg(windows)]
impl EncodeWide for std::ffi::OsStr {
    fn encode_wide_compat(&self) -> Vec<u16> {
        use std::os::windows::ffi::OsStrExt;
        self.encode_wide().collect()
    }
}

/// Abre un archivo, carpeta o web con la app que toque.
pub fn open(target: &str) -> Result<(), String> {
    #[cfg(windows)]
    {
        use windows::core::HSTRING;
        use windows::Win32::UI::Shell::ShellExecuteW;
        use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
        let r = unsafe { ShellExecuteW(None, &HSTRING::from("open"), &HSTRING::from(target), None, None, SW_SHOWNORMAL) };
        // ShellExecute devuelve un valor > 32 si todo fue bien.
        if r.0 as isize <= 32 {
            return Err(format!("no he podido abrir {target}"));
        }
        Ok(())
    }
    #[cfg(not(windows))]
    {
        let cmd = if cfg!(target_os = "macos") { "open" } else { "xdg-open" };
        std::process::Command::new(cmd).arg(target).spawn().map(|_| ()).map_err(|e| e.to_string())
    }
}

/// Abre el Explorador con el archivo seleccionado.
pub fn reveal(path: &Path) -> Result<(), String> {
    #[cfg(windows)]
    {
        std::process::Command::new("explorer.exe")
            .arg(format!("/select,{}", path.display()))
            .spawn()
            .map(|_| ())
            .map_err(|e| e.to_string())
    }
    #[cfg(not(windows))]
    {
        open(&path.parent().unwrap_or(path).to_string_lossy())
    }
}

/// Un archivo de datos de Coma (junto a coma.json).
pub fn data_file(app: &tauri::AppHandle, name: &str) -> Option<PathBuf> {
    use tauri::Manager;
    app.path().app_local_data_dir().ok().map(|d| d.join(name))
}

/// Lee un JSON de datos; si no está o no se entiende, el valor por defecto.
pub fn load_json<T: serde::de::DeserializeOwned + Default>(path: Option<&Path>) -> T {
    path.and_then(|p| std::fs::read_to_string(p).ok()).and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default()
}

/// Guarda un JSON de datos: primero en un temporal y luego lo cambia de
/// nombre, para no dejarlo a medias si se apaga el ordenador.
pub fn save_json<T: serde::Serialize>(path: Option<&Path>, value: &T) {
    let Some(p) = path else { return };
    if let Some(dir) = p.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let Ok(json) = serde_json::to_string(value) else { return };
    let tmp = p.with_extension("tmp");
    if std::fs::write(&tmp, json).is_ok() {
        let _ = std::fs::rename(&tmp, p);
    }
}

/// Segundos unix de la última modificación.
pub fn mtime(meta: &std::fs::Metadata) -> i64 {
    meta.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map(|d| d.as_secs() as i64).unwrap_or(0)
}

/// Codifica un texto para meterlo en una URL.
pub fn url_encode(s: &str) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => out.push(b as char),
            b' ' => out.push_str("%20"),
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

/// Tamaño legible: «3,2 GB», «540 MB».
pub fn human_size(bytes: u64) -> String {
    let gb = bytes as f64 / 1_073_741_824.0;
    if gb >= 1.0 {
        return format!("{:.1} GB", gb).replace('.', ",");
    }
    let mb = bytes as f64 / 1_048_576.0;
    if mb >= 1.0 {
        return format!("{:.0} MB", mb);
    }
    format!("{} KB", (bytes / 1024).max(1))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_are_made_safe() {
        assert_eq!(safe_name("2026-11 Iberdrola: 54,20 €?.pdf"), "2026-11 Iberdrola 54,20 € .pdf");
        assert_eq!(safe_name("  ..raro*nombre.. "), "raro nombre");
    }

    #[test]
    fn never_overwrites() {
        let dir = std::env::temp_dir().join(format!("coma-files-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("a.pdf"), b"1").unwrap();
        assert_eq!(free_path(&dir, "a.pdf"), dir.join("a (2).pdf"));
        let src = dir.join("src.pdf");
        std::fs::write(&src, b"2").unwrap();
        let to = move_to(&src, &dir.join("sub"), "a.pdf").unwrap();
        assert_eq!(to, dir.join("sub").join("a.pdf"));
        assert!(!src.exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn sizes_read_well() {
        assert_eq!(human_size(3_435_973_837), "3,2 GB");
        assert_eq!(human_size(540 * 1_048_576), "540 MB");
    }

    #[test]
    fn urls_are_encoded() {
        assert_eq!(url_encode("Calle del Pez 4"), "Calle%20del%20Pez%204");
        assert_eq!(url_encode("ñ"), "%C3%B1");
    }
}
