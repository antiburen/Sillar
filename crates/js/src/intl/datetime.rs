//! `Intl.DateTimeFormat`, sobre las fechas de `sillar_intl::datetime`: las opciones y las zonas horarias.
//!
//! Zonas horarias: la local es la tabla de cambios que el anfitrion dio a `Date`, con el nombre
//! IANA que da con ella; sin nombre, se deduce uno de la tabla. Ademas se admiten UTC, los
//! desplazamientos fijos y un grupo corto de zonas IANA cuyas reglas actuales se conocen (las
//! de la Union Europea, las de Estados Unidos y Canada y varias sin cambio de hora); sus fechas
//! antiguas se calculan con la regla actual. El resto de zonas IANA da RangeError.

use super::data;
use super::zones;
use super::*;
use crate::builtins::date::{days_from_civil, fields, offset_in, table_end, time_clip};
pub(crate) use sillar_intl::datetime::default_hour_cycle;
pub(crate) use sillar_intl::datetime::{DateFormat, Skeleton, Want, Zone, ZoneClock, offset_name, skeleton};
use sillar_intl::datetime::{MS_DAY, Tok, rule_span, tokenize, zone_groups};

impl Runtime {
    /// El nombre de la zona local.
    pub(crate) fn local_zone_name(&self) -> String {
        self.local_zone().3
    }

    /// Firma de la zona local: (estandar, verano, regla) y su nombre.
    fn local_zone(&self) -> (i32, i32, u8, String) {
        let minutes = |t: f64| self.tz_secs_at(t) / 60;
        let (std, dst, rule) = if self.tz_table.is_empty() {
            (self.tz_offset_min, self.tz_offset_min, b'-')
        } else {
            // Una tabla con su historia dice hasta donde llega: las reglas que cuentan son las de hoy.
            let mid = if table_end(&self.tz_table).is_some() { self.now_ms() } else { self.tz_table[self.tz_table.len() / 2].0 as f64 };
            let year = fields(mid)[0];
            let (from, to) = (days_from_civil(year, 1.0, 1.0) * MS_DAY, days_from_civil(year + 1.0, 1.0, 1.0) * MS_DAY);
            let changes: Vec<f64> = self.tz_table.iter().map(|c| c.0 as f64).filter(|t| *t > from && *t < to).collect();
            let (a, b) = (minutes(from + 15.0 * MS_DAY), minutes(from + 196.0 * MS_DAY));
            if changes.is_empty() && a == b {
                (a, a, b'-')
            } else {
                let (std, dst) = (a.min(b), a.max(b));
                let rule = b"EU".iter().copied().find(|r| {
                    let (s, e) = rule_span(*r, std, dst, year);
                    changes.len() == 2 && changes[0] == s && changes[1] == e
                });
                (std, dst, rule.unwrap_or(b'?'))
            }
        };
        if !self.tz_name.is_empty() {
            return (std, dst, rule, self.tz_name.clone());
        }
        let name = match zone_groups().find(|g| (g.0, g.1, g.2) == (std, dst, rule)) {
            Some(g) => g.3.split(' ').next().unwrap_or("UTC").to_string(),
            None if rule == b'-' && std % 60 == 0 => format!("Etc/GMT{}{}", if std > 0 { '-' } else { '+' }, std.abs() / 60),
            None if rule == b'-' => offset_name(std),
            None => "Etc/Unknown".to_string(),
        };
        (std, dst, rule, name)
    }
}

impl ZoneClock for Runtime {
    /// Segundos al este de UTC de `zone` en `t`.
    fn zone_offset(&self, zone: Zone, t: f64) -> i32 {
        match zone {
            Zone::Utc => 0,
            Zone::Offset(m) => m * 60,
            Zone::Local => self.tz_secs_at(t),
            Zone::Rule(std, dst, rule) => {
                let (s, e) = rule_span(rule, std, dst, fields(t)[0]);
                if t >= s && t < e { dst * 60 } else { std * 60 }
            }
            Zone::Table(i) => self.zones.get(usize::from(i)).map_or(0, |z| offset_in(&z.changes, t)),
        }
    }
    /// Desplazamiento estandar (sin horario de verano) de la zona en torno a `t`.
    fn zone_standard(&self, zone: Zone, t: f64) -> i32 {
        match zone {
            Zone::Local | Zone::Table(_) => {
                let from = days_from_civil(fields(t)[0], 1.0, 1.0) * MS_DAY;
                self.zone_offset(zone, from + 15.0 * MS_DAY).min(self.zone_offset(zone, from + 196.0 * MS_DAY))
            }
            Zone::Rule(std, ..) => std * 60,
            z => self.zone_offset(z, t),
        }
    }
}

