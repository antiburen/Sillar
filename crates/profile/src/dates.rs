//! Fechas civiles, en UTC y en la hora local del equipo.

/// Fecha civil (UTC) de un instante Unix: (ano, mes, dia, hora, minuto).
pub fn civil(ts: i64) -> (i64, u32, u32, u32, u32) {
    let days = ts.div_euclid(86_400);
    let secs = ts.rem_euclid(86_400);
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    let y = yoe + era * 400 + i64::from(m <= 2);
    (y, m, d, (secs / 3600) as u32, ((secs % 3600) / 60) as u32)
}

/// Segundos que se suman a un instante UTC para tener la hora local, con el horario de
/// verano que corresponda a ese instante. Se recuerdan por cuartos de hora durante un minuto:
/// una pagina consulta muchos instantes seguidos.
pub fn local_offset(ts: i64) -> i64 {
    use std::cell::RefCell;
    use std::collections::HashMap;
    thread_local! {
        static CACHE: RefCell<(Option<std::time::Instant>, HashMap<i64, i64>)> = RefCell::new((None, HashMap::new()));
    }
    let key = ts.div_euclid(900);
    CACHE.with(|c| {
        let mut c = c.borrow_mut();
        if c.0.is_none_or(|t| t.elapsed().as_secs() >= 60) || c.1.len() >= 4096 {
            *c = (Some(std::time::Instant::now()), HashMap::new());
        }
        *c.1.entry(key).or_insert_with(|| sillar_sys::time::offsets_at(ts.saturating_mul(1000)).map_or(0, |o| i64::from(o.total_minutes) * 60))
    })
}

/// Fecha civil en la hora local de Windows: (ano, mes, dia, hora, minuto).
pub fn local_civil(ts: i64) -> (i64, u32, u32, u32, u32) {
    civil(ts.saturating_add(local_offset(ts)))
}

/// Dia local de un instante, contado desde 1970-01-01.
pub fn local_day(ts: i64) -> i64 {
    ts.saturating_add(local_offset(ts)).div_euclid(86_400)
}
