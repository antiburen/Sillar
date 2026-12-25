//! Lo que es habitual en cada region e idioma (datos de CLDR): calendarios, colaciones, cifras, sentido de la
//! escritura y la semana. Zonas, calendarios y escrituras van en `data/locale_info.txt` (`tools/gen_locale_info.py`).

use crate::data;
use crate::locale::Tag;

const DATA: &str = include_str!("../data/locale_info.txt");

/// Regiones donde el arabe usa sus propias cifras.
const ARABIC_DIGITS: &str = "BH DJ EG ER IL IQ JO KM KW LB MR OM PS QA SA SD SO SS SY TD YE";

const DAYS: [&str; 7] = ["mon", "tue", "wed", "thu", "fri", "sat", "sun"];

pub fn region_list(kind: &str, region: &str) -> Option<&'static str> {
    DATA.lines().find_map(|l| l.strip_prefix(kind)?.strip_prefix(' ')?.strip_prefix(region)?.strip_prefix(' '))
}

pub fn script_list(kind: &str) -> &'static str {
    DATA.lines().find_map(|l| l.strip_prefix(kind)?.strip_prefix(' ')).unwrap_or("")
}

fn is_region_code(r: &str) -> bool {
    (r.len() == 2 && r.bytes().all(|b| b.is_ascii_alphabetic())) || (r.len() == 3 && r.bytes().all(|b| b.is_ascii_digit()))
}

/// La region cuyos usos se siguen: la de `rg`, la de la etiqueta, la de la subdivision `sd`, la
/// mas probable o el mundo.
pub fn region_of(t: &Tag) -> String {
    if let Some(r) = t.keyword("rg").and_then(|v| v.strip_suffix("zzzz"))
        && is_region_code(r)
    {
        return r.to_ascii_uppercase();
    }
    if !t.region.is_empty() {
        return t.region.clone();
    }
    if let Some(r) = t.keyword("sd").and_then(|v| v.get(..2))
        && is_region_code(r)
    {
        return r.to_ascii_uppercase();
    }
    let mut max = t.clone();
    max.maximize();
    if max.region.is_empty() { "001".to_string() } else { max.region }
}

pub fn collations(lang: &str) -> &'static str {
    match lang {
        "ar" => "compat emoji eor",
        "de" => "emoji eor phonebk",
        "es" => "emoji eor trad",
        "ja" => "emoji eor unihan",
        "ko" => "emoji eor searchjl unihan",
        "zh" => "emoji eor pinyin stroke zhuyin",
        _ => "emoji eor",
    }
}

/// El sistema de cifras habitual.
pub fn numbering(t: &Tag) -> &'static str {
    let region = region_of(t);
    match (t.lang.as_str(), region.as_str()) {
        ("bn", _) => "beng",
        ("fa", _) => "arabext",
        ("mr", _) => "deva",
        // El arabe sin region escrita usa las cifras latinas.
        ("ar", r) if !t.region.is_empty() && ARABIC_DIGITS.split(' ').any(|a| a == r) => "arab",
        ("ur", "IN") | ("pa", "PK") | ("uz", "AF") => "arabext",
        _ => "latn",
    }
}

/// El dia de la semana como numero: 1 es lunes y 7 domingo.
pub fn day_number(name: &str) -> Option<i32> {
    DAYS.iter().position(|d| *d == name).map(|i| i as i32 + 1)
}

/// `firstDayOfWeek` tal como se admite en las opciones: tambien `0` a `7`.
pub fn weekday_name(value: &str) -> &str {
    match value {
        "0" | "7" => "sun",
        "1" => "mon",
        "2" => "tue",
        "3" => "wed",
        "4" => "thu",
        "5" => "fri",
        "6" => "sat",
        other => other,
    }
}

/// Primer dia y dias de fin de semana.
pub fn week(t: &Tag) -> (i32, Vec<i32>) {
    let region = region_of(t);
    let day = |table: &str| {
        let d = data::table(table);
        d.get_str(&region).or(d.get_str("001")).and_then(day_number).unwrap_or(1)
    };
    let first = t.keyword("fw").and_then(day_number).unwrap_or_else(|| day("week.first"));
    let (start, end) = (day("week.start"), day("week.end"));
    let mut weekend: Vec<i32> = (0..7).map(|i| (start - 1 + i) % 7 + 1).take((end - start).rem_euclid(7) as usize + 1).collect();
    weekend.sort_unstable();
    (first, weekend)
}