/// Zonas que acepta `timeZone`, con su nombre canonico.
pub(crate) fn supported_zones(rt: &Runtime) -> Vec<String> {
    // Con las reglas de todas, las de CLDR, como Chrome.
    if zones::has_source() {
        let t = data::table("tzcanon");
        return (0..t.len()).map(|i| t.s(i).to_string()).collect();
    }
    let mut out = vec!["UTC".to_string(), rt.local_zone().3];
    for (i, g) in zone_groups().enumerate() {
        if i > 0 {
            out.extend(g.3.split(' ').map(str::to_string));
        }
    }
    out.extend((1..=12).map(|h| format!("Etc/GMT+{h}")));
    out.extend((1..=14).map(|h| format!("Etc/GMT-{h}")));
    out.retain(|z| z != "Etc/Unknown" && !z.starts_with(['+', '-']));
    out
}

/// Interpreta la opcion `timeZone`.
pub(crate) fn parse_zone(rt: &mut Runtime, tz: &str) -> Option<(Zone, String)> {
    if tz.starts_with(['+', '-']) {
        return parse_offset(tz);
    }
    let local = rt.local_zone();
    let Some((canonical, iana)) = zones::zone_id(tz) else {
        // Sin horario en CLDR: la local que se dedujo sin nombre del sistema.
        return tz.eq_ignore_ascii_case(&local.3).then_some((Zone::Local, local.3));
    };
    let name = canonical.to_string();
    if canonical == "UTC" {
        return Some((Zone::Utc, name));
    }
    if let Some(minutes) = zones::fixed_minutes(canonical) {
        return Some((Zone::Offset(minutes), name));
    }
    if zones::zone_id(&local.3).is_some_and(|z| z.0 == canonical) {
        return Some((Zone::Local, name));
    }
    if zones::zone_rules(rt, tz).is_some()
        && let Some(i) = rt.zones.iter().position(|z| z.canonical == canonical)
    {
        return Some((Zone::Table(i as u16), name));
    }
    // Sin quien sepa las reglas, las de hoy de las zonas conocidas.
    for (std, dst, rule, names) in zone_groups() {
        if names.split(' ').any(|n| n.eq_ignore_ascii_case(canonical) || n.eq_ignore_ascii_case(iana)) {
            let zone = if (std, dst, rule) == (local.0, local.1, local.2) {
                Zone::Local
            } else if rule == b'-' {
                Zone::Offset(std)
            } else {
                Zone::Rule(std, dst, rule)
            };
            return Some((zone, name));
        }
    }
    None
}

/// Un desplazamiento fijo escrito como `+05:30`, `-0800` o `+01`.
fn parse_offset(tz: &str) -> Option<(Zone, String)> {
    let b = tz.as_bytes();
    let digits = match b.len() {
        3 => [b[1], b[2], b'0', b'0'],
        5 => [b[1], b[2], b[3], b[4]],
        6 if b[3] == b':' => [b[1], b[2], b[4], b[5]],
        _ => return None,
    };
    if !digits.iter().all(|c| c.is_ascii_digit()) {
        return None;
    }
    let (h, m) = (((digits[0] - b'0') * 10 + digits[1] - b'0') as i32, ((digits[2] - b'0') * 10 + digits[3] - b'0') as i32);
    if h > 23 || m > 59 {
        return None;
    }
    let min = (h * 60 + m) * if b[0] == b'-' { -1 } else { 1 };
    Some((Zone::Offset(min), offset_name(min)))
}

const STYLES: [&str; 4] = ["full", "long", "medium", "short"];

/// CreateDateTimeFormat. `required` y `defaults`: 0 fecha, 1 hora, 2 cualquiera o todo.
pub(crate) fn create(rt: &mut Runtime, locales: Value, options: Value, required: u8, defaults: u8) -> Res<DateFormat> {
    create_in(rt, locales, options, required, defaults, None)
}

