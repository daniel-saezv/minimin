//! ¿Hace falta internet para contestar? Lo decide el código, nunca el
//! modelo: un modelo de 0,8B no sabe lo que no sabe.
//!
//! 1. Reglas: escribir, corregir o traducir nunca busca; fechas («hoy»,
//!    «último»), precios, horarios, resultados, trámites, «quién es…» o un
//!    nombre propio en una pregunta, siempre.
//! 2. Lo que las reglas no saben, el buscador de significado (Granite
//!    97M, ya instalado) lo compara con ejemplos de cada tipo. Sin razonar:
//!    un producto escalar.
//! 3. Si ni así está claro, Coma contesta con lo que sabe y la tarjeta
//!    ofrece «Buscar en internet»: un clic vale más que una mala decisión.

use crate::text::{fold, words};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Need {
    Web,
    Local,
    Unsure,
}

/// Pedir internet con todas las letras.
const EXPLICIT: &[&str] = &[
    "en internet",
    "en la web",
    "en google",
    "googlea",
    "busca en",
    "buscalo",
    "buscame en",
    "segun internet",
    "online",
    "con fuentes",
    "investiga",
];

/// Empieza por pedir que escriba o transforme algo: es trabajo del modelo.
const WRITE: &[&str] = &[
    "escribe",
    "escribeme",
    "escribir",
    "redacta",
    "redactame",
    "corrige",
    "corrigeme",
    "revisa",
    "traduce",
    "traduceme",
    "traducir",
    "resume",
    "resumeme",
    "resumir",
    "reescribe",
    "reformula",
    "mejora",
    "mejorame",
    "hazme",
    "haz",
    "inventa",
    "inventame",
    "cuentame",
    "explicame",
    "explica",
    "ayudame",
    "me ayudas",
    "dame ideas",
    "genera",
    "crea",
    "pon",
    "ponme",
    "responde",
    "contesta",
    "sugiere",
    "sugiereme",
];

/// Palabras de cosas que cambian o que un modelo pequeño no puede saber.
/// Se comparan por el principio de la palabra («estren» → «estrena»).
const FRESH_WORDS: &[&str] = &[
    // tiempo
    "hoy", "ayer", "anoche", "mañana", "actualmente", "actual", "actuales", "ultimo", "ultima", "ultimos", "ultimas", "reciente", "recientes",
    "recientemente", "novedades", "noticia", "noticias", "proximo", "proxima", "proximos", "proximas",
    // dinero
    "precio", "precios", "cuesta", "cuestan", "costar", "cotizacion", "cotiza", "bolsa", "ibex", "bitcoin", "euribor", "ipc", "inflacion",
    "dolares", "euros", "tarifa", "tarifas", "oferta", "ofertas", "rebajas", "barato", "baratos", "barata", "baratas", "comprar", "cobra",
    "cobran", "sueldo", "salario", "mejores",
    // deporte y eventos
    "resultado", "resultados", "partido", "partidos", "gano", "gana", "juega", "juegan", "marcador", "clasificacion", "liga", "champions",
    "mundial", "jornada", "fichaje", "fichajes", "estreno", "estrenos", "estrena", "estrenan", "cartelera", "concierto", "conciertos",
    "entradas", "elecciones", "encuesta", "encuestas", "festivo", "festivos", "puente",
    // sitios, horarios y servicios
    "horario", "horarios", "abre", "abren", "cierra", "cierran", "abierto", "abierta", "telefono", "restaurante", "restaurantes",
    "farmacia", "hotel", "hoteles", "vuelo", "vuelos", "tren", "trenes", "renfe", "retraso", "retrasos", "huelga", "trafico", "atasco",
    "habitantes", "poblacion",
    // trámites y leyes
    "requisitos", "tramite", "tramites", "renovar", "solicitar", "plazo", "plazos", "ley", "leyes", "normativa", "bono", "ayudas",
    "subvencion", "declaracion",
    // productos y versiones
    "version", "actualizacion", "lanzamiento",
];

/// Frases que también piden datos frescos.
const FRESH_PHRASES: &[&str] = &[
    "esta semana",
    "este mes",
    "este año",
    "este fin de semana",
    "esta noche",
    "ahora mismo",
    "quien es",
    "quienes son",
    "quien gano",
    "cuando sale",
    "cuando es",
    "cuando son",
    "cuando juega",
    "a que hora",
    "hasta cuando",
    "que ha pasado",
    "que paso",
    "que tal es",
    "como va",
    "como llegar",
    "cerca de",
    "tipo de cambio",
];

