//! «Pregúntale a Coma»: una pregunta libre desde el Hilo, con lo copiado o
//! lo que se ve en pantalla si lo pides. La respuesta llega a su tarjeta y
//! se lee entera allí; la burbuja no hace de chat.

use std::sync::Mutex;
use std::time::{Duration, Instant};

use tauri::{AppHandle, Manager};

use super::{Outcome, Recipe};
use crate::brain::llm::Llm;
use crate::brain::{BoxFuture, BrainError, Turn, SYSTEM_PROMPT};
use crate::cards::{self, Action, Card};
use crate::coma::{pet_state, Coma};
use crate::context::{self, Extra};
use crate::sensors::ActiveApp;

pub struct Pregunta;

/// La conversación se olvida tras un rato sin preguntar.
const FORGET_AFTER: Duration = Duration::from_secs(10 * 60);
const MAX_TURNS: usize = 6;

struct History {
    turns: Vec<Turn>,
    extra: Extra,
    last: Option<Instant>,
}

static HISTORY: Mutex<History> = Mutex::new(History { turns: Vec::new(), extra: Extra { clipboard: None, screen: None }, last: None });

impl Recipe for Pregunta {
    fn id(&self) -> &'static str {
        "pregunta"
    }

    fn act<'a>(&'a self, app: &'a AppHandle, card: &'a Card, action: &'a str) -> BoxFuture<'a, Outcome> {
        Box::pin(async move {
            match action {
                "copy" => match super::portapapeles::copy(&card.body) {
                    Ok(()) => Outcome::Toast("Copiado".into()),
                    Err(e) => Outcome::Fail(e),
                },
                "speak" => match crate::voz::speak(&card.body) {
                    Ok(()) => Outcome::Keep,
                    Err(e) => Outcome::Fail(e),
                },
                // «Buscar en internet»: la misma tarjeta pasa a buscar.
                "web" => {
                    super::internet::search_on(app, card.id, &card.title).await;
                    Outcome::Keep
                }
                _ => Outcome::Close,
            }
        })
    }
}

