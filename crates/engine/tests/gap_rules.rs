//! Rayas de los huecos (CSS Gaps 1) en rejilla, flex y multicolumna.
#![forbid(unsafe_code)]

mod common;
use common::*;

const W: u32 = 200;
const RED: (u8, u8, u8) = (255, 0, 0);
const LIME: (u8, u8, u8) = (0, 255, 0);
const BLUE: (u8, u8, u8) = (0, 0, 255);
const WHITE: (u8, u8, u8) = (255, 255, 255);

fn loaded(body: &str) -> Test {
    let mut t = Test::scripted();
    t.load(&format!("<!DOCTYPE html><style>body {{ margin: 0 }}</style>{body}"));
    t
}

/// El color de cada punto de la pagina pintada.
fn at(t: &mut Test, points: &[(u32, u32)]) -> Vec<(u8, u8, u8)> {
    let p = raster(&t.paint(), W, W);
    points.iter().map(|&(x, y)| pixel(&p, W, x, y)).collect()
}

/// Rejilla de 3 x 3 casillas de 40px con huecos de 10px: columnas en x 40..50 y 90..100.
fn grid(rules: &str, items: &str) -> Test {
    loaded(&format!(
        "<style>#g {{ display: grid; grid-template: repeat(3, 40px) / repeat(3, 40px); gap: 10px; width: 140px; {rules} }}</style>
         <div id=g>{items}</div>"
    ))
}

#[test]
fn grid_rules_are_drawn_in_the_middle_of_each_gap() {
    let mut t = grid("column-rule: 2px solid red; row-rule: 4px solid blue", "");
    assert_eq!(at(&mut t, &[(45, 20), (95, 120), (43, 20), (47, 20)]), [RED, RED, WHITE, WHITE]);
    assert_eq!(at(&mut t, &[(20, 45), (20, 95), (135, 93), (20, 42)]), [BLUE, BLUE, BLUE, WHITE]);
    // En el cruce van las filas encima; con `rule-overlap`, las columnas.
    assert_eq!(at(&mut t, &[(45, 45)]), [BLUE]);
    t.js("g.style.ruleOverlap = 'column-over-row'");
    assert_eq!(at(&mut t, &[(45, 45), (20, 45)]), [RED, BLUE]);
}

#[test]
fn an_item_across_a_gap_breaks_the_rule_and_break_says_how() {
    let span = "<div style='grid-area: 1 / 1 / 2 / 3'></div>";
    let mut t = grid("column-rule: 2px solid red", span);
    // La primera fila la cruza el elemento; debajo la raya sigue, tambien por el cruce de filas.
    assert_eq!(at(&mut t, &[(45, 20), (45, 70), (45, 95), (95, 20), (95, 45)]), [WHITE, RED, RED, RED, RED]);
    t.js("g.style.ruleBreak = 'none'");
    assert_eq!(at(&mut t, &[(45, 20), (45, 45)]), [RED, RED]);
    t.js("g.style.ruleBreak = 'intersection'");
    assert_eq!(at(&mut t, &[(45, 20), (45, 70), (45, 95), (95, 45), (95, 70)]), [WHITE, RED, WHITE, WHITE, RED]);
}

#[test]
fn visibility_items_looks_at_the_cells_next_to_the_rule() {
    // Ocupadas: (0,0), (0,1) y (1,0).
    let items = "<div style='grid-area: 1 / 1'></div><div style='grid-area: 1 / 2'></div><div style='grid-area: 2 / 1'></div>";
    let mut t = grid("column-rule: 2px solid red", items);
    let points = [(45, 20), (45, 70), (45, 120), (95, 20), (95, 70)];
    assert_eq!(at(&mut t, &points), [RED, RED, RED, RED, RED]);
    t.js("g.style.ruleVisibilityItems = 'around'");
    assert_eq!(at(&mut t, &points), [RED, RED, WHITE, RED, WHITE]);
    t.js("g.style.ruleVisibilityItems = 'between'");
    assert_eq!(at(&mut t, &points), [RED, WHITE, WHITE, WHITE, WHITE]);
}

