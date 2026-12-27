//! `Temporal`: lo que ve el script a traves del motor. La logica tiene sus pruebas en
//! `sillar-temporal` y la conformidad se mide con test262.
#![forbid(unsafe_code)]

mod common;
use common::{check, ev_in, runtime};
use sillar_js::Runtime;

/// Europa central de 2023 a 2026, calculada hasta el final de 2026, como la zona del usuario.
fn madrid() -> Runtime {
    // Segundos desde 1970 de la 01:00 UTC del dia de cada cambio.
    let changes = [
        (1_667_091_600, 1),
        (1_679_792_400, 2),
        (1_698_541_200, 1),
        (1_711_846_800, 2),
        (1_729_990_800, 1),
        (1_743_296_400, 2),
        (1_761_440_400, 1),
        (1_774_746_000, 2),
        (1_792_890_000, 1),
        (1_798_678_800, 1),
    ];
    let table: Vec<(i64, i32)> = changes.iter().map(|&(s, h)| (s * 1000, h * 3600)).collect();
    let mut rt = runtime();
    rt.set_timezone_seconds(&table);
    rt.set_timezone_name("Europe/Madrid");
    rt
}

#[test]
fn las_clases_estan_y_calculan() {
    check(&[
        (
            "Object.keys(Temporal).length + ' ' + Object.getOwnPropertyNames(Temporal).join()",
            "0 Now,PlainDate,PlainTime,PlainDateTime,ZonedDateTime,Duration,Instant,PlainYearMonth,PlainMonthDay",
        ),
        ("var d = Object.getOwnPropertyDescriptor(globalThis, 'Temporal'); [d.writable, d.enumerable, d.configurable].join()", "true,false,true"),
        ("String(Temporal) + Object.prototype.toString.call(Temporal.Now)", "[object Temporal][object Temporal.Now]"),
        ("String(Temporal.PlainDate.from('2024-01-31').add({ months: 1 }))", "2024-02-29"),
        ("String(Temporal.PlainDate.from('2024-03-05').since('2023-01-01', { largestUnit: 'years' }))", "P1Y2M4D"),
        ("String(Temporal.Duration.from('PT36H').round({ largestUnit: 'days' }))", "P1DT12H"),
        ("Temporal.Duration.from({ months: 1 }).total({ unit: 'days', relativeTo: '2024-02-01' })", "29"),
        ("String(new Temporal.Instant(1n).add({ nanoseconds: 1 }).epochNanoseconds)", "2"),
        ("String(new Temporal.PlainDateTime(2024, 3, 5, 6, 7, 8, 9, 10, 11).round('minute'))", "2024-03-05T06:07:00"),
        ("Temporal.PlainDate.from('2024-03-05').withCalendar('japanese').era", "reiwa"),
        ("String(Temporal.PlainDate.from({ calendar: 'hebrew', year: 5784, monthCode: 'M05L', day: 1 }))", "2024-02-10[u-ca=hebrew]"),
        ("String(new Date(1234).toTemporalInstant())", "1970-01-01T00:00:01.234Z"),
        ("JSON.stringify([new Temporal.PlainTime(1, 2), new Temporal.PlainYearMonth(2024, 3)])", "[\"01:02:00\",\"2024-03\"]"),
    ]);
}

#[test]
fn receptores_conversiones_y_errores() {
    check(&[
        ("Temporal.PlainDate()", "TypeError: Method invoked on an object that is not Temporal.PlainDate."),
        ("Temporal.PlainDate.prototype.add.call({}, 'P1D')", "TypeError: Method Temporal.PlainDate.prototype.add called on incompatible receiver #<Object>"),
        (
            "new Temporal.PlainDate(2024, 1, 1) < 1",
            "TypeError: Do not use Temporal.PlainDate.prototype.valueOf; use Temporal.PlainDate.prototype.compare for comparison.",
        ),
        ("new Temporal.PlainDate(2024, 13, 1)", "RangeError: invalid ISO date"),
        ("Temporal.PlainDate.from(1)", "TypeError: argument must be an object or a string"),
        // Un calendario sin soporte no se aproxima con otro.
        ("Temporal.PlainDate.from('2024-01-01[u-ca=chinese]')", "RangeError: unknown or unsupported calendar"),
        ("Temporal.Now.zonedDateTimeISO('Mars/Base')", "RangeError: unknown time zone"),
        // La excepcion de un accesor del argumento sale tal cual.
        ("Temporal.PlainDate.from({ get day() { throw new SyntaxError('mio') } })", "SyntaxError: mio"),
        // Una subclase conserva su prototipo.
        ("class D extends Temporal.PlainDate { get x() { return this.day } } new D(2024, 1, 7).x", "7"),
    ]);
}

