//! Lo que `Intl.Locale` cuenta de su region e idioma: `getCalendars`, `getCollations`,
//! `getHourCycles`, `getNumberingSystems`, `getTimeZones`, `getTextInfo` y `getWeekInfo`.
//!
//! Son datos de CLDR sobre lo que es habitual en cada sitio (`sillar_intl::locale_info`); no dicen lo que
//! `Intl.Collator` o `Intl.NumberFormat` saben hacer (su `resolvedOptions()` lo dice).

use super::locale::Tag;
use super::*;
pub(super) use sillar_intl::locale_info::weekday_name;
use sillar_intl::locale_info::{collations, numbering, region_list, region_of, script_list, week};

/// Array con las palabras de `items`; una cadena vacia es un elemento (la clave sin valor).
fn list(rt: &mut Runtime, items: &str) -> Value {
    let v: Vec<Value> = items.split(' ').map(|s| rt.str(s)).collect();
    Value::obj(rt.new_array(v))
}

fn object(rt: &mut Runtime, props: &[(&str, Value)]) -> Res<Value> {
    let o = rt.new_object();
    for (name, value) in props {
        let key = rt.key(name);
        rt.create_data(o, key, *value)?;
    }
    Ok(Value::obj(o))
}

/// Los metodos `get*`, en el orden de [`NAMES`].
pub(super) const NAMES: [&str; 7] = ["getCalendars", "getCollations", "getHourCycles", "getNumberingSystems", "getTextInfo", "getTimeZones", "getWeekInfo"];

pub(super) fn info(rt: &mut Runtime, which: i32, t: &Tag) -> Res<Value> {
    Ok(match which {
        0 => match t.keyword("ca") {
            Some(c) => list(rt, c),
            None => list(rt, region_list("ca", &region_of(t)).unwrap_or("gregory")),
        },
        1 => list(rt, t.keyword("co").unwrap_or_else(|| collations(&t.lang))),
        2 => match t.keyword("hc") {
            Some(c) => list(rt, c),
            None => list(rt, datetime::default_hour_cycle(&t.lang, &region_of(t))),
        },
        3 => list(rt, t.keyword("nu").unwrap_or_else(|| numbering(t))),
        4 => {
            let mut max = t.clone();
            if max.script.is_empty() {
                max.maximize();
            }
            // Sin escritura, o con una de sentido desconocido, no hay direccion.
            let direction = match ["ltr", "rtl"].into_iter().find(|d| script_list(d).split(' ').any(|s| s == max.script)) {
                Some(d) => rt.str(d),
                None => Value::UNDEFINED,
            };
            object(rt, &[("direction", direction)])?
        }
        5 if t.region.is_empty() => Value::UNDEFINED,
        5 => match region_list("tz", &t.region) {
            Some(zones) => list(rt, zones),
            None => Value::obj(rt.new_array(Vec::new())),
        },
        _ => {
            let (first, weekend) = week(t);
            let days = weekend.into_iter().map(Value::int).collect();
            let weekend = Value::obj(rt.new_array(days));
            object(rt, &[("firstDay", Value::int(first)), ("weekend", weekend)])?
        }
    })
}
