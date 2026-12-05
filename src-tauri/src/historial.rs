//! El historial de tus navegadores (Chrome, Edge, Brave, Opera, Vivaldi y
//! Firefox), solo para que Coma encuentre «aquella web de hipotecas». Se
//! lee una copia del archivo (el navegador lo tiene abierto) con el SQLite
//! que ya trae Windows (winsqlite3.dll): no suma nada al instalador. Lo
//! leído se queda en este equipo. Las ventanas de incógnito no dejan
//! historial, y un navegador marcado como privado no se lee.

use std::path::{Path, PathBuf};

#[derive(Clone, Debug)]
pub struct Visit {
    pub url: String,
    pub title: String,
    /// Unix, segundos.
    pub time: i64,
    pub browser: &'static str,
}

/// (nombre, ejecutable, carpeta de datos, es Firefox)
fn browsers() -> Vec<(&'static str, &'static str, PathBuf, bool)> {
    let mut out = Vec::new();
    let local = std::env::var_os("LOCALAPPDATA").map(PathBuf::from);
    let roaming = std::env::var_os("APPDATA").map(PathBuf::from);
    if let Some(l) = &local {
        out.push(("Chrome", "chrome.exe", l.join("Google/Chrome/User Data"), false));
        out.push(("Edge", "msedge.exe", l.join("Microsoft/Edge/User Data"), false));
        out.push(("Brave", "brave.exe", l.join("BraveSoftware/Brave-Browser/User Data"), false));
        out.push(("Vivaldi", "vivaldi.exe", l.join("Vivaldi/User Data"), false));
    }
    if let Some(r) = &roaming {
        out.push(("Opera", "opera.exe", r.join("Opera Software/Opera Stable"), false));
        out.push(("Firefox", "firefox.exe", r.join("Mozilla/Firefox/Profiles"), true));
    }
    out
}

/// Archivos de historial de cada perfil.
fn history_files(root: &Path, firefox: bool) -> Vec<PathBuf> {
    let mut out = Vec::new();
    if !firefox && root.join("History").is_file() {
        out.push(root.join("History"));
    }
    let Ok(rd) = std::fs::read_dir(root) else { return out };
    for e in rd.flatten() {
        let p = e.path();
        let f = if firefox { p.join("places.sqlite") } else { p.join("History") };
        if f.is_file() {
            out.push(f);
        }
    }
    out
}

fn worth_keeping(url: &str, title: &str) -> bool {
    (url.starts_with("https://") || url.starts_with("http://"))
        && !title.trim().is_empty()
        && !url.contains("localhost")
        && !url.contains("127.0.0.1")
        && !["token=", "code=", "password", "session"].iter().any(|k| url.contains(k))
}

/// Visitas desde `since` (unix), las más recientes primero, hasta `limit`.
pub fn read(since: i64, limit: usize, excluded: &[String]) -> Vec<Visit> {
    let mut all = Vec::new();
    for (name, exe, root, firefox) in browsers() {
        if excluded.iter().any(|x| x.eq_ignore_ascii_case(exe)) {
            continue;
        }
        for file in history_files(&root, firefox) {
            match read_one(&file, firefox, since, limit) {
                Ok(v) => all.extend(v.into_iter().map(|(url, title, time)| Visit { url, title, time, browser: name })),
                Err(e) => eprintln!("historial de {name}: {e}"),
            }
        }
    }
    all.retain(|v| worth_keeping(&v.url, &v.title));
    all.sort_by(|a, b| b.time.cmp(&a.time));
    // La misma web de varios navegadores o perfiles: una vez.
    let mut seen = std::collections::HashSet::new();
    all.retain(|v| seen.insert(v.url.clone()));
    all.truncate(limit);
    all
}

#[cfg(windows)]
fn read_one(file: &Path, firefox: bool, since: i64, limit: usize) -> Result<Vec<(String, String, i64)>, String> {
    // Copia a un temporal (con su -wal, para lo más reciente) y se lee ahí.
    let tmp = std::env::temp_dir().join(format!("coma-historial-{}", std::process::id()));
    std::fs::create_dir_all(&tmp).map_err(|e| e.to_string())?;
    let copy = tmp.join("h.sqlite");
    std::fs::copy(file, &copy).map_err(|e| e.to_string())?;
    let wal = PathBuf::from(format!("{}-wal", file.display()));
    let _ = std::fs::remove_file(tmp.join("h.sqlite-wal"));
    if wal.exists() {
        let _ = std::fs::copy(&wal, tmp.join("h.sqlite-wal"));
    }
    let sql = if firefox {
        // Microsegundos desde 1970.
        format!("SELECT url, title, last_visit_date / 1000000 FROM moz_places WHERE title IS NOT NULL AND last_visit_date > {} ORDER BY last_visit_date DESC LIMIT {limit}", since * 1_000_000)
    } else {
        // Microsegundos desde 1601.
        format!(
            "SELECT url, title, last_visit_time / 1000000 - 11644473600 FROM urls WHERE hidden = 0 AND last_visit_time > {} ORDER BY last_visit_time DESC LIMIT {limit}",
            (since + 11_644_473_600) * 1_000_000
        )
    };
    let rows = sqlite::query(&copy, &sql);
    let _ = std::fs::remove_dir_all(&tmp);
    rows
}

