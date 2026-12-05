//! «Coma busca en internet». No es una receta que avise: atiende las
//! preguntas que lo necesitan (según `web::decidir`), lo que pides con
//! «busca en internet…», una dirección que pegas y el tiempo.
//!
//! La tarjeta enseña la respuesta y, debajo, las fuentes numeradas: tocar
//! una la abre en el navegador.

use serde_json::json;
use tauri::{AppHandle, Manager};

use super::{pregunta, Outcome, Recipe};
use crate::brain::{BoxFuture, Turn, SYSTEM_PROMPT};
use crate::cards::{self, Action, Card};
use crate::coma::Coma;
use crate::context::Extra;
use crate::text::{clip, words};
use crate::web::{self, buscador, decidir, decidir::Need, tiempo};
use crate::{files, settings};

pub struct Internet;

pub const ID: &str = "internet";

impl Recipe for Internet {
    fn id(&self) -> &'static str {
        ID
    }

    fn act<'a>(&'a self, _app: &'a AppHandle, card: &'a Card, action: &'a str) -> BoxFuture<'a, Outcome> {
        Box::pin(async move {
            if let Some(i) = action.strip_prefix("open:").and_then(|i| i.parse::<usize>().ok()) {
                let url = card.data["urls"].get(i).and_then(|u| u.as_str()).unwrap_or_default();
                return match files::open(url) {
                    Ok(()) => Outcome::Keep,
                    Err(e) => Outcome::Fail(e),
                };
            }
            match action {
                "copy" => match super::portapapeles::copy(&card.body) {
                    Ok(()) => Outcome::Toast("Copiado".into()),
                    Err(e) => Outcome::Fail(e),
                },
                "speak" => match crate::voz::speak(&card.body) {
                    Ok(()) => Outcome::Keep,
                    Err(e) => Outcome::Fail(e),
                },
                _ => Outcome::Close,
            }
        })
    }
}

/// Qué leer: lo que salga al buscar, o una página concreta.
#[derive(Debug, Clone, PartialEq)]
pub enum Target {
    Search(String),
    Url(String),
}

/// Qué hacer con una pregunta del Hilo.
#[derive(Debug, Clone, PartialEq)]
pub enum Decision {
    Web(Target),
    /// Contestar con lo que sabe; `offer`: con el botón «Buscar en internet».
    Local { offer: bool },
}

/// Preguntas sobre lo copiado que piden mirarlo fuera.
const ABOUT_IT: &[&str] = &["que es", "quien es", "que significa", "busca", "buscalo", "de que va", "que dice", "resume", "resumelo", "resumeme", "resumemelo"];

/// Decide con reglas y, si dudan, con el buscador de significado.
pub async fn decide(app: &AppHandle, question: &str, extra: &Extra) -> Decision {
    if let Some(url) = decidir::url_in(question) {
        return Decision::Web(Target::Url(url));
    }
    let f = format!(" {} ", words(question).join(" "));
    if let Some(clip) = &extra.clipboard {
        // Una dirección copiada y «¿de qué va?», o un nombre suelto y «¿qué es esto?».
        let asks = ABOUT_IT.iter().any(|a| f.contains(&format!(" {a} ")));
        if asks {
            if let Some(url) = decidir::url_in(clip).filter(|_| words(clip).len() <= 12) {
                return Decision::Web(Target::Url(url));
            }
            let n = words(clip).len();
            if (1..=8).contains(&n) && !clip.contains('\n') && clip.chars().count() <= 80 {
                return Decision::Web(Target::Search(clip.trim().to_string()));
            }
        }
        return Decision::Local { offer: false };
    }
    if extra.screen.is_some() {
        return Decision::Local { offer: false };
    }
    match decidir::rules(question) {
        Need::Web => Decision::Web(Target::Search(decidir::query(question))),
        Need::Local => Decision::Local { offer: false },
        Need::Unsure => match meaning(app, question).await {
            Some(Need::Web) => Decision::Web(Target::Search(decidir::query(question))),
            _ => Decision::Local { offer: true },
        },
    }
}

/// Los ejemplos ya convertidos en vectores (se hace una vez por sesión).
static EXAMPLES: tokio::sync::OnceCell<(Vec<Vec<f32>>, Vec<Vec<f32>>)> = tokio::sync::OnceCell::const_new();

async fn meaning(app: &AppHandle, question: &str) -> Option<Need> {
    let emb = app.state::<Coma>().brains.embedder().cloned()?;
    let all = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
    let (web, local) = EXAMPLES
        .get_or_try_init(|| async {
            let w = emb.embed(&all(decidir::WEB_EXAMPLES)).await?;
            let l = emb.embed(&all(decidir::LOCAL_EXAMPLES)).await?;
            Ok::<_, crate::brain::BrainError>((w, l))
        })
        .await
        .ok()?;
    let q = emb.embed(&[question.to_string()]).await.ok()?.pop()?;
    let m = decidir::margin(&q, web, local);
    Some(decidir::classify(m))
}