#[test]
fn lists_repeat_over_the_gaps() {
    let mut t = loaded(
        "<style>#g { display: grid; grid-template-columns: repeat(7, 20px); grid-template-rows: 20px; column-gap: 10px; width: 200px }</style>
         <div id=g></div>",
    );
    // Los huecos estan en 25, 55, 85, 115, 145 y 175.
    let points = [(25, 5), (55, 5), (85, 5), (115, 5), (145, 5), (175, 5)];
    t.js("g.style.columnRule = '2px solid red, 2px solid lime'");
    assert_eq!(at(&mut t, &points), [RED, LIME, RED, LIME, RED, LIME]);
    t.js("g.style.columnRule = 'repeat(2, 2px solid red), 2px solid blue'");
    assert_eq!(at(&mut t, &points), [RED, RED, BLUE, RED, RED, BLUE]);
    // `auto` llena lo que dejan libre los de antes y los de despues.
    t.js("g.style.columnRuleColor = 'red, repeat(auto, lime), blue, blue'");
    assert_eq!(at(&mut t, &points), [RED, LIME, LIME, LIME, BLUE, BLUE]);
    t.js("g.style.columnRuleStyle = 'solid, none'");
    assert_eq!(at(&mut t, &points), [RED, WHITE, LIME, WHITE, BLUE, WHITE]);
}

#[test]
fn insets_shorten_or_lengthen_each_end() {
    let mut t = grid("column-rule: 2px solid red; row-rule-style: none; rule-break: intersection", "");
    // Sin recortes cada trozo cubre su fila: 0..40, 50..90 y 100..140.
    assert_eq!(at(&mut t, &[(45, 1), (45, 39), (45, 41), (45, 49), (45, 139)]), [RED, RED, WHITE, WHITE, RED]);
    // `cap` son los extremos del contenedor y `junction` los de los cruces; negativo, hacia fuera,
    // y el porcentaje, del hueco que se cruza.
    t.js("g.style.columnRuleInset = '5px / -50%'");
    assert_eq!(at(&mut t, &[(45, 4), (45, 6), (45, 44), (45, 46), (45, 134), (45, 136)]), [WHITE, RED, RED, RED, RED, WHITE]);
    t.js("g.style.columnRuleInsetJunction = '20px'");
    assert_eq!(at(&mut t, &[(45, 19), (45, 21), (45, 119), (45, 121)]), [RED, WHITE, WHITE, RED]);
}

#[test]
fn flex_rules_go_between_items_and_between_lines() {
    // Dos lineas: arriba dos elementos (hueco en x 60..70), abajo otros dos (hueco en x 40..50).
    let mut t = loaded(
        "<style>#f { display: flex; flex-wrap: wrap; gap: 10px; width: 130px; column-rule: 2px solid red; row-rule: 2px solid blue }
         #f div { height: 30px }</style>
         <div id=f><div style='width: 60px'></div><div style='width: 60px'></div><div style='width: 40px'></div><div style='width: 80px'></div></div>",
    );
    assert_eq!(at(&mut t, &[(65, 10), (65, 50), (45, 50), (45, 10)]), [RED, WHITE, RED, WHITE]);
    assert_eq!(at(&mut t, &[(10, 35), (65, 35), (45, 35)]), [BLUE, BLUE, BLUE]);
    // Cortada donde llega un hueco de cualquiera de las dos lineas.
    t.js("f.style.rowRuleBreak = 'intersection'");
    assert_eq!(at(&mut t, &[(10, 35), (65, 35), (45, 35), (100, 35)]), [BLUE, WHITE, WHITE, BLUE]);
    // En columna los ejes se cambian.
    t.js("f.style.cssText = 'flex-direction: column; flex-wrap: nowrap'");
    assert_eq!(at(&mut t, &[(10, 35), (100, 75), (65, 10)]), [BLUE, BLUE, WHITE]);
}