/// Conversación o cosas que el modelo sabe sin mirar fuera.
const LOCAL_PHRASES: &[&str] = &[
    "hola",
    "buenas",
    "gracias",
    "que tal estas",
    "como estas",
    "quien eres",
    "que eres",
    "que puedes hacer",
    "que sabes hacer",
    "cuanto es",
    "cuanto son",
    "como se dice",
    "que significa",
    "sinonimo",
    "sinonimos",
    "antonimo",
    "conjuga",
    "que opinas",
    "que te parece",
    "dame ideas",
];

/// Preguntas que, con un nombre propio dentro, son de datos concretos.
const ASKING: &[&str] = &["que es", "quien", "quienes", "cuando", "donde", "cuanto", "cuantos", "cuantas", "cual", "cuales", "que tal", "como va"];

/// Palabras con mayúscula que no son nombres de fuera.
const NOT_NAMES: &[&str] = &["coma", "yo", "tu", "dios", "navidad"];

fn padded(text: &str) -> String {
    let f = fold(text);
    let spaced: String = f.chars().map(|c| if c.is_alphanumeric() { c } else { ' ' }).collect();
    format!(" {} ", spaced.split_whitespace().collect::<Vec<_>>().join(" "))
}

fn has_phrase(p: &str, list: &[&str]) -> bool {
    list.iter().any(|x| p.contains(&format!(" {x} ")))
}

/// Algún nombre propio que no está al principio: «¿Qué es Bluesky?».
/// Las siglas (IVA, DNI) no cuentan: casi siempre son conceptos.
fn proper_name(text: &str) -> bool {
    text.split(|c: char| c.is_whitespace())
        .skip(1)
        .map(|w| w.trim_matches(|c: char| !c.is_alphanumeric()))
        .filter(|w| w.chars().count() > 1)
        .any(|w| {
            let mut cs = w.chars();
            let first_upper = cs.next().is_some_and(char::is_uppercase);
            let acronym = w.chars().all(|c| !c.is_lowercase());
            first_upper && !acronym && !NOT_NAMES.contains(&fold(w).as_str())
        })
}

/// Años recientes o futuros («2026»).
fn recent_year(p: &str) -> bool {
    p.split_whitespace().any(|w| w.len() == 4 && w.parse::<u32>().is_ok_and(|y| (2024..=2035).contains(&y)))
}

/// Las reglas.
pub fn rules(text: &str) -> Need {
    let p = padded(text);
    if has_phrase(&p, EXPLICIT) {
        return Need::Web;
    }
    let first_two: String = p.split_whitespace().take(2).collect::<Vec<_>>().join(" ");
    let first = p.split_whitespace().next().unwrap_or_default();
    if WRITE.iter().any(|w| *w == first || *w == first_two) {
        return Need::Local;
    }
    let ws: Vec<&str> = p.split_whitespace().collect();
    if ws.iter().any(|w| FRESH_WORDS.contains(w)) || has_phrase(&p, FRESH_PHRASES) || recent_year(&p) {
        return Need::Web;
    }
    if has_phrase(&p, LOCAL_PHRASES) {
        return Need::Local;
    }
    if has_phrase(&p, ASKING) && proper_name(text.trim_start_matches(['¿', '¡'])) {
        return Need::Web;
    }
    Need::Unsure
}

/// La consulta que sale hacia el buscador: la pregunta sin «búscame en
/// internet» ni signos. Nunca lleva lo copiado ni lo de la pantalla.
pub fn query(text: &str) -> String {
    let clean = |s: &str| s.trim().trim_start_matches([',', ':', ' ', '¿', '¡']).trim_end_matches(['?', '.', '!', ' ']).to_string();
    let mut q = clean(text);
    for lead in [
        "oye coma",
        "coma",
        "busca en internet",
        "buscame en internet",
        "buscalo en internet",
        "busca en google",
        "busca en la web",
        "mira en internet",
        "googlea",
        "investiga",
    ] {
        let n = lead.chars().count();
        let head: String = q.chars().take(n).collect();
        let next = q.chars().nth(n);
        if fold(&head) == lead && !next.is_some_and(char::is_alphanumeric) {
            q = clean(&q.chars().skip(n).collect::<String>());
        }
    }
    for tail in [" en internet", " en google", " en la web", " online"] {
        if fold(&q).ends_with(tail) {
            let n = q.chars().count() - tail.chars().count();
            q = clean(&q.chars().take(n).collect::<String>());
        }
    }
    if words(&q).is_empty() { String::new() } else { q }
}

/// La primera dirección web de un texto.
pub fn url_in(text: &str) -> Option<String> {
    text.split_whitespace()
        .map(|w| w.trim_matches(|c: char| matches!(c, '<' | '>' | '(' | ')' | '"' | '«' | '»' | ',' | '.' | ';')))
        .find(|w| (w.starts_with("https://") || w.starts_with("http://")) && w.len() > 10)
        .map(str::to_string)
}

