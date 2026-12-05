//! Datos de una factura (emisor, fecha e importe) a partir de su texto.
//! Primero reglas: importes y fechas tienen forma fija y una lista de
//! empresas conocidas cubre los recibos de siempre. El modelo pequeño solo
//! rellena lo que las reglas no encuentran, con salida forzada por esquema.

use chrono::NaiveDate;
use regex_lite::Regex;
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::sync::LazyLock;

use crate::brain::llm::Llm;
use crate::brain::Turn;
use crate::text::fold;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Fields {
    pub emisor: Option<String>,
    pub fecha: Option<NaiveDate>,
    /// Normalizado: «1.234,56 €».
    pub importe: Option<String>,
}

impl Fields {
    pub fn complete(&self) -> bool {
        self.emisor.is_some() && self.fecha.is_some() && self.importe.is_some()
    }
    fn or(self, other: Fields) -> Fields {
        Fields { emisor: self.emisor.or(other.emisor), fecha: self.fecha.or(other.fecha), importe: self.importe.or(other.importe) }
    }
}

/// Empresas que emiten las facturas de casa más habituales en España.
const KNOWN: &[(&str, &str)] = &[
    ("iberdrola", "Iberdrola"),
    ("endesa", "Endesa"),
    ("naturgy", "Naturgy"),
    ("repsol", "Repsol"),
    ("holaluz", "Holaluz"),
    ("totalenergies", "TotalEnergies"),
    ("octopus energy", "Octopus Energy"),
    ("movistar", "Movistar"),
    ("telefonica", "Movistar"),
    ("vodafone", "Vodafone"),
    ("orange", "Orange"),
    ("jazztel", "Jazztel"),
    ("digi spain", "Digi"),
    ("digi mobil", "Digi"),
    ("masmovil", "MásMóvil"),
    ("yoigo", "Yoigo"),
    ("pepephone", "Pepephone"),
    ("simyo", "Simyo"),
    ("lowi", "Lowi"),
    ("finetwork", "Finetwork"),
    ("amazon", "Amazon"),
    ("pccomponentes", "PcComponentes"),
    ("mediamarkt", "MediaMarkt"),
    ("media markt", "MediaMarkt"),
    ("el corte ingles", "El Corte Inglés"),
    ("ikea", "IKEA"),
    ("leroy merlin", "Leroy Merlin"),
    ("decathlon", "Decathlon"),
    ("apple distribution", "Apple"),
    ("google ireland", "Google"),
    ("microsoft ireland", "Microsoft"),
    ("netflix", "Netflix"),
    ("spotify", "Spotify"),
    ("adobe", "Adobe"),
    ("canal de isabel ii", "Canal de Isabel II"),
    ("aigues de barcelona", "Aigües de Barcelona"),
    ("emasesa", "Emasesa"),
    ("mapfre", "Mapfre"),
    ("mutua madrileña", "Mutua Madrileña"),
    ("linea directa", "Línea Directa"),
    ("allianz", "Allianz"),
    ("sanitas", "Sanitas"),
    ("adeslas", "Adeslas"),
    ("dkv", "DKV"),
    ("renfe", "Renfe"),
    ("iberia", "Iberia"),
    ("vueling", "Vueling"),
    ("ryanair", "Ryanair"),
    ("booking.com", "Booking"),
    ("airbnb", "Airbnb"),
    ("uber", "Uber"),
    ("cabify", "Cabify"),
    ("glovo", "Glovo"),
    ("mercadona", "Mercadona"),
    ("carrefour", "Carrefour"),
    ("lidl", "Lidl"),
    ("alcampo", "Alcampo"),
];