#[test]
fn rtl_and_vertical_writing_turn_the_rules() {
    let rules = "column-rule: 2px solid red, 2px solid lime; row-rule: 2px solid blue";
    let mut t = grid(&format!("direction: rtl; {rules}"), "");
    // El primer hueco es el de la derecha.
    assert_eq!(at(&mut t, &[(95, 20), (45, 20), (20, 45)]), [RED, LIME, BLUE]);
    // En vertical las columnas van de arriba abajo: sus rayas son horizontales.
    let mut t = grid(&format!("writing-mode: vertical-rl; {rules}"), "<div style='grid-area: 1 / 1 / 3 / 2'></div>");
    assert_eq!(at(&mut t, &[(120, 45), (120, 95), (95, 20), (45, 20)]), [RED, LIME, WHITE, BLUE]);
}

#[test]
fn rules_scroll_with_the_content_and_follow_zoom() {
    let mut t = loaded(
        "<style>#g { display: grid; grid-template-columns: 40px 40px; grid-auto-rows: 40px; gap: 10px; width: 90px; height: 60px;
                     overflow: hidden; row-rule: 2px solid red }</style>
         <div id=g><div></div><div></div><div></div><div></div></div>",
    );
    assert_eq!(at(&mut t, &[(10, 45), (10, 25)]), [RED, WHITE]);
    t.js("g.scrollTop = 20");
    assert_eq!(at(&mut t, &[(10, 25), (10, 45)]), [RED, WHITE]);
    t.js("g.scrollTop = 0; g.style.zoom = 2");
    assert_eq!(at(&mut t, &[(10, 89), (10, 91), (10, 92)]), [RED, RED, WHITE]);
}

#[test]
fn rules_that_appear_later_and_multicol_lists_are_drawn() {
    let mut t = loaded(
        "<style>#m { column-count: 3; column-gap: 10px; width: 140px; font: 10px/20px serif; color: white; orphans: 1; widows: 1 }</style>
         <div id=m>a<br>b<br>c</div>",
    );
    assert_eq!(at(&mut t, &[(45, 10), (95, 10)]), [WHITE, WHITE]);
    t.js("m.style.columnRule = '2px solid red, 2px solid blue'");
    assert_eq!(at(&mut t, &[(45, 10), (95, 10)]), [RED, BLUE]);
    let mut t = grid("", "");
    assert_eq!(at(&mut t, &[(45, 20)]), [WHITE]);
    t.js("g.style.columnRuleStyle = 'solid'; g.style.columnRuleColor = 'red'");
    assert_eq!(at(&mut t, &[(45, 20)]), [RED]);
}

#[test]
fn specified_computed_and_shorthand_values() {
    let mut t = loaded("<div id=a style='color: rgb(1, 2, 3)'></div>");
    let set = |t: &mut Test, decl: &str, read: &str| t.js(&format!("a.style.cssText = 'color: rgb(1, 2, 3); {decl}'; a.style.getPropertyValue('{read}')"));
    let computed = |t: &mut Test, read: &str| t.js(&format!("getComputedStyle(a).getPropertyValue('{read}')"));
    assert_eq!(set(&mut t, "column-rule: 2px solid red", "column-rule"), "2px solid red");
    assert_eq!(
        set(&mut t, "rule: 1px solid, repeat(2, dashed blue), repeat(auto, thick)", "column-rule"),
        "1px solid, repeat(2, dashed blue), repeat(auto, 5px)"
    );
    assert_eq!(computed(&mut t, "row-rule-width"), "1px, repeat(2, 3px), repeat(auto, 5px)");
    assert_eq!(computed(&mut t, "column-rule-color"), "rgb(1, 2, 3), repeat(2, rgb(0, 0, 255)), repeat(auto, rgb(1, 2, 3))");
    assert_eq!(computed(&mut t, "rule-style"), "solid, repeat(2, dashed), repeat(auto, none)");
    // Los dos ejes distintos no tienen forma corta.
    assert_eq!(set(&mut t, "column-rule-width: 1px; row-rule-width: 2px", "rule-width"), "");
    assert_eq!(set(&mut t, "rule-inset: 1px 2px / -50%", "column-rule-inset"), "1px 2px / -50%");
    assert_eq!(computed(&mut t, "row-rule-inset-junction-end"), "-50%");
    assert_eq!(computed(&mut t, "rule-overlap"), "row-over-column");
    for bad in [
        "column-rule: repeat(auto, 1px), repeat(auto, 2px)",
        "column-rule-width: repeat(0, 1px)",
        "column-rule-width: -1px, 2px",
        "column-rule: 1px,",
        "rule-break: spanning",
    ] {
        let name = bad.split(':').next().unwrap();
        assert_eq!(set(&mut t, bad, name), "", "{bad}");
    }
    let supports = "['row-rule', 'rule', 'rule-inset-cap', 'column-rule-visibility-items'].every(p => CSS.supports(p, 'initial'))";
    assert_eq!(t.js(&format!("String({supports})")), "true");
}