// ---------------------------------------------------------------------------
// El clasificador por significado

/// Ejemplos de cada tipo (distintos del banco de pruebas).
pub const WEB_EXAMPLES: &[&str] = &[
    "¿Cuánto vale hoy el oro?",
    "¿Qué se sabe del accidente de esta mañana?",
    "¿Quién ha ganado el Balón de Oro?",
    "¿Cómo está el tráfico para salir de Madrid?",
    "¿Cuándo abren las piscinas municipales?",
    "¿Qué tiendas abren en festivo?",
    "¿Qué precio tiene un abono de transporte?",
    "¿Cómo se pide cita en el médico de cabecera?",
    "¿Cuál es el teléfono de urgencias de mi seguro?",
    "¿Qué series hay nuevas en Netflix?",
    "¿Merece la pena el último Samsung?",
    "¿A cuánto está la gasolina?",
    "¿Cuánto paga Hacienda por hijo?",
    "¿Qué opinan los usuarios de este móvil?",
    "¿Dónde comer bien y barato por el centro?",
    "¿Se puede entrar con perro en el metro?",
    "¿Qué pasa con la subida de la luz?",
    "¿Qué dicen las encuestas?",
    "¿Cuál es el récord del mundo de maratón?",
    "¿Cuánto mide el edificio más alto de España?",
    "¿Qué normas hay para volar con líquidos?",
    "¿Es fiable esta tienda online?",
    "¿Cómo se solicita el paro?",
    "¿Qué vacunas hacen falta para ir a Tailandia?",
];

pub const LOCAL_EXAMPLES: &[&str] = &[
    "Ayúdame a decir que no sin quedar mal",
    "¿Cómo le explico a un niño qué es la gravedad?",
    "Ponle un título a esta idea",
    "¿Qué es mejor para dormir, leer o meditar?",
    "¿Cómo organizo un armario pequeño?",
    "¿Qué es la fotosíntesis?",
    "¿Cómo calculo un porcentaje?",
    "Dime algo bonito",
    "¿Cómo puedo ser más productivo por las tardes?",
    "¿Qué hago si no me apetece trabajar?",
    "¿Qué diferencia hay entre un virus y una bacteria?",
    "Dime una frase para motivarme",
    "¿Qué preguntas hago en una entrevista de trabajo?",
    "¿Cómo pido perdón a un amigo?",
    "Ordena estas tareas por importancia",
    "¿Qué es un algoritmo?",
    "¿Cómo se escribe un buen correo de presentación?",
    "¿Por qué me cuesta tanto empezar las cosas?",
    "¿Qué receta fácil hago con arroz y huevos?",
    "¿Cuántos gramos tiene un kilo?",
    "¿Cómo se juega al ajedrez?",
    "¿Qué es el interés compuesto?",
    "Dame un plan para aprender a programar",
    "¿Qué le escribo a alguien que está triste?",
];

/// Diferencia mínima entre los dos parecidos para fiarse.
pub const MARGIN: f32 = 0.03;

/// Parecido medio a los `k` ejemplos más cercanos.
fn top_mean(q: &[f32], examples: &[Vec<f32>], k: usize) -> f32 {
    let mut s: Vec<f32> = examples.iter().map(|e| crate::brain::embed::cosine(q, e)).collect();
    s.sort_by(|a, b| b.total_cmp(a));
    let k = k.min(s.len()).max(1);
    s.iter().take(k).sum::<f32>() / k as f32
}

/// Web menos local: positivo, más parecido a lo que necesita internet.
pub fn margin(q: &[f32], web: &[Vec<f32>], local: &[Vec<f32>]) -> f32 {
    top_mean(q, web, 3) - top_mean(q, local, 3)
}