/// [`create`] con la zona de una fecha de `Temporal`, que las opciones no pueden cambiar.
pub(crate) fn create_in(rt: &mut Runtime, locales: Value, options: Value, required: u8, defaults: u8, fixed: Option<(Zone, String)>) -> Res<DateFormat> {
    let requested = rt.canonical_locales(locales)?;
    let o = rt.coerce_opts(options)?;
    rt.opt_matcher(o)?;
    let calendar = rt.opt_string(o, "calendar")?;
    if let Some(c) = &calendar
        && !locale::is_type(c)
    {
        return Err(rt.range_err("Invalid calendar"));
    }
    let nu = rt.opt_string(o, "numberingSystem")?;
    if let Some(n) = &nu
        && !locale::is_type(n)
    {
        return Err(rt.range_err("Invalid numberingSystem"));
    }
    let hour12 = rt.opt_bool(o, "hour12")?;
    let mut hc_opt = rt.opt_enum(o, "hourCycle", &["h11", "h12", "h23", "h24"])?.map(str::to_string);
    if hour12.is_some() {
        hc_opt = None;
    }
    let mut keys = [
        KeyReq::new("ca", &["gregory", "iso8601"], calendar.map(|c| c.to_ascii_lowercase())),
        KeyReq::new("hc", &["", "h11", "h12", "h23", "h24"], hc_opt),
        KeyReq::new("nu", &["latn"], nu),
    ];
    let r = rt.resolve_locale(&requested, &mut keys);
    let tz = rt.opt_get(o, "timeZone")?;
    let (zone, zone_name) = if let Some(fixed) = fixed {
        if !tz.is_undefined() {
            return Err(rt.type_err("timeZone option cannot be used with a Temporal.ZonedDateTime"));
        }
        fixed
    } else if tz.is_undefined() {
        (Zone::Local, rt.local_zone().3)
    } else {
        let s = rt.to_rust_string(tz)?;
        match parse_zone(rt, &s) {
            Some(z) => z,
            None => return Err(rt.range_err(&format!("Invalid time zone specified: {}", s.chars().take(48).collect::<String>()))),
        }
    };
    let mut w = Want::default();
    let narrow = ["narrow", "short", "long"];
    let num = ["2-digit", "numeric"];
    w.weekday = rt.opt_enum(o, "weekday", &narrow)?;
    w.era = rt.opt_enum(o, "era", &narrow)?;
    w.year = rt.opt_enum(o, "year", &num)?;
    w.month = rt.opt_enum(o, "month", &["2-digit", "numeric", "narrow", "short", "long"])?;
    w.day = rt.opt_enum(o, "day", &num)?;
    w.day_period = rt.opt_enum(o, "dayPeriod", &narrow)?;
    w.hour = rt.opt_enum(o, "hour", &num)?;
    w.minute = rt.opt_enum(o, "minute", &num)?;
    w.second = rt.opt_enum(o, "second", &num)?;
    w.fraction = rt.opt_num(o, "fractionalSecondDigits", 1.0, 3.0)?.map(|n| n as u32);
    w.zone_name = rt.opt_enum(o, "timeZoneName", &["short", "long", "shortOffset", "longOffset", "shortGeneric", "longGeneric"])?;
    rt.opt_enum(o, "formatMatcher", &["basic", "best fit"])?;
    let date_style = rt.opt_enum(o, "dateStyle", &STYLES)?;
    let time_style = rt.opt_enum(o, "timeStyle", &STYLES)?;
    let asked = w.clone();
    let explicit = w.weekday.is_some()
        || w.era.is_some()
        || w.year.is_some()
        || w.month.is_some()
        || w.day.is_some()
        || w.day_period.is_some()
        || w.hour.is_some()
        || w.minute.is_some()
        || w.second.is_some()
        || w.fraction.is_some()
        || w.zone_name.is_some();
    if date_style.is_some() || time_style.is_some() {
        if explicit {
            return Err(rt.type_err("Can't set option when dateStyle or timeStyle is used"));
        }
        if (required == 0 && time_style.is_some()) || (required == 1 && date_style.is_some()) {
            return Err(rt.type_err("Invalid option : dateStyle or timeStyle"));
        }
    } else {
        let mut need = true;
        if matches!(required, 0 | 2) && (w.weekday.is_some() || w.year.is_some() || w.month.is_some() || w.day.is_some()) {
            need = false;
        }
        if matches!(required, 1 | 2) && (w.day_period.is_some() || w.hour.is_some() || w.minute.is_some() || w.second.is_some() || w.fraction.is_some()) {
            need = false;
        }
        if need && matches!(defaults, 0 | 2) {
            w.year = Some("numeric");
            w.month = Some("numeric");
            w.day = Some("numeric");
        }
        if need && matches!(defaults, 1 | 2) {
            w.hour = Some("numeric");
            w.minute = Some("numeric");
            w.second = Some("numeric");
        }
    }
    let hour_default = {
        let locale_default = default_hour_cycle(&r.lang, &r.region);
        match hour12 {
            Some(true) => {
                if locale_default == "h11" {
                    "h11"
                } else {
                    "h12"
                }
            }
            Some(false) => {
                if locale_default == "h24" {
                    "h24"
                } else {
                    "h23"
                }
            }
            None if keys[1].value.is_empty() => locale_default,
            None => keys[1].value,
        }
    };
    let hour_cycle = (w.hour.is_some() || time_style.is_some()).then_some(hour_default);
    let mut locale = r.locale.clone();
    if hour12.is_some()
        && let Some(mut t) = locale::Tag::parse(&locale)
    {
        // `hour12` anula la extension `hc`.
        t.kw.retain(|k| k.0 != "hc");
        locale = t.to_string();
    }
    let mut f = DateFormat {
        locale,
        node: r.node,
        data: r.data,
        calendar: keys[0].value,
        zone,
        zone_name,
        hour_cycle,
        hour_default,
        asked,
        date_style,
        time_style,
        want: w,
        date_pat: String::new(),
        time_pat: String::new(),
        glue: String::new(),
        range_glue: String::new(),
    };
    if date_style.is_some() || time_style.is_some() {
        f.build_from_styles();
    } else {
        f.build_from_fields();
        // La hora, los minutos y los segundos resueltos son los del patron elegido.
        for t in tokenize(&f.time_pat) {
            match t {
                Tok::Field('h' | 'H' | 'K' | 'k', n) => f.want.hour = Some(if n == 2 { "2-digit" } else { "numeric" }),
                Tok::Field('m', n) => f.want.minute = Some(if n == 2 { "2-digit" } else { "numeric" }),
                Tok::Field('s', n) => f.want.second = Some(if n == 2 { "2-digit" } else { "numeric" }),
                _ => {}
            }
        }
    }
    Ok(f)
}

