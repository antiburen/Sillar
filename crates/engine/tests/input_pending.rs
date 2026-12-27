//! `navigator.scheduling.isInputPending`.
#![forbid(unsafe_code)]

mod common;
use common::*;

#[test]
fn is_input_pending_reads_the_queue_of_the_renderer() {
    let mut t = Test::scripted();
    t.load("<!DOCTYPE html><script>const s = navigator.scheduling; const p = o => s.isInputPending(o)</script>");
    assert_eq!(t.js("[s === navigator.scheduling, s instanceof Scheduling, s.isInputPending.length].join()"), "true,true,0");
    let all = "[p(), p({}), p(null), p({ includeContinuous: true }), p(() => 1)].join()";
    assert_eq!(t.js(all), "false,false,false,false,false");
    use sillar_webapi::pending_input::{arrived, enter, handled, leave};
    enter([(1, 1)]);
    // De un documento al que el guion no llega (otra pagina, u otro anterior de la suya), nada.
    arrived(2, 1, false);
    arrived(1, 2, false);
    assert_eq!(t.js(all), "false,false,false,false,false");
    arrived(1, 1, true);
    assert_eq!(t.js(all), "false,false,false,true,false");
    arrived(1, 1, false);
    assert_eq!(t.js(all), "true,true,true,true,true");
    leave();
    assert_eq!(t.js(all), "false,false,false,false,false");
    enter([(1, 1)]);
    handled(1, false);
    handled(1, false);
    handled(1, true);
    assert_eq!(t.js(all), "false,false,false,false,false");
    let thrown = "(() => { try { p(5); return 'no'; } catch (e) { return e.name + ' ' + e.message; } })()";
    assert_eq!(t.js(thrown), "TypeError Failed to execute 'isInputPending' on 'Scheduling': The provided value is not of type 'IsInputPendingOptions'.");
}
