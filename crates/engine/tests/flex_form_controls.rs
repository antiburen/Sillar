//! Un campo de formulario con ancho porcentual encoge en una caja flexible: para su minimo
//! automatico el porcentaje cuenta como cero (CSS Sizing 3, 5.2). Un boton no baja de su texto.
#![forbid(unsafe_code)]

mod common;
use common::*;

#[test]
fn un_campo_al_cien_por_cien_deja_sitio_a_su_vecino() {
    let mut t = Test::scripted();
    t.load(
        "<!DOCTYPE html><style>body { margin: 0 } .f { display: flex; width: 300px } .f > div { flex: 0 0 200px }
         input, select, textarea { margin: 0; box-sizing: border-box }</style>
         <div class=f><div></div><input id=a style='width: 100%'></div>
         <div class=f><div></div><input id=b style='max-width: 100%' size=80></div>
         <div class=f><div></div><select id=c style='width: 100%'><option>una opcion con un texto bastante largo</select></div>
         <div class=f><div></div><textarea id=d cols=80 style='width: 100%'></textarea></div>
         <div class=f><div></div><input id=e type=button value=xxxxxxxxxxxxxxxxxxxxxxxx style='width: 100%'></div>",
    );
    for id in ["a", "b", "c", "d"] {
        assert_eq!(t.js(&format!("{id}.offsetWidth")), "100", "{id}");
    }
    assert!(t.js("e.offsetWidth").parse::<f32>().unwrap() > 100.0);
}