fn this_df(rt: &mut Runtime, v: Value) -> Res<Rc<DateFormat>> {
    match rt.intl_state(v) {
        Some(State::Date(d)) => Ok(d.clone()),
        _ => Err(rt.type_err("Intl.DateTimeFormat method called on incompatible receiver")),
    }
}

fn ctor(rt: &mut Runtime, a: Args) -> Res<Value> {
    let proto = rt.proto_from_ctor(a.new_target, P::IntlDateTimeFormat)?;
    let f = create(rt, rt.arg(&a, 0), rt.arg(&a, 1), 2, 0)?;
    Ok(Value::obj(rt.intl_object(proto, State::Date(Rc::new(f)))))
}

/// Valor de tiempo de un argumento de `format`.
pub(crate) fn time_arg(rt: &mut Runtime, v: Value) -> Res<f64> {
    let t = if v.is_undefined() { rt.now_ms() } else { rt.to_number(v)? };
    let t = time_clip(t);
    if t.is_nan() {
        return Err(rt.range_err("Invalid time value"));
    }
    Ok(t)
}

fn format_bound(rt: &mut Runtime, a: Args) -> Res<Value> {
    let (_, this) = rt.fn_data(&a);
    let f = this_df(rt, this)?;
    let (f, t) = crate::temporal::format::value_arg(rt, &f, rt.arg(&a, 0))?;
    let s = join(&f.parts(rt, t));
    Ok(rt.str(&s))
}

fn format_getter(rt: &mut Runtime, a: Args) -> Res<Value> {
    this_df(rt, a.this)?;
    rt.bound_fn(a.this, 1, format_bound)
}

fn format_to_parts(rt: &mut Runtime, a: Args) -> Res<Value> {
    let f = this_df(rt, a.this)?;
    let (f, t) = crate::temporal::format::value_arg(rt, &f, rt.arg(&a, 0))?;
    let parts = f.parts(rt, t);
    rt.parts_array(&parts, None)
}

