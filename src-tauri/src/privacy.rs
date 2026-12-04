//! Apps que Coma nunca mira: gestores de contraseñas, ventanas privadas del
//! navegador y las que la persona añada desde la bandeja. Con ellas activas,
//! Coma no ve su nombre ni su título y no ofrece «Mira mi pantalla».

use crate::sensors::ActiveApp;

const ALWAYS_PRIVATE: &[&str] = &[
    "1password.exe",
    "bitwarden.exe",
    "dashlane.exe",
    "enpass.exe",
    "keepass.exe",
    "keepassxc.exe",
    "lastpass.exe",
    "nordpass.exe",
    "proton pass.exe",
    "credentialuibroker.exe",
];

/// Marcas que ponen los navegadores en el título de una ventana privada.
const PRIVATE_TITLES: &[&str] = &[
    "inprivate",
    "incognito",
    "incógnito",
    "private browsing",
    "navegación privada",
    "ventana privada",
];

pub fn is_private(app: &ActiveApp, excluded: &[String]) -> bool {
    let process = app.process.to_lowercase();
    if ALWAYS_PRIVATE.contains(&process.as_str()) || excluded.iter().any(|e| e.eq_ignore_ascii_case(&process)) {
        return true;
    }
    let title = app.title.to_lowercase();
    PRIVATE_TITLES.iter().any(|m| title.contains(m))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn app(process: &str, title: &str) -> ActiveApp {
        ActiveApp { name: "x".into(), process: process.into(), title: title.into(), ..Default::default() }
    }

    #[test]
    fn password_managers_and_private_windows_are_private() {
        assert!(is_private(&app("KeePassXC.exe", "Base de datos"), &[]));
        assert!(is_private(&app("msedge.exe", "Nueva pestaña - [InPrivate] - Microsoft Edge"), &[]));
        assert!(is_private(&app("chrome.exe", "Google - Google Chrome (Incógnito)"), &[]));
        assert!(!is_private(&app("chrome.exe", "Google - Google Chrome"), &[]));
    }

    #[test]
    fn user_exclusions_ignore_case() {
        let excluded = vec!["WINWORD.EXE".to_string()];
        assert!(is_private(&app("winword.exe", "Informe"), &excluded));
    }
}