static AMOUNT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)(€|eur\b)?\s?(\d{1,3}(?:[.\s]\d{3})+,\d{2}|\d{1,3}(?:,\d{3})+\.\d{2}|\d+[.,]\d{2})\b\s?(€|eur(?:os)?\b)?").unwrap()
});
static DATE_NUM: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\b(\d{1,2})[/.-](\d{1,2})[/.-](\d{4}|\d{2})\b").unwrap());
static DATE_ISO: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\b(\d{4})-(\d{2})-(\d{2})\b").unwrap());
static DATE_WORDS: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)\b(\d{1,2})\s+(?:de\s+)?(enero|febrero|marzo|abril|mayo|junio|julio|agosto|septiembre|setiembre|octubre|noviembre|diciembre|ene|feb|mar|abr|may|jun|jul|ago|sep|oct|nov|dic)\.?\s+(?:de\s+)?(\d{4})\b").unwrap()
});

fn month_num(s: &str) -> Option<u32> {
    let s = fold(s);
    let m = ["ene", "feb", "mar", "abr", "may", "jun", "jul", "ago", "sep", "oct", "nov", "dic"];
    if s.starts_with("set") {
        return Some(9);
    }
    m.iter().position(|p| s.starts_with(p)).map(|i| i as u32 + 1)
}

/// Normaliza un importe a «1.234,56 €».
pub fn normalize_amount(raw: &str) -> Option<String> {
    let digits: String = raw.chars().filter(|c| c.is_ascii_digit() || *c == ',' || *c == '.').collect();
    // El separador decimal es el último , o . seguido de dos cifras.
    let pos = digits.rfind([',', '.'])?;
    let (int, dec) = (&digits[..pos], &digits[pos + 1..]);
    if dec.len() != 2 {
        return None;
    }
    let int: String = int.chars().filter(|c| c.is_ascii_digit()).collect();
    let n: u64 = int.parse().ok()?;
    let mut grouped = String::new();
    for (i, c) in n.to_string().chars().rev().enumerate() {
        if i > 0 && i % 3 == 0 {
            grouped.push('.');
        }
        grouped.push(c);
    }
    let grouped: String = grouped.chars().rev().collect();
    Some(format!("{grouped},{dec} €"))
}

fn amount_value(norm: &str) -> f64 {
    norm.trim_end_matches(" €").replace('.', "").replace(',', ".").parse().unwrap_or(0.0)
}

fn amounts(line: &str) -> Vec<(String, bool)> {
    AMOUNT
        .captures_iter(line)
        .filter_map(|c| {
            let euro = c.get(1).is_some() || c.get(3).is_some();
            normalize_amount(c.get(2)?.as_str()).map(|a| (a, euro))
        })
        .collect()
}

fn dates(line: &str) -> Vec<NaiveDate> {
    let mut out: Vec<(usize, NaiveDate)> = Vec::new();
    for c in DATE_ISO.captures_iter(line) {
        if let (Ok(y), Ok(m), Ok(d)) = (c[1].parse(), c[2].parse(), c[3].parse()) {
            if let Some(dt) = NaiveDate::from_ymd_opt(y, m, d) {
                out.push((c.get(0).unwrap().start(), dt));
            }
        }
    }
    for c in DATE_NUM.captures_iter(line) {
        let y: i32 = c[3].parse().unwrap_or(0);
        let y = if y < 100 { 2000 + y } else { y };
        if let (Ok(d), Ok(m)) = (c[1].parse(), c[2].parse()) {
            if let Some(dt) = NaiveDate::from_ymd_opt(y, m, d) {
                out.push((c.get(0).unwrap().start(), dt));
            }
        }
    }
    for c in DATE_WORDS.captures_iter(line) {
        if let (Ok(d), Some(m), Ok(y)) = (c[1].parse(), month_num(&c[2]), c[3].parse()) {
            if let Some(dt) = NaiveDate::from_ymd_opt(y, m, d) {
                out.push((c.get(0).unwrap().start(), dt));
            }
        }
    }
    out.sort_by_key(|(p, _)| *p);
    out.into_iter().map(|(_, d)| d).filter(|d| (2000..2100).contains(&chrono::Datelike::year(d))).collect()
}