/// Nueva tarjeta para una pregunta que va a internet.
pub async fn ask(app: AppHandle, question: String, target: Target) {
    let Some(id) = cards::push(
        &app,
        Card {
            recipe: ID.into(),
            source: "Internet".into(),
            brain: "reglas".into(),
            title: question.clone(),
            busy: true,
            quiet: true,
            ..Default::default()
        },
    ) else {
        return;
    };
    run(&app, id, &question, target).await;
}

/// Convierte una tarjeta (una respuesta de memoria, una búsqueda en tus
/// archivos sin resultados) en una búsqueda en internet.
pub async fn search_on(app: &AppHandle, id: u64, question: &str) {
    cards::update(app, id, |c| {
        c.recipe = ID.into();
        c.source = "Internet".into();
        c.body.clear();
        c.lines.clear();
        c.line_actions.clear();
        c.actions.clear();
        c.error = None;
        c.busy = true;
    });
    run(app, id, question, Target::Search(decidir::query(question))).await;
}

fn status(app: &AppHandle, id: u64, text: impl Into<String>) {
    let text = text.into();
    cards::update(app, id, |c| c.status = Some(text));
}

/// Busca (o lee la página), elige y escribe la respuesta en la tarjeta.
async fn run(app: &AppHandle, id: u64, question: &str, target: Target) {
    let client = buscador::client();
    let emb = app.state::<Coma>().brains.embedder().cloned();
    crate::coma::pet_state(app, "looking");
    let found = match &target {
        Target::Search(q) => {
            status(app, id, "Buscando en internet");
            let q = if q.is_empty() { question.to_string() } else { q.clone() };
            web::gather(&client, &q, emb.as_deref()).await.map(|(_, s)| s)
        }
        Target::Url(url) => {
            status(app, id, format!("Leyendo {}", buscador::site(url)));
            web::read_url(&client, url, question, emb.as_deref()).await.map(|s| vec![s])
        }
    };
    let sources = match found {
        Ok(s) => s,
        Err(e) => {
            eprintln!("internet: {e}");
            crate::coma::pet_state(app, "idle");
            return fallback(app, id, question).await;
        }
    };
    let urls: Vec<&str> = sources.iter().map(|s| s.url.as_str()).collect();
    cards::update(app, id, |c| {
        c.lines = sources.iter().enumerate().map(|(i, s)| web::source_line(i, s)).collect();
        c.line_actions = (0..sources.len()).map(|i| format!("open:{i}")).collect();
        c.data = json!({ "urls": urls, "question": question });
    });

    let coma = app.state::<Coma>();
    let Some(llm) = coma.brains.writer().cloned() else {
        // Sin cerebro todavía: lo encontrado, tal cual, ya sirve.
        crate::coma::pet_state(app, "idle");
        let pct = coma.learning();
        cards::update_saved(app, id, |c| {
            c.busy = false;
            c.status = None;
            c.body = clip(&sources[0].text, 320);
            c.error = Some(match pct {
                Some(p) => format!("Aún aprendo a escribir ({p}%): te dejo lo que he encontrado."),
                None => "Aún no sé escribir: te dejo lo que he encontrado.".into(),
            });
            c.actions = vec![Action::main("ok", "Vale")];
        });
        return;
    };
    status(app, id, format!("Resumiendo lo que dicen {}", sources.iter().map(|s| s.site.as_str()).collect::<Vec<_>>().join(", ")));
    cards::update(app, id, |c| c.brain = llm.label.into());
    let now = chrono::Local::now().naive_local();
    let msgs = vec![Turn::system(crate::memory::system_prompt(app, SYSTEM_PROMPT)), Turn::user(web::compose(&sources, question, now))];
    match pregunta::stream_into(app, id, &llm, &msgs).await {
        Ok(answer) => {
            pregunta::remember(question, &answer);
            cards::update_saved(app, id, |c| {
                c.busy = false;
                c.status = None;
                c.body = answer;
                c.actions = vec![Action::main("ok", "Vale"), Action::other("copy", "Copiar"), Action::other("speak", "Leer en voz alta")];
            });
        }
        Err(e) => {
            eprintln!("cerebro: {e}");
            cards::update_saved(app, id, |c| {
                c.busy = false;
                c.status = None;
                c.body = clip(&sources[0].text, 320);
                c.error = Some("Uy, me he liado al resumirlo. Te dejo lo que he encontrado.".into());
                c.actions = vec![Action::main("ok", "Vale")];
            });
        }
    }
}

