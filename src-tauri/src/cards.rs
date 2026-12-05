//! Las tarjetas: todo lo que Coma te trae hecho. Cada tarjeta enseña el
//! resultado ya preparado y uno o dos botones; al pulsar, Coma lo hace y lo
//! apunta en «Lo que hice hoy», con su deshacer si se puede.
//!
//! La burbuja solo anuncia en una línea; las tarjetas viven en el Hilo y
//! se guardan en un JSON pequeño para no perderlas al reiniciar.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use serde_json::Value;
use tauri::{AppHandle, Emitter, Manager};

use crate::{bubble, hilo, recipes, settings, PET};

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Action {
    pub id: String,
    pub label: String,
    #[serde(default)]
    pub primary: bool,
}

impl Action {
    pub fn main(id: &str, label: impl Into<String>) -> Self {
        Self { id: id.into(), label: label.into(), primary: true }
    }
    pub fn other(id: &str, label: impl Into<String>) -> Self {
        Self { id: id.into(), label: label.into(), primary: false }
    }
    pub fn not_now() -> Self {
        Self::other("dismiss", "Ahora no")
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Card {
    #[serde(default)]
    pub id: u64,
    /// Receta que la hizo (y que sabe ejecutar sus botones).
    pub recipe: String,
    /// De dónde sale: "Descargas", "Lo que copiaste", "Calendario"…
    pub source: String,
    /// Quién la preparó: "reglas" (código, sin modelo), "0.8B", "2B"…
    pub brain: String,
    pub title: String,
    #[serde(default)]
    pub body: String,
    /// Detalle en líneas cortas (archivos, eventos…). Se enseñan todas.
    #[serde(default)]
    pub lines: Vec<String>,
    /// Acción al tocar cada línea (mismo orden que `lines`), si la hay.
    #[serde(default)]
    pub line_actions: Vec<String>,
    #[serde(default)]
    pub actions: Vec<Action>,
    #[serde(default)]
    pub created: i64,
    /// Coma está trabajando en ella (pensando o haciendo).
    #[serde(default)]
    pub busy: bool,
    /// Qué está haciendo mientras trabaja («Buscando en internet…»).
    #[serde(default)]
    pub status: Option<String>,
    /// Algo salió mal al hacerla; se enseña bajo el título.
    #[serde(default)]
    pub error: Option<String>,
    /// Para no repetir la misma tarjeta (p. ej. la ruta de un archivo).
    #[serde(default)]
    pub key: String,
    /// Datos propios de la receta para ejecutar los botones.
    #[serde(default)]
    pub data: Value,
    /// Se retira sola pasado este momento (unix, segundos).
    #[serde(default)]
    pub expires: Option<i64>,
    /// No anunciarla en la burbuja: solo sube el contador.
    #[serde(default)]
    pub quiet: bool,
    /// No puede esperar (un recordatorio, una reunión que empieza): se
    /// anuncia siempre, aunque se haya anunciado otra cosa hace poco.
    #[serde(default)]
    pub urgent: bool,
    /// Formulario propio (la bienvenida). El Hilo sabe pintarlo.
    #[serde(default)]
    pub form: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Entry {
    pub id: u64,
    pub time: i64,
    pub recipe: String,
    pub text: String,
    #[serde(default)]
    pub undo: Option<Value>,
    #[serde(default)]
    pub undone: bool,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Stat {
    pub shown: u32,
    pub done: u32,
    pub dismissed: u32,
    /// «Ahora no» seguidos: a la tercera, Coma deja de insistir.
    pub dismissed_in_a_row: u32,
}

#[derive(Default, Serialize, Deserialize)]
pub struct Store {
    pub cards: Vec<Card>,
    pub journal: Vec<Entry>,
    next_id: u64,
    pub stats: HashMap<String, Stat>,
    /// Claves ya vistas y cuándo: no se repite una tarjeta en una semana.
    seen: HashMap<String, i64>,
    #[serde(skip)]
    last_herald: Option<Instant>,
    #[serde(skip)]
    path: Option<PathBuf>,
}

pub struct Cards(pub Mutex<Store>);

/// Lo que el Hilo necesita para pintarse.
#[derive(Clone, Serialize)]
pub struct Snapshot {
    pub cards: Vec<Card>,
    pub journal: Vec<Entry>,
}

const KEEP_SEEN: i64 = 7 * 24 * 3600;
const AUTO_MUTE_AFTER: u32 = 3;
/// Como mucho un anuncio en la burbuja cada tanto; el resto, contador.
const HERALD_EVERY: Duration = Duration::from_secs(3 * 60);

pub fn now() -> i64 {
    chrono::Local::now().timestamp()
}

fn today_start() -> i64 {
    let n = chrono::Local::now();
    n.timestamp() - i64::from(chrono::Timelike::num_seconds_from_midnight(&n))
}

impl Store {
    pub fn load(path: PathBuf) -> Self {
        let mut s: Store = std::fs::read_to_string(&path)
            .ok()
            .and_then(|t| serde_json::from_str(&t).ok())
            .unwrap_or_default();
        s.path = Some(path);
        // Al arrancar nada está a medias: lo que se quedó pensando, se suelta.
        for c in &mut s.cards {
            c.busy = false;
        }
        s.prune();
        s
    }

    fn save(&self) {
        let Some(p) = &self.path else { return };
        if let Some(dir) = p.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        if let Ok(json) = serde_json::to_string(self) {
            let tmp = p.with_extension("tmp");
            if std::fs::write(&tmp, json).is_ok() {
                let _ = std::fs::rename(tmp, p);
            }
        }
    }

    /// Quita lo caducado: tarjetas vencidas, diario de más de una semana.
    fn prune(&mut self) {
        let t = now();
        self.cards.retain(|c| c.expires.is_none_or(|e| e > t));
        self.journal.retain(|e| t - e.time < KEEP_SEEN);
        self.seen.retain(|_, v| t - *v < KEEP_SEEN);
    }

    pub fn snapshot(&self) -> Snapshot {
        let start = today_start();
        let mut cards = self.cards.clone();
        // Lo más nuevo arriba.
        cards.sort_by(|a, b| b.created.cmp(&a.created));
        Snapshot { cards, journal: self.journal.iter().filter(|e| e.time >= start).rev().cloned().collect() }
    }

    pub fn pending(&self) -> usize {
        self.cards.iter().filter(|c| c.form.is_none()).count()
    }

    pub fn find(&self, id: u64) -> Option<Card> {
        self.cards.iter().find(|c| c.id == id).cloned()
    }

    /// Ya hay o hubo una tarjeta con esta clave hace poco.
    pub fn seen(&self, key: &str) -> bool {
        !key.is_empty() && (self.seen.contains_key(key) || self.cards.iter().any(|c| c.key == key))
    }

    fn insert(&mut self, mut card: Card) -> u64 {
        self.next_id += 1;
        card.id = self.next_id;
        if card.created == 0 {
            card.created = now();
        }
        if !card.key.is_empty() {
            self.seen.insert(card.key.clone(), card.created);
        }
        self.stats.entry(card.recipe.clone()).or_default().shown += 1;
        let id = card.id;
        self.cards.push(card);
        id
    }

    fn journal_add(&mut self, recipe: &str, text: String, undo: Option<Value>) {
        self.next_id += 1;
        self.journal.push(Entry { id: self.next_id, time: now(), recipe: recipe.into(), text, undo, undone: false });
    }
}

// ---------------------------------------------------------------------------
// API para las recetas

fn emit(app: &AppHandle, store: &Store) {
    let _ = app.emit_to(hilo::HILO, "hilo://state", store.snapshot());
    let _ = app.emit_to(PET, "coma://badge", store.pending());
}

/// Vuelve a pintar el Hilo y el contador.
pub fn refresh(app: &AppHandle) {
    let cards = app.state::<Cards>();
    let s = cards.0.lock().unwrap();
    emit(app, &s);
}

pub fn snapshot(app: &AppHandle) -> Snapshot {
    app.state::<Cards>().0.lock().unwrap().snapshot()
}

pub fn seen(app: &AppHandle, key: &str) -> bool {
    app.state::<Cards>().0.lock().unwrap().seen(key)
}

/// Añade una tarjeta. Devuelve su id, o `None` si estaba repetida o su
/// receta está silenciada.
pub fn push(app: &AppHandle, card: Card) -> Option<u64> {
    if settings::load(app).muted.iter().any(|m| *m == card.recipe) {
        return None;
    }
    let (id, herald) = {
        let cards = app.state::<Cards>();
        let mut s = cards.0.lock().unwrap();
        if s.seen(&card.key) {
            return None;
        }
        let quiet = card.quiet;
        let urgent = card.urgent;
        let title = card.title.clone();
        let id = s.insert(card);
        s.save();
        emit(app, &s);
        let due = s.last_herald.is_none_or(|t| t.elapsed() >= HERALD_EVERY);
        let herald = (!quiet && (due || urgent)).then(|| {
            s.last_herald = Some(Instant::now());
            let n = s.pending();
            if n <= 1 || urgent { title } else { format!("Te he dejado {n} cosas listas") }
        });
        (id, herald.map(|h| (h, urgent)))
    };
    crate::coma::pet_state(app, "ready");
    match herald {
        Some((text, true)) => bubble::herald_urgent(app, text),
        Some((text, false)) => bubble::herald(app, text),
        None => {}
    }
    Some(id)
}

/// Cambia una tarjeta (texto que llega, botones nuevos…).
pub fn update(app: &AppHandle, id: u64, f: impl FnOnce(&mut Card)) {
    let cards = app.state::<Cards>();
    let mut s = cards.0.lock().unwrap();
    if let Some(c) = s.cards.iter_mut().find(|c| c.id == id) {
        f(c);
        let c = c.clone();
        let _ = app.emit_to(hilo::HILO, "hilo://card", c);
    }
}

/// Como `update`, y además se guarda y repinta todo.
pub fn update_saved(app: &AppHandle, id: u64, f: impl FnOnce(&mut Card)) {
    let cards = app.state::<Cards>();
    let mut s = cards.0.lock().unwrap();
    if let Some(c) = s.cards.iter_mut().find(|c| c.id == id) {
        f(c);
    }
    s.save();
    emit(app, &s);
}

/// Hecha: se quita y, si hay nota, se apunta en «Lo que hice hoy».
pub fn finish(app: &AppHandle, id: u64, note: Option<String>, undo: Option<Value>) {
    let cards = app.state::<Cards>();
    let mut s = cards.0.lock().unwrap();
    let Some(pos) = s.cards.iter().position(|c| c.id == id) else { return };
    let card = s.cards.remove(pos);
    let st = s.stats.entry(card.recipe.clone()).or_default();
    st.done += 1;
    st.dismissed_in_a_row = 0;
    if let Some(text) = note {
        s.journal_add(&card.recipe, text, undo);
    }
    s.save();
    emit(app, &s);
}

/// Una nota en el diario sin tarjeta (recordatorio cumplido, etc.).
pub fn note(app: &AppHandle, recipe: &str, text: String, undo: Option<Value>) {
    let cards = app.state::<Cards>();
    let mut s = cards.0.lock().unwrap();
    s.journal_add(recipe, text, undo);
    s.save();
    emit(app, &s);
}

/// «Ahora no». A la tercera seguida de la misma receta, Coma deja de avisar
/// de eso y lo dice (se puede reactivar desde la bandeja).
pub fn dismiss(app: &AppHandle, id: u64) {
    let mute = {
        let cards = app.state::<Cards>();
        let mut s = cards.0.lock().unwrap();
        let Some(pos) = s.cards.iter().position(|c| c.id == id) else { return };
        let card = s.cards.remove(pos);
        let st = s.stats.entry(card.recipe.clone()).or_default();
        st.dismissed += 1;
        st.dismissed_in_a_row += 1;
        let mute = st.dismissed_in_a_row >= AUTO_MUTE_AFTER;
        if mute {
            st.dismissed_in_a_row = 0;
        }
        let label = recipes::get(&card.recipe).and_then(|r| r.label());
        let mute = mute.then_some(label).flatten().map(|l| (card.recipe.clone(), l));
        if let Some((recipe, label)) = &mute {
            s.journal_add(recipe, format!("Dejo de avisarte de {}. Lo puedes reactivar en la bandeja, en Avisos.", label.to_lowercase()), None);
        }
        s.save();
        emit(app, &s);
        mute
    };
    if let Some((recipe, _)) = mute {
        let mut st = settings::load(app);
        if !st.muted.contains(&recipe) {
            st.muted.push(recipe);
            settings::save(app, &st);
            crate::tray::refresh_muted(app);
        }
    }
}

/// Quita sin contar como «Ahora no» (p. ej. la tarjeta ya no vale).
pub fn remove(app: &AppHandle, id: u64) {
    let cards = app.state::<Cards>();
    let mut s = cards.0.lock().unwrap();
    s.cards.retain(|c| c.id != id);
    s.save();
    emit(app, &s);
}

/// Quita las tarjetas de una receta que cumplan una condición.
pub fn remove_where(app: &AppHandle, f: impl Fn(&Card) -> bool) {
    let cards = app.state::<Cards>();
    let mut s = cards.0.lock().unwrap();
    let before = s.cards.len();
    s.cards.retain(|c| !f(c));
    if s.cards.len() != before {
        s.save();
        emit(app, &s);
    }
}

/// Retira lo caducado. Se llama de vez en cuando.
pub fn tick(app: &AppHandle) {
    let cards = app.state::<Cards>();
    let mut s = cards.0.lock().unwrap();
    let before = (s.cards.len(), s.journal.len());
    s.prune();
    if before != (s.cards.len(), s.journal.len()) {
        s.save();
        emit(app, &s);
    }
}

pub fn stats(app: &AppHandle) -> HashMap<String, Stat> {
    app.state::<Cards>().0.lock().unwrap().stats.clone()
}

/// Deshace una línea de «Lo que hice hoy».
pub fn undo(app: &AppHandle, entry_id: u64) -> Result<(), String> {
    let entry = {
        let cards = app.state::<Cards>();
        let s = cards.0.lock().unwrap();
        s.journal.iter().find(|e| e.id == entry_id && !e.undone).cloned()
    };
    let entry = entry.ok_or("Eso ya no se puede deshacer.")?;
    let data = entry.undo.clone().ok_or("Eso no se puede deshacer.")?;
    let recipe = recipes::get(&entry.recipe).ok_or("Eso no se puede deshacer.")?;
    recipe.undo(app, &data)?;
    let cards = app.state::<Cards>();
    let mut s = cards.0.lock().unwrap();
    if let Some(e) = s.journal.iter_mut().find(|e| e.id == entry_id) {
        e.undone = true;
    }
    s.save();
    emit(app, &s);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn card(key: &str) -> Card {
        Card { recipe: "x".into(), title: "t".into(), key: key.into(), ..Default::default() }
    }

    #[test]
    fn keys_are_not_repeated() {
        let mut s = Store::default();
        s.insert(card("a"));
        assert!(s.seen("a"));
        assert!(!s.seen("b"));
        // Sin clave nunca cuenta como repetida.
        assert!(!s.seen(""));
    }

    #[test]
    fn expired_cards_go_away() {
        let mut s = Store::default();
        let mut c = card("");
        c.expires = Some(now() - 1);
        s.insert(c);
        s.insert(card(""));
        s.prune();
        assert_eq!(s.cards.len(), 1);
    }

    #[test]
    fn snapshot_shows_newest_first_and_only_today_in_journal() {
        let mut s = Store::default();
        let mut old = card("");
        old.created = 10;
        s.insert(old);
        s.insert(card(""));
        s.journal_add("x", "hoy".into(), None);
        s.journal.push(Entry { id: 99, time: 5, recipe: "x".into(), text: "antiguo".into(), undo: None, undone: false });
        let snap = s.snapshot();
        assert!(snap.cards[0].created > snap.cards[1].created);
        assert_eq!(snap.journal.len(), 1);
        assert_eq!(snap.journal[0].text, "hoy");
    }
}