#[test]
fn la_zona_del_usuario_sale_de_la_tabla_de_date() {
    let mut rt = madrid();
    for (src, want) in [
        ("Temporal.Now.timeZoneId()", "Europe/Madrid"),
        ("String(Temporal.Instant.from('2024-03-31T12:00Z').toZonedDateTimeISO('Europe/Madrid'))", "2024-03-31T14:00:00+02:00[Europe/Madrid]"),
        ("Temporal.ZonedDateTime.from('2024-03-31T12:00[europe/madrid]').hoursInDay", "23"),
        ("String(Temporal.ZonedDateTime.from('2024-03-30T02:30[Europe/Madrid]').add({ days: 1 }))", "2024-03-31T03:30:00+02:00[Europe/Madrid]"),
        ("Temporal.PlainDateTime.from('2024-10-27T02:30').toZonedDateTime('Europe/Madrid', { disambiguation: 'later' }).offset", "+01:00"),
        // Mas alla de la tabla, las reglas del ultimo ano con el mismo calendario.
        ("Temporal.ZonedDateTime.from('2031-07-01T00:00[Europe/Madrid]').offset", "+02:00"),
        ("Temporal.Instant.from('2024-07-01T00:00Z').toLocaleString('en-US')", "7/1/2024, 2:00:00 AM"),
        ("Temporal.ZonedDateTime.from('2024-07-01T12:00[Europe/Madrid]').toLocaleString('en-US')", "7/1/2024, 12:00:00 PM GMT+2"),
    ] {
        assert_eq!(ev_in(&mut rt, src), want, "{src}");
    }
}

#[test]
fn intl_formatea_los_objetos_de_temporal() {
    check(&[
        ("new Temporal.PlainDate(2024, 3, 5, 'gregory').toLocaleString('en-US')", "3/5/2024"),
        ("new Temporal.PlainTime(13, 2, 3).toLocaleString('en-US')", "1:02:03 PM"),
        (
            "new Temporal.PlainDateTime(2024, 3, 5, 6, 7).toLocaleString('en-US', { dateStyle: 'full', timeStyle: 'full' })",
            "Tuesday, March 5, 2024 at 6:07:00 AM",
        ),
        ("new Temporal.PlainYearMonth(2024, 3, 'gregory').toLocaleString('en-US', { dateStyle: 'long' })", "March 2024"),
        ("new Temporal.PlainMonthDay(3, 5, 'gregory').toLocaleString('en-US', { dateStyle: 'short' })", "3/5"),
        ("new Intl.DateTimeFormat('en-US', { timeZone: 'UTC' }).format(new Temporal.PlainDate(2024, 3, 5))", "3/5/2024"),
        ("new Intl.DateTimeFormat('en-US', { month: 'long', hour: 'numeric' }).format(new Temporal.PlainDate(2024, 3, 5))", "March"),
        ("new Intl.DateTimeFormat('en-US', { hour: 'numeric' }).format(new Temporal.PlainDate(2024, 3, 5))", "TypeError: Invalid argument for Temporal object"),
        (
            "new Intl.DateTimeFormat('en-US').formatRange(new Temporal.PlainDate(2024, 3, 5), new Temporal.PlainTime())",
            "TypeError: startDate and endDate must be of the same type",
        ),
        ("new Temporal.PlainYearMonth(2024, 3).toLocaleString('en-US')", "RangeError: Calendar iso8601 does not match the formatter's calendar gregory"),
        ("Temporal.Duration.from('P1DT5H6M7S').toLocaleString('en-US')", "1 day, 5 hr, 6 min, 7 sec"),
        ("new Intl.DurationFormat('en-US').format('PT1H30M')", "1 hr, 30 min"),
        ("new Intl.DurationFormat('en-US').format('x')", "RangeError: Invalid duration string"),
    ]);
}

