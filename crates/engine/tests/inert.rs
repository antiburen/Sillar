//! Lo inerte: con un dialogo modal abierto, o bajo `inert`, ni el raton ni el teclado llegan.
#![forbid(unsafe_code)]

mod common;
use common::*;

const PAGE: &str = "<!DOCTYPE html><body style='margin:0'>
<button id=behind style='position:absolute;left:0;top:0;width:100px;height:50px'>behind</button>
<div id=frozen inert><button id=cold style='position:absolute;left:200px;top:0;width:100px;height:50px'>cold</button></div>
<dialog id=dl style='position:fixed;left:100px;top:200px;margin:0;width:200px;height:100px'><button id=inside>in</button></dialog>
<script>
const log = [];
for (const t of ['pointerdown', 'click']) document.addEventListener(t, e => log.push(t[0] + ':' + (e.target.id || e.target.localName)), true);
function take() { return log.splice(0).join(); }
function focused(id) { document.getElementById(id).focus(); const f = document.activeElement.id || document.activeElement.localName; document.activeElement.blur(); return f; }
</script>";

#[test]
fn a_modal_dialog_makes_the_rest_inert() {
    let mut t = Test::scripted();
    t.load(PAGE);
    t.click(50, 25);
    assert_eq!(t.js("take()"), "p:behind,c:behind");
    t.js("dl.showModal(); 0");
    // Sobre el telon: el suceso es del dialogo y lo de detras no se entera.
    t.click(50, 25);
    assert_eq!(t.js("take() + ' ' + dl.open"), "p:dl,c:dl true");
    t.click_on("inside");
    assert_eq!(t.js("take()"), "p:inside,c:inside");
    // `focus()` en lo de detras no mueve nada: el foco sigue en el dialogo.
    assert_eq!(t.js("[focused('behind'), focused('inside'), document.elementFromPoint(50, 25).id].join()"), "inside,inside,dl");
    // Sin telon tampoco.
    t.js("const s = document.createElement('style'); s.textContent = 'dialog::backdrop { display: none }'; document.head.append(s); 0");
    t.click(50, 25);
    assert_eq!(t.js("take()"), "p:html,c:html");
    t.js("dl.close(); 0");
    t.click(50, 25);
    assert_eq!(t.js("take() + ' ' + focused('behind')"), "p:behind,c:behind behind");
}

#[test]
fn inert_content_takes_no_pointer_or_focus() {
    let mut t = Test::scripted();
    t.load(PAGE);
    // Cae en lo de debajo (la raiz: el cuerpo no tiene alto).
    t.click(250, 25);
    assert_eq!(t.js("take()"), "p:html,c:html");
    assert_eq!(t.js("focused('cold')"), "body");
    // Un modal dentro de algo inerte no lo es.
    t.js("frozen.append(dl); dl.showModal(); 0");
    t.click_on("inside");
    assert_eq!(t.js("take() + ' ' + focused('inside')"), "p:inside,c:inside inside");
}