/// ¿Parece una factura o un recibo? Por el nombre o por lo que dice.
pub fn looks_like_invoice(file_name: &str, text: &str) -> bool {
    let n = fold(file_name);
    if ["factura", "invoice", "recibo", "receipt", "fra_", "fra-", "bill"].iter().any(|k| n.contains(k)) {
        return true;
    }
    let t = fold(text);
    let strong = ["factura", "invoice", "recibo", "receipt", "n.º de factura", "numero de factura", "nº factura"];
    let support = ["nif", "cif", "iva", "total", "importe", "base imponible", "vat"];
    let support = support.iter().filter(|k| t.contains(*k)).count();
    strong.iter().any(|k| t.contains(k)) && (support >= 2 || (support >= 1 && (t.contains('€') || t.contains("eur"))))
}

/// Lo que encuentran las reglas, sin modelo.
pub fn by_rules(text: &str) -> Fields {
    let lines: Vec<&str> = text.lines().map(str::trim).filter(|l| !l.is_empty()).collect();
    let folded: Vec<String> = lines.iter().map(|l| fold(l)).collect();

    // Importe: la línea del total (sin «base» ni «subtotal»); si no, el mayor con €.
    let mut importe = None;
    let total_line = |l: &str| {
        (l.contains("total") || l.contains("a pagar") || l.contains("importe a cargar"))
            && !l.contains("subtotal")
            && !l.contains("base")
            && !l.contains("total iva")
            && !l.contains("total de iva")
    };
    let preferred = ["total factura", "importe total", "total a pagar", "total (iva incluido)", "total iva incluido", "total"];
    'outer: for key in preferred {
        for (i, l) in folded.iter().enumerate() {
            if l.contains(key) && total_line(l) {
                let here = amounts(lines[i]);
                let found = here.last().cloned().or_else(|| lines.get(i + 1).and_then(|n| amounts(n).first().cloned()));
                if let Some((a, _)) = found {
                    importe = Some(a);
                    break 'outer;
                }
            }
        }
    }
    if importe.is_none() {
        importe = lines
            .iter()
            .flat_map(|l| amounts(l))
            .filter(|(_, euro)| *euro)
            .map(|(a, _)| a)
            .max_by(|a, b| amount_value(a).total_cmp(&amount_value(b)));
    }

    // Fecha: la de la factura o emisión; si no, la primera.
    let mut fecha = None;
    for key in ["fecha de factura", "fecha factura", "fecha de emision", "fecha emision", "fecha de expedicion", "fecha del recibo", "fecha de cargo", "fecha:", "fecha"] {
        if let Some(i) = folded.iter().position(|l| l.contains(key) && !l.contains("vencimiento") && !l.contains("periodo")) {
            fecha = dates(lines[i]).first().copied().or_else(|| lines.get(i + 1).and_then(|n| dates(n).first().copied()));
            if fecha.is_some() {
                break;
            }
        }
    }
    if fecha.is_none() {
        fecha = lines.iter().flat_map(|l| dates(l)).next();
    }

    // Emisor: una empresa conocida.
    let all = folded.join("\n");
    let emisor = KNOWN.iter().find(|(k, _)| contains_word(&all, k)).map(|(_, v)| v.to_string());
    Fields { emisor, fecha, importe }
}

fn contains_word(hay: &str, needle: &str) -> bool {
    hay.match_indices(needle).any(|(i, _)| {
        let before = hay[..i].chars().next_back().is_none_or(|c| !c.is_alphanumeric());
        let after = hay[i + needle.len()..].chars().next().is_none_or(|c| !c.is_alphanumeric());
        before && after
    })
}

/// Quita la forma jurídica y deja un nombre corto: «Fontanería García».
pub fn tidy_issuer(s: &str) -> Option<String> {
    static LEGAL: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?i)[,\s]+(s\.?\s?[la]\.?\s?u?\.?|s\.?\s?coop\.?|c\.?\s?b\.?)\s*$").unwrap());
    let out = s.trim().trim_matches('"');
    let out = LEGAL.replace(out, "");
    let out = out.trim().trim_end_matches([',', '.']).trim().to_string();
    let letters = out.chars().filter(|c| c.is_alphabetic()).count();
    (letters >= 2 && out.chars().count() <= 40).then_some(out)
}