/// Crea la tarjeta de la pregunta y va escribiendo la respuesta en ella.
pub async fn ask(app: AppHandle, question: String, fresh: Extra, active: Option<ActiveApp>) {
    // ¿Hace falta internet? Lo deciden reglas y el buscador de significado,
    // nunca el modelo. Si dudan, la tarjeta ofrece «Buscar en internet».
    let mut offer = false;
    if crate::settings::load(&app).web {
        pet_state(&app, "thinking");
        match super::internet::decide(&app, &question, &fresh).await {
            super::internet::Decision::Web(target) => return super::internet::ask(app, question, target).await,
            super::internet::Decision::Local { offer: o } => offer = o,
        }
    }
    let coma = app.state::<Coma>();
    // Sin cerebro todavía, lo que haya en internet es mejor que nada.
    if offer && coma.brains.writer().is_none() {
        let q = crate::web::decidir::query(&question);
        return super::internet::ask(app, question, super::internet::Target::Search(q)).await;
    }
    let Some(llm) = coma.brains.writer().cloned() else {
        let pct = coma.learning();
        cards::push(
            &app,
            Card {
                recipe: "pregunta".into(),
                source: "Tu pregunta".into(),
                brain: "reglas".into(),
                title: question,
                error: Some(match pct {
                    Some(p) => format!("Todavía estoy aprendiendo a escribir ({p}%). Lo de Descargas y lo copiado ya funciona."),
                    None => "Todavía no sé escribir: no he podido descargar mi cerebro. Lo vuelvo a intentar en un rato.".into(),
                }),
                actions: vec![Action::main("ok", "Vale")],
                quiet: true,
                ..Default::default()
            },
        );
        return;
    };

    let source = if fresh.screen.is_some() {
        "Tu pantalla"
    } else if fresh.clipboard.is_some() {
        "Lo que copiaste"
    } else {
        "Tu pregunta"
    };
    let Some(id) = cards::push(
        &app,
        Card {
            recipe: "pregunta".into(),
            source: source.into(),
            brain: llm.label.into(),
            title: question.clone(),
            busy: true,
            quiet: true,
            ..Default::default()
        },
    ) else {
        return;
    };

    let (turns, extra) = {
        let mut h = HISTORY.lock().unwrap();
        if h.last.is_some_and(|t| t.elapsed() > FORGET_AFTER) {
            h.turns.clear();
            h.extra = Extra::default();
        }
        if !fresh.is_empty() {
            h.extra = fresh;
        }
        h.turns.push(Turn::user(question.clone()));
        let skip = h.turns.len().saturating_sub(MAX_TURNS);
        h.turns.drain(..skip);
        (h.turns.clone(), h.extra.clone())
    };
    // El historial guarda la pregunta tal cual; el contexto solo va en la
    // última, para no repetir el mismo texto largo en cada turno.
    let mut msgs = vec![Turn::system(crate::memory::system_prompt(&app, SYSTEM_PROMPT))];
    msgs.extend(turns);
    if let Some(last) = msgs.last_mut() {
        last.content = context::compose(active.as_ref(), &extra, &question);
    }

    let result = stream_into(&app, id, &llm, &msgs).await;

    let mut h = HISTORY.lock().unwrap();
    h.last = Some(Instant::now());
    match result {
        Ok(answer) => {
            h.turns.push(Turn::assistant(answer.clone()));
            drop(h);
            cards::update_saved(&app, id, |c| {
                c.busy = false;
                c.body = answer;
                c.actions = vec![Action::main("ok", "Vale"), Action::other("copy", "Copiar"), Action::other("speak", "Leer en voz alta")];
                if offer {
                    c.actions.insert(1, Action::other("web", "Buscar en internet"));
                }
            });
        }
        Err(e) => {
            h.turns.pop();
            drop(h);
            eprintln!("cerebro: {e}");
            cards::update_saved(&app, id, |c| {
                c.busy = false;
                c.error = Some(match e {
                    BrainError::NotReady => "Todavía estoy aprendiendo a escribir.".into(),
                    BrainError::Engine(_) => "Uy, me he liado. ¿Me lo preguntas otra vez?".into(),
                });
                c.actions = vec![Action::main("ok", "Vale")];
            });
        }
    }
}

/// Va escribiendo la respuesta en la tarjeta según llega. Coma piensa
/// mientras espera y «habla» en cuanto llega el primer trozo.
pub async fn stream_into(app: &AppHandle, id: u64, llm: &Llm, msgs: &[Turn]) -> Result<String, BrainError> {
    pet_state(app, "thinking");
    let mut first = true;
    let tok_app = app.clone();
    let result = llm
        .stream(
            msgs,
            Box::new(move |t: &str| {
                let start = first;
                if first {
                    first = false;
                    pet_state(&tok_app, "talking");
                }
                let t = t.to_string();
                cards::update(&tok_app, id, |c| {
                    if start {
                        c.status = None;
                    }
                    c.body.push_str(&t);
                });
            }),
        )
        .await;
    pet_state(app, "idle");
    result
}

/// Apunta una pregunta y su respuesta en la conversación (para que «¿y
/// mañana?» tenga contexto), aunque la contestara otra receta.
pub fn remember(question: &str, answer: &str) {
    let mut h = HISTORY.lock().unwrap();
    if h.last.is_some_and(|t| t.elapsed() > FORGET_AFTER) {
        h.turns.clear();
        h.extra = Extra::default();
    }
    h.turns.push(Turn::user(question));
    h.turns.push(Turn::assistant(answer));
    let skip = h.turns.len().saturating_sub(MAX_TURNS);
    h.turns.drain(..skip);
    h.last = Some(Instant::now());
}