/// Sin conexión (o ningún buscador responde): lo que sabe, avisando.
async fn fallback(app: &AppHandle, id: u64, question: &str) {
    cards::update(app, id, |c| {
        c.status = None;
        c.lines.clear();
        c.line_actions.clear();
        c.recipe = "pregunta".into();
        c.source = "Tu pregunta".into();
    });
    let Some(llm) = app.state::<Coma>().brains.writer().cloned() else {
        cards::update_saved(app, id, |c| {
            c.busy = false;
            c.error = Some("No he podido buscar en internet. ¿Hay conexión?".into());
            c.actions = vec![Action::main("ok", "Vale")];
        });
        return;
    };
    cards::update(app, id, |c| c.brain = llm.label.into());
    let msgs = vec![Turn::system(crate::memory::system_prompt(app, SYSTEM_PROMPT)), Turn::user(question)];
    let answer = pregunta::stream_into(app, id, &llm, &msgs).await;
    cards::update_saved(app, id, |c| {
        c.busy = false;
        c.error = Some("No he podido buscar en internet; te respondo con lo que sé.".into());
        match answer {
            Ok(a) => {
                c.body = a;
                c.actions = vec![Action::main("ok", "Vale"), Action::other("web", "Probar otra vez"), Action::other("copy", "Copiar")];
            }
            Err(_) => c.actions = vec![Action::main("ok", "Vale")],
        }
    });
}

// ---------------------------------------------------------------------------
// El tiempo

/// «¿Va a llover mañana?», «el tiempo en Bilbao». Con reglas: sin modelo.
pub async fn weather(app: AppHandle, text: String) {
    let mut s = settings::load(&app);
    let asked = tiempo::place(&text);
    let place = asked.clone().or_else(|| s.city.clone());
    let Some(place) = place else {
        cards::push(
            &app,
            Card {
                recipe: ID.into(),
                source: "El tiempo".into(),
                brain: "reglas".into(),
                title: "¿De qué ciudad?".into(),
                body: "Dímelo así: «el tiempo en Bilbao». La apunto como tu ciudad para los buenos días; la puedes cambiar en Ajustes.".into(),
                actions: vec![Action::main("ok", "Vale")],
                quiet: true,
                ..Default::default()
            },
        );
        return;
    };
    let Some(id) = cards::push(
        &app,
        Card {
            recipe: ID.into(),
            source: "El tiempo".into(),
            brain: "reglas".into(),
            title: format!("El tiempo en {place}"),
            busy: true,
            status: Some("Mirando la previsión".into()),
            quiet: true,
            ..Default::default()
        },
    ) else {
        return;
    };
    match tiempo::weather(&buscador::client(), &place, &text).await {
        Ok((found, rep)) => {
            // La primera ciudad por la que preguntas se queda como la tuya.
            let learned = s.city.is_none() && asked.is_some();
            if learned {
                s.city = Some(found.name.clone());
                settings::save(&app, &s);
            }
            cards::update_saved(&app, id, |c| {
                c.busy = false;
                c.status = None;
                c.title = rep.title;
                c.body = rep.body;
                c.lines = rep.lines;
                c.source = format!("El tiempo · {}", found.region.split(", ").next().unwrap_or(&found.region));
                c.actions = vec![Action::main("ok", "Vale")];
                c.expires = Some(cards::now() + 3 * 3600);
            });
            if learned {
                cards::note(&app, ID, format!("Apunté {} como tu ciudad para el tiempo.", found.name), None);
            }
        }
        Err(e) => cards::update_saved(&app, id, |c| {
            c.busy = false;
            c.status = None;
            c.error = Some(if e.starts_with("No encuentro") || e.starts_with("La previsión") { e } else { "No he podido mirar la previsión. ¿Hay conexión?".into() });
            c.actions = vec![Action::main("ok", "Vale")];
        }),
    }
}

/// Una frase del tiempo de hoy para los buenos días, si hay ciudad.
pub async fn today_line(app: &AppHandle) -> Option<String> {
    let s = settings::load(app);
    let city = s.city.filter(|_| s.web)?;
    let (found, rep) = tiempo::weather(&buscador::client(), &city, "hoy").await.ok()?;
    let mut body = rep.body;
    if let Some(f) = body.get_mut(0..1) {
        f.make_ascii_lowercase();
    }
    Some(format!("En {}: {body}", found.name))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn about_it_words_are_folded() {
        assert!(ABOUT_IT.iter().all(|a| crate::text::fold(a) == *a));
    }
}
