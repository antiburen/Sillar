//! Miembros de `HTMLMediaElement` que Chrome tiene y que hacen algo de verdad: `controlsList`,
//! `disableRemotePlayback`, `sinkId` y `setSinkId`.
#![forbid(unsafe_code)]

mod common;
use common::*;

/// Sirve red y medios, pinta y deja pasar el tiempo. Devuelve cuantos reproductores se han
/// abierto desde que se cargo la pagina.
fn settle(t: &mut Test) -> usize {
    for _ in 0..20 {
        t.serve();
        t.pump_media();
        t.tick(50);
        t.paint();
    }
    t.host.media_csp.len()
}

#[test]
fn controls_list_and_disable_remote_playback_reflect_their_attributes() {
    let mut t = Test::scripted();
    t.load("<!DOCTYPE html><body><audio></audio><video></video>");
    t.js("globalThis.a = document.querySelector('audio'); const l = a.controlsList; globalThis.l = l; 0");
    assert_eq!(t.js("Object.prototype.toString.call(l) + (l === a.controlsList) + l.length"), "[object DOMTokenList]true0");
    t.js("a.setAttribute('controlslist', 'nodownload foo nofullscreen nodownload'); 0");
    assert_eq!(t.js("[l.length, l[0], l[1], l[2], l.value].join('|')"), "3|nodownload|foo|nofullscreen|nodownload foo nofullscreen nodownload");
    assert_eq!(
        t.js("['nodownload', 'nofullscreen', 'noremoteplayback', 'noplaybackrate', 'NoDownload', 'foo', ''].map(x => l.supports(x)).join()"),
        "true,true,true,true,true,false,false"
    );
    assert_eq!(t.js("a.controlsList = 'noremoteplayback'; l.add('x'); a.getAttribute('controlslist')"), "noremoteplayback x");
    assert_eq!(t.js("a.disableRemotePlayback"), "false");
    assert_eq!(t.js("a.disableRemotePlayback = 1; a.getAttribute('disableremoteplayback')"), "");
    assert_eq!(t.js("a.disableRemotePlayback = 0; a.hasAttribute('disableremoteplayback')"), "false");
}