const SCHEMA_DOC: &str = "Texto de una factura o recibo (leído con OCR, puede tener errores). \
Devuelve el emisor (la empresa o persona que emite la factura y cobra; nombre corto y comercial, \
sin S.A. ni S.L.; nunca el cliente), la fecha de la factura (AAAA-MM-DD) y el importe total a pagar \
(con coma decimal y €, por ejemplo «54,20 €»). Si algo no aparece, cadena vacía.";

pub fn schema() -> serde_json::Value {
    json!({
        "type": "object",
        "properties": {
            "emisor": { "type": "string", "maxLength": 40 },
            "fecha": { "type": "string", "pattern": "^(\\d{4}-\\d{2}-\\d{2})?$" },
            "importe": { "type": "string", "maxLength": 20 }
        },
        "required": ["emisor", "fecha", "importe"]
    })
}

/// Lo que dice el modelo, validado: fechas que existen e importes con cifras.
pub async fn by_model(llm: &Llm, text: &str) -> Option<Fields> {
    let clipped: String = text.chars().take(2500).collect();
    let turns = [
        Turn::system("Extraes datos de documentos. Respondes solo con el JSON pedido."),
        Turn::user(format!("{SCHEMA_DOC}\n\n<<<\n{clipped}\n>>>")),
    ];
    let v = llm.json(&turns, &schema()).await.ok()?;
    let emisor = v["emisor"].as_str().and_then(tidy_issuer);
    let fecha = v["fecha"].as_str().and_then(|s| NaiveDate::parse_from_str(s, "%Y-%m-%d").ok());
    let importe = v["importe"].as_str().and_then(normalize_amount);
    Some(Fields { emisor, fecha, importe })
}

/// Reglas primero; el modelo rellena los huecos. Devuelve también si hizo falta.
pub async fn extract(llm: Option<&Llm>, text: &str) -> (Fields, bool) {
    let rules = by_rules(text);
    if rules.complete() {
        return (rules, false);
    }
    match llm {
        Some(llm) => match by_model(llm, text).await {
            Some(m) => (rules.or(m), true),
            None => (rules, false),
        },
        None => (rules, false),
    }
}

/// «2026-11 Iberdrola 54,20 €.pdf».
pub fn file_name(f: &Fields, fallback_date: NaiveDate, original_stem: &str, ext: &str) -> String {
    let date = f.fecha.unwrap_or(fallback_date).format("%Y-%m").to_string();
    let who = f.emisor.clone().unwrap_or_else(|| original_stem.to_string());
    let mut name = format!("{date} {who}");
    if let Some(a) = &f.importe {
        name.push(' ');
        name.push_str(a);
    }
    format!("{}.{ext}", crate::files::safe_name(&name))
}

#[cfg(test)]
pub mod tests {
    use super::*;

    #[derive(Deserialize)]
    pub struct Case {
        pub texto: String,
        pub emisor: String,
        pub fecha: String,
        pub importe: String,
    }

    pub fn cases() -> Vec<Case> {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../eval/facturas.json");
        serde_json::from_str(&std::fs::read_to_string(path).expect("eval/facturas.json")).expect("JSON de facturas")
    }

    pub fn score(f: &Fields, c: &Case) -> (bool, bool, bool) {
        let e = f.emisor.as_deref().map(fold).is_some_and(|got| {
            let want = fold(&c.emisor);
            got.contains(&want) || want.contains(&got)
        });
        let d = f.fecha.map(|d| d.to_string()) == Some(c.fecha.clone());
        let a = f.importe.as_deref() == normalize_amount(&c.importe).as_deref();
        (e, d, a)
    }