pub fn classify(margin: f32) -> Need {
    if margin > MARGIN {
        Need::Web
    } else if margin < -MARGIN {
        Need::Local
    } else {
        Need::Unsure
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use serde::Deserialize;

    #[derive(Deserialize)]
    struct Eval {
        queries: Vec<(String, String)>,
    }

    pub fn eval() -> Vec<(String, Need)> {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../eval/internet.json");
        let e: Eval = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
        e.queries.into_iter().map(|(q, l)| (q, if l == "web" { Need::Web } else { Need::Local })).collect()
    }

    #[test]
    fn rules_on_the_eval_set() {
        let set = eval();
        let (mut decided, mut right) = (0, 0);
        for (q, want) in &set {
            let got = rules(q);
            if got == Need::Unsure {
                println!("  dudosa: {q}");
                continue;
            }
            decided += 1;
            if got == *want {
                right += 1;
            } else {
                println!("  fallo reglas: {q} → {got:?}");
            }
        }
        println!("EVAL internet reglas: {right}/{decided} acertadas; {} de {} sin decidir", set.len() - decided, set.len());
        // Las reglas pueden dudar, pero cuando deciden, casi nunca fallan.
        assert!(right * 100 >= decided * 95, "las reglas fallan demasiado");
        assert!(decided * 10 >= set.len() * 7, "las reglas dudan demasiado");
    }

    #[test]
    fn writing_never_searches_even_with_dates() {
        assert_eq!(rules("Escribe un correo diciendo que hoy no voy"), Need::Local);
        assert_eq!(rules("Tradúceme: el precio sube mañana"), Need::Local);
        assert_eq!(rules("busca en internet el horario del Prado"), Need::Web);
        assert_eq!(rules("¿Qué es una variable?"), Need::Unsure);
        assert_eq!(rules("¿Qué es Mastodon?"), Need::Web);
        assert_eq!(rules("¿Cuál es la diferencia entre IVA e IRPF?"), Need::Unsure);
    }

    #[test]
    fn the_query_is_just_the_question() {
        assert_eq!(query("¿Busca en internet cómo quitar el modo S de Windows?"), "cómo quitar el modo S de Windows");
        assert_eq!(query("Oye Coma, ¿quién es Pedro Duque?"), "quién es Pedro Duque");
        assert_eq!(query("precio del oro en internet"), "precio del oro");
        assert_eq!(url_in("¿me resumes https://elpais.com/x.html?"), Some("https://elpais.com/x.html?".into()));
        assert_eq!(url_in("nada aquí"), None);
    }

    #[test]
    fn margins_decide() {
        let web = vec![vec![1.0, 0.0], vec![0.9, 0.1]];
        let local = vec![vec![0.0, 1.0], vec![0.1, 0.9]];
        assert_eq!(classify(margin(&[1.0, 0.0], &web, &local)), Need::Web);
        assert_eq!(classify(margin(&[0.0, 1.0], &web, &local)), Need::Local);
        assert_eq!(classify(margin(&[0.7071, 0.7071], &web, &local)), Need::Unsure);
    }

    /// Con el buscador de verdad (lo ejecuta la CI): reglas y, en lo que
    /// dudan, el parecido con los ejemplos.
    #[tokio::test]
    #[ignore]
    async fn rules_and_meaning_on_the_eval_set() {
        use std::path::{Path, PathBuf};
        let set = eval();
        let dir = std::env::var("MINIMIN_LLAMA_DIR").expect("MINIMIN_LLAMA_DIR");
        let models = std::env::var("MINIMIN_MODEL_DIR").expect("MINIMIN_MODEL_DIR");
        let exe = PathBuf::from(dir).join(if cfg!(windows) { "llama-server.exe" } else { "llama-server" });
        let emb = crate::brain::embed::Embedder {
            server: crate::brain::server::LlamaServer::new(crate::brain::server::ServerConfig {
                exe,
                model: crate::model::model_path(Path::new(&models), &crate::model::EMBED),
                args: ["--embedding", "-c", "2048", "-b", "2048", "-ub", "2048"].map(String::from).to_vec(),
                gpu: false,
                unload_after: std::time::Duration::from_secs(60),
            }),
        };
        let all = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        let web = emb.embed(&all(WEB_EXAMPLES)).await.expect("vectores");
        let local = emb.embed(&all(LOCAL_EXAMPLES)).await.unwrap();
        let (mut right, mut wrong, mut unsure) = (0, 0, 0);
        for (q, want) in &set {
            let mut got = rules(q);
            let mut how = "reglas";
            if got == Need::Unsure {
                let t0 = std::time::Instant::now();
                let v = emb.embed(&[q.clone()]).await.unwrap();
                let m = margin(&v[0], &web, &local);
                got = classify(m);
                how = "significado";
                println!("  {q} → margen {m:+.3} → {got:?} ({} ms)", t0.elapsed().as_millis());
            }
            match got {
                Need::Unsure => unsure += 1,
                g if g == *want => right += 1,
                g => {
                    wrong += 1;
                    println!("  fallo ({how}): {q} → {g:?}");
                }
            }
        }
        println!("EVAL internet reglas+significado: {right} bien, {wrong} mal, {unsure} con botón (de {})", set.len());
        emb.server.stop();
        assert!(wrong * 10 <= set.len(), "más de un 10 % de decisiones equivocadas");
    }
}