/// formatRange (0) y formatRangeToParts (1).
fn format_range(rt: &mut Runtime, a: Args) -> Res<Value> {
    let (which, _) = rt.fn_data(&a);
    let f = this_df(rt, a.this)?;
    let (s, e) = (rt.arg(&a, 0), rt.arg(&a, 1));
    if s.is_undefined() || e.is_undefined() {
        return Err(rt.type_err("startDate and endDate are required"));
    }
    let (f, x, y) = crate::temporal::format::range_args(rt, &f, s, e)?;
    let (parts, src) = f.range_parts(rt, x, y);
    if which == 0 { Ok(rt.str(&join(&parts))) } else { rt.parts_array(&parts, Some(("source", &src))) }
}

fn resolved_options(rt: &mut Runtime, a: Args) -> Res<Value> {
    let f = this_df(rt, a.this)?;
    let s = |rt: &mut Runtime, v: Option<&str>| match v {
        Some(v) => rt.str(v),
        None => Value::UNDEFINED,
    };
    let mut props =
        vec![("locale", rt.str(&f.locale)), ("calendar", rt.str(f.calendar)), ("numberingSystem", rt.str("latn")), ("timeZone", rt.str(&f.zone_name))];
    if let Some(hc) = f.hour_cycle {
        props.push(("hourCycle", rt.str(hc)));
        props.push(("hour12", Value::boolean(matches!(hc, "h11" | "h12"))));
    }
    if f.date_style.is_none() && f.time_style.is_none() {
        let w = &f.want;
        for (k, v) in [
            ("weekday", w.weekday),
            ("era", w.era),
            ("year", w.year),
            ("month", w.month),
            ("day", w.day),
            ("dayPeriod", w.day_period),
            ("hour", w.hour),
            ("minute", w.minute),
            ("second", w.second),
        ] {
            props.push((k, s(rt, v)));
        }
        if let Some(n) = w.fraction {
            props.push(("fractionalSecondDigits", Value::number(n as f64)));
        }
        props.push(("timeZoneName", s(rt, w.zone_name)));
    }
    props.push(("dateStyle", s(rt, f.date_style)));
    props.push(("timeStyle", s(rt, f.time_style)));
    rt.plain(&props)
}

/// Nombre largo de la zona local en `t`, en el idioma por defecto: el que Chrome pone entre
/// parentesis en `Date.prototype.toString` ("hora estandar de Europa central"). Sin nombre en los
/// datos, `GMT+hh:mm`. Se guarda por desplazamiento.
pub(crate) fn local_zone_label(rt: &mut Runtime, t: f64) -> String {
    let off = rt.tz_secs_at(t);
    if let Some((_, s)) = rt.tz_labels.iter().find(|(o, _)| *o == off) {
        return s.clone();
    }
    let long = rt.str("long");
    let found = rt.plain(&[("timeZoneName", long)]).and_then(|o| create(rt, Value::UNDEFINED, o, 2, 2)).ok();
    let label =
        found.and_then(|f| f.parts(rt, t).into_iter().find(|p| p.0 == "timeZoneName").map(|p| p.1)).unwrap_or_else(|| format!("GMT{}", offset_name(off / 60)));
    if rt.tz_labels.len() < 8 {
        rt.tz_labels.push((off, label.clone()));
    }
    label
}

/// `Date.prototype.toLocaleString` (2), `toLocaleDateString` (0) y `toLocaleTimeString` (1).
pub(crate) fn to_locale_string(rt: &mut Runtime, t: f64, locales: Value, options: Value, what: u8) -> Res<Value> {
    let f = rt.intl_cached(what, locales, options, |rt, l, o| create(rt, l, o, what, what))?;
    let s = join(&f.parts(rt, t));
    Ok(rt.str(&s))
}

pub(super) fn init(rt: &mut Runtime, intl: ObjId) {
    let p = rt.proto(P::IntlDateTimeFormat);
    rt.intl_ctor(intl, "DateTimeFormat", 0, ctor, p);
    rt.getter(p, "format", format_getter);
    rt.method(p, "formatToParts", 1, format_to_parts);
    rt.method_magic(p, "formatRange", 2, format_range, 0);
    rt.method_magic(p, "formatRangeToParts", 2, format_range, 1);
    rt.method(p, "resolvedOptions", 0, resolved_options);
    rt.tag(p, "Intl.DateTimeFormat");
}