#[test]
fn lists_interpolate_entry_by_entry() {
    let mut t = loaded("<div id=a></div>");
    let half = |t: &mut Test, prop: &str, from: &str, to: &str| {
        t.js(&format!(
            "a.getAnimations().forEach(x => x.cancel()); a.animate({{ {prop}: ['{from}', '{to}'] }}, {{ duration: 1000, fill: 'both' }}).currentTime = 500; getComputedStyle(a).{prop}"
        ))
    };
    assert_eq!(half(&mut t, "rowRuleWidth", "repeat(2, 10px)", "20px, 30px, 40px"), "15px, 20px, 25px, 15px, 20px, 25px");
    assert_eq!(half(&mut t, "columnRuleWidth", "2px, repeat(auto, 10px), 4px", "4px, repeat(auto, 20px, 30px), 6px"), "3px, repeat(auto, 15px, 20px), 5px");
    // Con `auto` en uno solo, o lados de distinto largo, salta de uno a otro.
    assert_eq!(half(&mut t, "columnRuleWidth", "10px", "repeat(auto, 20px)"), "repeat(auto, 20px)");
    assert_eq!(half(&mut t, "rowRuleInsetCapStart", "0px", "-40%"), "-20%");
    // Los anchos se ajustan a pixeles enteros, como los escritos.
    assert_eq!(half(&mut t, "columnRuleWidth", "10px, 15px", "25px, 30px"), "17px, 22px");
    t.js("a.getAnimations().forEach(x => x.cancel()); a.animate({ rowRuleInsetCapStart: ['0px', '-40%'] }, { duration: 1000 }).currentTime = 0");
    assert_eq!(t.js("getComputedStyle(a).rowRuleInsetCapStart"), "0%");
}

#[test]
fn rules_are_painted_below_the_items() {
    let item = "<div style='grid-area: 1 / 1 / 2 / 3; background: lime'></div><div style='grid-area: 2 / 1; background: lime; margin-right: -20px'></div>";
    let mut t = grid("column-rule: 2px solid red; rule-break: none", item);
    assert_eq!(at(&mut t, &[(45, 20), (45, 70), (45, 120)]), [LIME, LIME, RED]);
    let mut t = loaded(
        "<style>#f { display: flex; gap: 10px; column-rule: 2px solid red } #f div { width: 40px; height: 40px }</style>
         <div id=f><div style='background: lime; margin-right: -20px; position: static'></div><div></div></div>",
    );
    assert_eq!(at(&mut t, &[(35, 20)]), [LIME]);
}

#[test]
fn an_end_that_no_other_rule_touches_takes_the_cap_inset() {
    let items = "<div style='grid-area: 1 / 1'></div><div style='grid-area: 1 / 2'></div>";
    let rules = "column-rule: 2px solid red; rule-visibility-items: between; column-rule-inset-cap: 10px; column-rule-inset-junction: 0px";
    let mut t = grid(rules, items);
    // Debajo de la unica casilla con raya no hay otra: su final es un remate, no un cruce.
    assert_eq!(at(&mut t, &[(45, 5), (45, 20), (45, 35)]), [WHITE, RED, WHITE]);
}