#[cfg(not(windows))]
fn read_one(_file: &Path, _firefox: bool, _since: i64, _limit: usize) -> Result<Vec<(String, String, i64)>, String> {
    Err("por ahora solo en Windows".into())
}

/// Lo mínimo de SQLite, cargando la DLL que trae Windows 10 y 11.
#[cfg(windows)]
mod sqlite {
    use std::ffi::{c_char, c_int, c_void, CStr, CString};
    use std::path::Path;

    use windows::core::{s, w};
    use windows::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};

    type Open = unsafe extern "system" fn(*const c_char, *mut *mut c_void, c_int, *const c_char) -> c_int;
    type Prepare = unsafe extern "system" fn(*mut c_void, *const c_char, c_int, *mut *mut c_void, *mut *const c_char) -> c_int;
    type Step = unsafe extern "system" fn(*mut c_void) -> c_int;
    type Text = unsafe extern "system" fn(*mut c_void, c_int) -> *const u8;
    type Int64 = unsafe extern "system" fn(*mut c_void, c_int) -> i64;
    type Finalize = unsafe extern "system" fn(*mut c_void) -> c_int;
    type Close = unsafe extern "system" fn(*mut c_void) -> c_int;

    const SQLITE_OPEN_READONLY: c_int = 0x1;
    const SQLITE_ROW: c_int = 100;

    pub fn query(db_path: &Path, sql: &str) -> Result<Vec<(String, String, i64)>, String> {
        unsafe {
            let lib = LoadLibraryW(w!("winsqlite3.dll")).map_err(|_| "este Windows no trae SQLite")?;
            macro_rules! f {
                ($name:expr, $t:ty) => {
                    std::mem::transmute::<_, $t>(GetProcAddress(lib, $name).ok_or("SQLite incompleto")?)
                };
            }
            let open: Open = f!(s!("sqlite3_open_v2"), Open);
            let prepare: Prepare = f!(s!("sqlite3_prepare_v2"), Prepare);
            let step: Step = f!(s!("sqlite3_step"), Step);
            let text: Text = f!(s!("sqlite3_column_text"), Text);
            let int64: Int64 = f!(s!("sqlite3_column_int64"), Int64);
            let finalize: Finalize = f!(s!("sqlite3_finalize"), Finalize);
            let close: Close = f!(s!("sqlite3_close"), Close);

            let path = CString::new(db_path.to_string_lossy().as_bytes()).map_err(|e| e.to_string())?;
            let mut db: *mut c_void = std::ptr::null_mut();
            if open(path.as_ptr(), &mut db, SQLITE_OPEN_READONLY, std::ptr::null()) != 0 {
                if !db.is_null() {
                    close(db);
                }
                return Err("no he podido abrir el historial".into());
            }
            let q = CString::new(sql).map_err(|e| e.to_string())?;
            let mut stmt: *mut c_void = std::ptr::null_mut();
            if prepare(db, q.as_ptr(), -1, &mut stmt, std::ptr::null_mut()) != 0 {
                close(db);
                return Err("el historial no tiene el formato esperado".into());
            }
            let col = |i: c_int| {
                let p = text(stmt, i);
                if p.is_null() { String::new() } else { CStr::from_ptr(p as *const c_char).to_string_lossy().into_owned() }
            };
            let mut out = Vec::new();
            while step(stmt) == SQLITE_ROW {
                out.push((col(0), col(1), int64(stmt, 2)));
            }
            finalize(stmt);
            close(db);
            Ok(out)
        }
    }

    #[cfg(test)]
    mod tests {
        /// Crea un historial falso con el propio SQLite de Windows no se
        /// puede (es de solo lectura aquí), así que se prueba que la DLL
        /// carga y responde a una consulta sin tablas.
        #[test]
        fn windows_has_sqlite() {
            let tmp = std::env::temp_dir().join("coma-vacio.sqlite");
            std::fs::write(&tmp, b"").unwrap();
            let r = super::query(&tmp, "SELECT 'hola', 'mundo', 42");
            assert_eq!(r.unwrap(), vec![("hola".to_string(), "mundo".to_string(), 42)]);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_only_real_webs() {
        assert!(worth_keeping("https://www.idealista.com/hipotecas", "Hipotecas fijas"));
        assert!(!worth_keeping("chrome://settings", "Ajustes"));
        assert!(!worth_keeping("http://localhost:3000", "Mi app"));
        assert!(!worth_keeping("https://x.com/login?token=abc", "Entrar"));
        assert!(!worth_keeping("https://x.com", ""));
    }
}