#[test]
fn a_modal_in_a_shadow_tree_and_a_frame_behind_it() {
    let mut t = Test::scripted();
    t.load_pending(
        "<!DOCTYPE html><body style='margin:0'>
         <iframe id=fr style='position:absolute;left:0;top:0;width:100px;height:60px;border:0'></iframe>
         <div id=host style='position:absolute;left:0;top:100px'></div>
         <button id=behind style='position:absolute;left:200px;top:0;width:100px;height:60px'>behind</button>
         <script>var hits = 0; const log = [];
         fr.contentDocument.body.style.margin = 0;
         fr.contentDocument.body.innerHTML = '<button style=width:100px;height:60px>f</button>';
         fr.contentDocument.body.onclick = () => hits++;
         const root = host.attachShadow({ mode: 'open' });
         root.innerHTML = '<span style=\"display:block;width:100px;height:50px\">sib</span>'
             + '<dialog id=dl style=\"position:fixed;left:100px;top:200px;margin:0;width:200px;height:100px\"><button id=in>in</button></dialog>';
         const dl = root.getElementById('dl');
         for (const t of ['pointerdown', 'click']) root.addEventListener(t, e => log.push(t[0] + ':' + (e.target.id || e.target.localName)));
         const at = (x, y) => { const e = document.elementFromPoint(x, y); return e.id || e.localName; };
         </script>",
    );
    // El marco en blanco: la carga termina cuando el integrador avisa de la suya.
    for k in t.host.frame_loads.iter().map(|f| f.0).collect::<Vec<_>>() {
        t.page.frame_loaded(&mut t.host, k);
    }
    t.settle().paint();
    t.click(50, 30);
    t.tick(100);
    assert_eq!(t.js("hits"), "1");
    t.js("dl.showModal(); 0");
    // Como Chrome: todo lo de fuera del modal es su telon, que desde el documento es el anfitrion.
    assert_eq!(
        t.js("[at(50, 30), at(250, 30), at(50, 120), at(150, 220), root.elementFromPoint(50, 120).id, root.activeElement.id].join()"),
        "host,host,host,host,dl,in"
    );
    assert_eq!(t.js("document.elementsFromPoint(50, 30).map(e => e.id || e.localName).join()"), "host,html");
    // `focus()` en lo de detras, el marco incluido, no lo saca del dialogo.
    assert_eq!(t.js("behind.focus(); fr.focus(); host.focus(); document.activeElement.id + ' ' + root.activeElement.id"), "host in");
    t.click(50, 30);
    t.tick(100);
    // En el espacio del `<span>` de la misma sombra tambien.
    t.click(50, 120);
    assert_eq!(t.js("hits + ' ' + log.splice(0).join()"), "1 p:dl,c:dl,p:dl,c:dl");
    // Sin telon, el clic no es de nadie de detras.
    t.js("const s = document.createElement('style'); s.textContent = '#dl::backdrop { display: none }'; root.append(s); 0");
    t.click(50, 30);
    t.tick(100);
    assert_eq!(t.js("[hits, at(50, 30), at(250, 30), at(50, 120)].join()"), "1,html,html,html");
    // Quitado sin `close()`, deja de contar; y abrir otro no arrastra el anterior.
    t.js("dl.remove(); 0");
    t.click(50, 30);
    t.tick(100);
    assert_eq!(t.js("hits"), "2");
    assert_eq!(t.js("behind.focus(); document.activeElement.id"), "behind");
}

/// A un marco de otro proceso le reparte el raton el anfitrion: el hueco le dice si le llega.
#[test]
fn an_inert_frame_slot_takes_no_input() {
    use sillar_engine::compose::Composer;
    let mut t = Test::scripted_composited();
    t.load_pending(
        "<!DOCTYPE html><style>#dl::backdrop { background: transparent }</style>
         <div id=box><iframe id=fr src=https://other.test/></iframe></div><dialog id=dl>x</dialog>",
    );
    let mut c = Composer::default();
    let now = std::time::Instant::now();
    let mut input = |t: &mut Test| {
        t.tick(100);
        if let Some(frame) = t.page.commit(&mut t.host).and_then(|c| c.frame) {
            c.commit(frame, None, now);
        }
        c.frames()[0].input
    };
    assert!(input(&mut t));
    for (on, off) in [
        ("dl.showModal()", "dl.close()"),
        ("box.inert = true", "box.inert = false"),
        ("fr.inert = true", "fr.inert = false"),
        ("fr.style.pointerEvents = 'none'", "fr.style.pointerEvents = ''"),
        ("box.style.pointerEvents = 'none'", "box.style.pointerEvents = ''"),
    ] {
        t.js(&format!("{on}; 0"));
        assert!(!input(&mut t), "{on}");
        t.js(&format!("{off}; 0"));
        assert!(input(&mut t), "{off}");
    }
}