#[test]
fn overlap_join_reaches_the_far_side_of_the_crossing_rule() {
    let rules = "column-rule: 2px solid red; row-rule: 4px solid blue; rule-break: intersection; rule-overlap: column-over-row";
    let mut t = grid(rules, "");
    assert_eq!(at(&mut t, &[(45, 41), (45, 44)]), [WHITE, WHITE]);
    t.js("g.style.columnRuleInset = 'overlap-join'");
    assert_eq!(t.js("getComputedStyle(g).columnRuleInsetJunctionEnd"), "overlap-join");
    // (10 + 4) / 2 dentro del cruce; el borde del contenedor no se toca.
    assert_eq!(at(&mut t, &[(45, 41), (45, 44), (45, 138), (45, 142)]), [RED, RED, RED, WHITE]);
}

#[test]
fn start_and_end_shorthands_set_both_kinds_of_endpoint() {
    let mut t = loaded("<div id=a style='rule-inset-start: 4px; row-rule-inset-end: overlap-join'></div>");
    let get = "const s = getComputedStyle(a); [s.columnRuleInsetCapStart, s.columnRuleInsetJunctionStart, s.rowRuleInsetCapStart, \
               s.rowRuleInsetJunctionStart, s.rowRuleInsetCapEnd, s.rowRuleInsetJunctionEnd, s.ruleInsetStart].join()";
    assert_eq!(t.js(get), "4px,4px,4px,4px,overlap-join,overlap-join,4px");
}

#[test]
fn other_line_styles_are_drawn_like_borders() {
    let mut t = grid("column-rule: 6px dotted red", "");
    let column: Vec<(u32, u32)> = (0..140).map(|y| (45, y)).collect();
    let seen = at(&mut t, &column);
    assert!(seen.contains(&RED) && seen.contains(&WHITE));
}

#[test]
fn flex_crossings_that_overlap_are_one() {
    let mut t = loaded(
        "<style>#f { display: flex; flex-wrap: wrap; gap: 10px; width: 90px; row-rule: 2px solid blue; rule-break: intersection;
         row-rule-inset-junction: 50% } #f div { height: 40px }</style>
         <div id=f><div style='width: 40px'></div><div style='width: 40px'></div><div style='width: 45px'></div><div style='width: 35px'></div></div>",
    );
    // Los huecos de las dos lineas (40..50 y 45..55) forman un cruce de 15: la mitad son 7,5.
    assert_eq!(at(&mut t, &[(30, 45), (35, 45), (61, 45), (64, 45)]), [BLUE, WHITE, WHITE, BLUE]);
}

#[test]
fn multicol_visibility_reaches_the_empty_columns() {
    let mut t = loaded(
        "<div id=m style='column-count: 4; column-gap: 10px; width: 190px; column-rule: 2px solid red'><div style='height: 20px; break-inside: avoid'></div></div>",
    );
    let points = [(45, 10), (95, 10), (145, 10)];
    assert_eq!(at(&mut t, &points), [WHITE, WHITE, WHITE]);
    t.js("m.style.columnRuleVisibilityItems = 'around'");
    assert_eq!(at(&mut t, &points), [RED, WHITE, WHITE]);
    t.js("m.style.columnRuleVisibilityItems = 'all'");
    assert_eq!(at(&mut t, &points), [RED, RED, RED]);
}

#[test]
fn thousands_of_gaps_and_very_long_lists_are_bounded() {
    // Miles de lineas flex cortadas en sus cruces.
    let mut t = loaded(&format!(
        "<style>#f {{ display: flex; flex-wrap: wrap; gap: 2px; width: 22px; rule: 1px solid red; rule-break: intersection }}
         #f i {{ width: 10px; height: 2px }}</style><div id=f>{}</div>",
        "<i></i>".repeat(20_000)
    ));
    t.paint();
    // El tope de una lista cuenta lo que va dentro de los `repeat()`.
    for (n, fits) in [(1023, "true"), (1024, "false")] {
        let set = format!("f.style.columnRuleColor = ''; f.style.columnRuleColor = 'repeat(2, ' + Array({n}).fill('red') + '), blue'");
        t.js(&set);
        assert_eq!(t.js("String(f.style.columnRuleColor !== '')"), fits, "{n}");
    }
}