#[test]
fn cada_realm_tiene_el_suyo() {
    let mut rt = runtime();
    let other = rt.create_realm().unwrap();
    let home = rt.enter_realm(other).unwrap();
    let ctor = rt.eval("Temporal.PlainDate", "a.js").unwrap();
    let root = rt.root(ctor);
    rt.enter_realm(home);
    let global = rt.global_object();
    let ctor = root.get(&rt);
    rt.set_property(global, "Ajena", ctor).unwrap();
    assert_eq!(ev_in(&mut rt, "Ajena !== Temporal.PlainDate"), "true");
    assert_eq!(ev_in(&mut rt, "Object.getPrototypeOf(new Ajena(2024, 1, 1)) === Ajena.prototype"), "true");
    // Sin `prototype` propio, el intrinseco del realm de `new_target`, aunque no lo hubiera usado.
    assert_eq!(
        ev_in(
            &mut rt,
            "var f = function () {}; f.prototype = 1; Object.getPrototypeOf(Reflect.construct(Temporal.Instant, [0n], f)) === Temporal.Instant.prototype"
        ),
        "true"
    );
}

#[test]
fn entradas_hostiles_acotadas() {
    check(&[
        ("Temporal.PlainDate.from('2024-01-01[' + 'a='.repeat(1e6) + ']')", "RangeError: invalid date string"),
        ("Temporal.PlainDate.from({ year: 1e300, month: 1, day: 1 })", "RangeError: date is outside of supported range"),
        ("Temporal.PlainDate.from({ calendar: 'hebrew', year: 1e15, monthCode: 'M01', day: 1 })", "RangeError: date is outside of supported range"),
        ("new Temporal.PlainDate(2024, 1, 1).add({ years: 4294967295 })", "RangeError: date is outside of supported range"),
        ("new Temporal.PlainDate(2024, 1, 1).add({ days: 1e15 })", "RangeError: invalid duration"),
        ("new Temporal.PlainDate(-271821, 4, 19).until('+275760-09-13', { largestUnit: 'months' }).months", "6570976"),
        ("new Temporal.Instant(0n).round({ smallestUnit: 'nanosecond', roundingIncrement: 1e9 + 1 })", "RangeError: roundingIncrement is out of range"),
        ("new Temporal.Instant(10n ** 100n)", "RangeError: instant is outside of supported range"),
    ]);
}

/// Verano de 2026: del 29 de marzo al 25 de octubre.
fn source(name: &str) -> Option<Vec<(i64, i32)>> {
    match name {
        "Europe/Paris" => Some(vec![(0, 3_600), (1_774_746_000_000, 7_200), (1_792_890_000_000, 3_600)]),
        "Asia/Calcutta" => Some(vec![(0, 19_800)]),
        _ => None,
    }
}

#[test]
fn las_demas_zonas_salen_de_quien_incrusta_el_motor() {
    sillar_js::set_zone_rules(source);
    let mut rt = madrid();
    for (src, want) in [
        ("String(Temporal.Instant.from('2026-07-01T00:00Z').toZonedDateTimeISO('europe/paris'))", "2026-07-01T02:00:00+02:00[Europe/Paris]"),
        ("Temporal.ZonedDateTime.from('2026-03-29T00:00[Europe/Paris]').hoursInDay", "23"),
        ("Temporal.ZonedDateTime.from('2026-01-01T00:00[Asia/Kolkata]').timeZoneId", "Asia/Kolkata"),
        ("Temporal.ZonedDateTime.from('2026-01-01T00:00[Asia/Kolkata]').equals('2026-01-01T00:00[Asia/Calcutta]')", "true"),
        ("Temporal.ZonedDateTime.from('2026-01-01T00:00[Etc/GMT+3]').offset", "-03:00"),
        ("Temporal.ZonedDateTime.from('2026-01-01T00:00[Mars/Base]')", "RangeError: unknown time zone"),
    ] {
        assert_eq!(ev_in(&mut rt, src), want, "{src}");
    }
}