    #[test]
    fn amounts_are_normalized() {
        assert_eq!(normalize_amount("54,20").as_deref(), Some("54,20 €"));
        assert_eq!(normalize_amount("1.234,56").as_deref(), Some("1.234,56 €"));
        assert_eq!(normalize_amount("1,234.56").as_deref(), Some("1.234,56 €"));
        assert_eq!(normalize_amount("12.5"), None);
    }

    #[test]
    fn issuers_lose_their_legal_form() {
        assert_eq!(tidy_issuer("Fontanería García, S.L.").as_deref(), Some("Fontanería García"));
        assert_eq!(tidy_issuer("IBERDROLA CLIENTES S.A.U.").as_deref(), Some("IBERDROLA CLIENTES"));
        assert_eq!(tidy_issuer(""), None);
    }

    #[test]
    fn a_typical_bill() {
        let text = "IBERDROLA CLIENTES, S.A.U.\nFactura de electricidad\nNº factura: 21231234567\nFecha de emisión: 03/11/2026\nPeriodo de facturación: 01/10/2026 - 31/10/2026\nBase imponible 44,79 €\nIVA 21% 9,41 €\nTOTAL FACTURA 54,20 €";
        let f = by_rules(text);
        assert_eq!(f.emisor.as_deref(), Some("Iberdrola"));
        assert_eq!(f.fecha, NaiveDate::from_ymd_opt(2026, 11, 3));
        assert_eq!(f.importe.as_deref(), Some("54,20 €"));
        assert!(looks_like_invoice("documento.pdf", text));
        assert_eq!(file_name(&f, NaiveDate::from_ymd_opt(2026, 1, 1).unwrap(), "x", "pdf"), "2026-11 Iberdrola 54,20 €.pdf");
    }

    #[test]
    fn not_every_pdf_is_an_invoice() {
        assert!(!looks_like_invoice("manual.pdf", "Manual de instrucciones de la lavadora. Total de programas: 14"));
        assert!(looks_like_invoice("Factura_2026_11.pdf", ""));
    }

    /// Cuánto aciertan las reglas solas con el banco de facturas.
    #[test]
    fn rules_on_the_eval_set() {
        let cases = cases();
        let (mut e, mut d, mut a) = (0, 0, 0);
        for c in &cases {
            let (x, y, z) = score(&by_rules(&c.texto), c);
            e += x as usize;
            d += y as usize;
            a += z as usize;
            assert!(looks_like_invoice("x.pdf", &c.texto), "no parece factura: {}", &c.texto[..60.min(c.texto.len())]);
        }
        println!("reglas: emisor {e}/{n} · fecha {d}/{n} · importe {a}/{n}", n = cases.len());
        // Fechas e importes tienen forma fija: las reglas deben acertar casi siempre.
        assert!(d * 10 >= cases.len() * 9 && a * 10 >= cases.len() * 9);
    }

    /// Reglas + modelo, con cada modelo descargado. Lo ejecuta la CI.
    #[tokio::test]
    #[ignore]
    async fn model_on_the_eval_set() {
        let cases = cases();
        for spec in crate::model::TEXT_MODELS {
            let Some(llm) = crate::brain::tests::llm_for(spec) else { continue };
            let (mut e, mut d, mut a, mut used) = (0, 0, 0, 0);
            let t0 = std::time::Instant::now();
            for c in &cases {
                let (f, model) = extract(Some(&llm), &c.texto).await;
                let (x, y, z) = score(&f, c);
                if !x {
                    println!("{} fallo emisor: quería «{}», dio {:?}", spec.short, c.emisor, f.emisor);
                }
                e += x as usize;
                d += y as usize;
                a += z as usize;
                used += model as usize;
            }
            let n = cases.len();
            println!(
                "EVAL facturas {}: emisor {e}/{n} · fecha {d}/{n} · importe {a}/{n} · modelo usado {used} veces · {:.1}s por factura",
                spec.short,
                t0.elapsed().as_secs_f32() / n as f32
            );
            llm.server.stop();
            assert!(e * 10 >= n * 8, "el emisor debe acertar al menos el 80%");
        }
    }
}
