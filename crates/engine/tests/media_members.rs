//! Miembros de `HTMLMediaElement` que Chrome tiene y que hacen algo de verdad: `controlsList`,
//! `disableRemotePlayback`, `sinkId` y `setSinkId`.
#![forbid(unsafe_code)]

mod common;
use common::*;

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