#[test]
fn a_media_element_only_takes_the_default_speaker() {
    let mut t = Test::scripted();
    t.load("<!DOCTYPE html><body><audio></audio>");
    t.js("globalThis.a = document.querySelector('audio'); globalThis.log = [];
         const say = (k, p) => p.then(() => log.push(k + ' si ' + JSON.stringify(a.sinkId)), e => log.push(k + ' ' + e.name + ' ' + e.message));
         (async () => {
           await say('vacio', a.setSinkId(''));
           await say('default', a.setSinkId('default'));
           await say('otro', a.setSinkId('abc'));
           await say('null', a.setSinkId(null));
           await say('sin', a.setSinkId());
           await say('ajeno', HTMLMediaElement.prototype.setSinkId.call({}, ''));
           const p = a.setSinkId(''); Promise.resolve().then(() => log.push('microtarea antes'));
           await say('vuelta', p);
         })(); 0");
    for _ in 0..50 {
        t.tick(10);
    }
    let log = t.js("log.join('\\n')");
    let lines: Vec<&str> = log.lines().collect();
    let denied = "SecurityError No permission to use requested device";
    assert_eq!(lines[0], "vacio si \"\"");
    assert_eq!(lines[1], "default si \"default\"");
    assert_eq!(lines[2], format!("otro {denied}"));
    assert_eq!(lines[3], format!("null {denied}"));
    assert_eq!(lines[4], "sin TypeError Failed to execute 'setSinkId' on 'HTMLMediaElement': 1 argument required, but only 0 present.");
    assert!(lines[5].starts_with("ajeno TypeError "), "{log}");
    // Se contesta en otra tarea, como en Chrome: no en la misma tanda de microtareas.
    assert_eq!(&lines[6..], ["microtarea antes", "vuelta si \"\""], "{log}");
    assert_eq!(t.js("a.sinkId"), "");
}

#[test]
fn choosing_a_speaker_needs_a_secure_context() {
    let mut t = Test::scripted();
    t.load_as("http://example.test/", "text/html", b"<!DOCTYPE html><body><audio></audio>");
    assert_eq!(t.js("isSecureContext + ' ' + ('sinkId' in HTMLMediaElement.prototype) + ' ' + ('setSinkId' in new Audio())"), "false false false");
    assert_eq!(t.js("'controlsList' in HTMLMediaElement.prototype"), "true");
}

fn bx(kind: &[u8; 4], body: &[u8]) -> Vec<u8> {
    let mut v = ((body.len() + 8) as u32).to_be_bytes().to_vec();
    v.extend_from_slice(kind);
    v.extend_from_slice(body);
    v
}

/// Un MP4 de diez segundos con una pista de video H.264 de 320x180: solo sus cabeceras, que es
/// lo que lee el reproductor de pruebas.
fn clip() -> Vec<u8> {
    let full = |rest: &[u8]| [&[0u8; 4][..], rest].concat();
    let avcc = bx(b"avcC", &[1, 0x64, 0, 0x28, 0xFF, 0xE1, 0, 3, 0x67, 1, 2, 1, 0, 2, 0x68, 3]);
    let avc1 = bx(b"avc1", &[&[0; 24][..], &320u16.to_be_bytes(), &180u16.to_be_bytes(), &[0; 50], &avcc].concat());
    let tkhd = bx(b"tkhd", &full(&[&[0; 8][..], &1u32.to_be_bytes(), &[0; 68]].concat()));
    let mdhd = bx(b"mdhd", &full(&[&[0; 8][..], &1000u32.to_be_bytes(), &[0; 4], &[0x55, 0xC4, 0, 0]].concat()));
    let hdlr = bx(b"hdlr", &full(&[&[0; 4][..], b"vide", &[0; 13]].concat()));
    let stsd = bx(b"stsd", &full(&[&1u32.to_be_bytes()[..], &avc1].concat()));
    let minf = bx(b"minf", &bx(b"stbl", &stsd));
    let trak = bx(b"trak", &[tkhd, bx(b"mdia", &[mdhd, hdlr, minf].concat())].concat());
    let mvhd = bx(b"mvhd", &full(&[&[0; 8][..], &1000u32.to_be_bytes(), &10_000u32.to_be_bytes(), &[0; 80]].concat()));
    let trex = bx(b"trex", &full(&[1u32.to_be_bytes(), 1u32.to_be_bytes(), 1000u32.to_be_bytes(), 0u32.to_be_bytes(), 0u32.to_be_bytes()].concat()));
    let moov = bx(b"moov", &[mvhd, trak, bx(b"mvex", &trex)].concat());
    [bx(b"ftyp", b"iso6\0\0\0\0"), moov].concat()
}

/// Una pagina de prueba con su `v.mp4`.
fn lazy_page(html: &str) -> Test {
    let mut t = Test::scripted();
    t.resource("https://example.test/dir/v.mp4", "video/mp4", clip());
    t.load(html);
    t
}

const LAZY: &str = "<!DOCTYPE html><style>body{margin:0} video{display:block;width:320px;height:180px}</style><body>\
    <div style='height:6000px'></div><video id=v loading=lazy muted src=v.mp4></video><audio id=a loading=lazy src=v.mp4></audio>\
    <video id=h loading=lazy muted src=v.mp4 style='display:none'></video><script>var log = [];\
    for (const e of ['loadstart', 'play', 'waiting', 'abort', 'emptied', 'loadedmetadata']) v.addEventListener(e, () => log.push(e));\
    const state = m => [m.networkState, m.readyState, m.currentSrc.split('/').pop()].join()</script>";

/// Como Chrome: un medio con `loading=lazy` lejos de lo visible (o sin caja) queda en
/// `NETWORK_IDLE` sin pedir nada, `play()` no lo adelanta y al acercarse carga y suena.
#[test]
fn a_lazy_media_element_waits_until_it_is_near() {
    let mut t = lazy_page(LAZY);
    assert_eq!(settle(&mut t), 0);
    assert_eq!(t.js("[v.loading, a.loading, state(v), state(a), state(h), log.join()].join('|')"), "lazy|lazy|1,0,|1,0,|1,0,|");
    t.js("var played = 'no'; v.play().then(() => played = 'si', e => played = e.name); 0");
    assert_eq!(settle(&mut t), 0);
    assert_eq!(t.js("[played, v.paused, state(v), log.join()].join('|')"), "no|false|1,0,|play,waiting");
    t.js("log.length = 0; scrollTo(0, 6000); 0");
    let opened = settle(&mut t);
    assert_eq!(t.js("played + ' ' + v.currentSrc.split('/').pop() + ' ' + log.slice(0, 2).join()"), "si v.mp4 loadstart,loadedmetadata");
    // El `<audio>` sin controles no tiene caja y el de `display:none` tampoco: siguen esperando.
    assert_eq!(opened, 1);
    assert_eq!(t.js("state(a) + '|' + state(h)"), "1,0,|1,0,");
}

#[test]
fn a_lazy_media_element_can_be_told_not_to_wait() {
    let mut t = lazy_page(LAZY);
    assert_eq!(settle(&mut t), 0);
    t.js("v.load(); 0");
    assert_eq!(settle(&mut t), 0);
    assert_eq!(t.js("state(v) + '|' + log.join()"), "1,0,|abort,emptied");
    t.js("v.loading = 'eager'; h.removeAttribute('loading'); 0");
    assert_eq!(settle(&mut t), 2, "v y h");
    assert_eq!(t.js("[v.loading, v.getAttribute('loading'), v.readyState > 0, h.readyState > 0, state(a)].join('|')"), "eager|eager|true|true|1,0,");
    assert_eq!(t.js("v.loading = 'LAZY'; v.loading + v.getAttribute('loading') + (v.loading = 'x', v.loading)"), "lazyLAZYeager");
}

#[test]
fn a_lazy_media_element_in_view_loads_at_once() {
    let mut t = lazy_page("<!DOCTYPE html><body><video id=v loading=lazy muted src=v.mp4 width=320 height=180></video>");
    assert_eq!(settle(&mut t), 1);
}

/// `controlslist="nofullscreen"` quita el boton de pantalla completa de los controles.
#[test]
fn controls_list_takes_the_full_screen_button_away() {
    let mut t = Test::scripted();
    t.load(
        "<!DOCTYPE html><body style='margin:0'><video id=v controls controlslist=nofullscreen src='data:video/mp4;base64,AAAA' style='display:block;width:400px;height:300px'></video>",
    );
    t.tick(100);
    t.paint();
    // Donde estaria el boton, abajo a la derecha.
    t.click(380, 284);
    t.tick(100);
    assert!(t.host.fullscreen.is_empty(), "{:?}", t.host.fullscreen);
    // Sin la palabra, el boton vuelve.
    t.js("v.controlsList.remove('nofullscreen'); 0");
    t.tick(100);
    t.paint();
    t.click(380, 284);
    t.tick(100);
    assert_eq!(t.host.fullscreen.len(), 1, "errores: {:?}", t.errors());
}
