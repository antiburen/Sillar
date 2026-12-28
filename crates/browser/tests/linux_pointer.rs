//! Linux, de extremo a extremo: cuando el compositor suelta el puntero encerrado sin quitar el
//! teclado, la pagina se entera (`pointerlockchange`) y el encierro no vuelve solo.
#![cfg(target_os = "linux")]
#![forbid(unsafe_code)]

mod desktop;

use sillar_compositor::{Request, Script};
use std::sync::{Arc, Mutex};

const PAGE: &str = "<!doctype html><title>listo</title><body style='margin:0;height:100vh'><script>
let times = 0;
document.onclick = () => document.body.requestPointerLock();
document.onpointerlockerror = () => document.title = 'negado';
document.onpointerlockchange = () => document.title = (document.pointerLockElement ? 'encerrado-' + ++times : 'suelto-' + times);
onmousemove = e => { if (document.pointerLockElement && e.movementX) document.title = 'movido-' + times + ':' + e.movementX + ',' + e.movementY; };
</script>";

/// Pone el puntero en la ventana, lo mueve cada vez que la pagina dice que lo tiene encerrado y la
/// primera vez lo suelta. Anota los encierros pedidos y soltados.
fn compositor(locks: Arc<Mutex<(u32, u32)>>) -> Script {
    let mut entered = false;
    Box::new(move |fake| {
        if !entered && fake.requests.iter().any(|r| matches!(r, Request::Present { .. })) {
            entered = true;
            fake.pointer_enter(0, 450, 400);
        }
        for request in fake.requests.clone() {
            match request {
                Request::Lock(..) => locks.lock().unwrap().0 += 1,
                Request::Unlock => locks.lock().unwrap().1 += 1,
                Request::Title(title) if title.starts_with("encerrado-") => fake.relative((3 * 256, 2 * 256), (3 * 256, 2 * 256)),
                Request::Title(title) if title.starts_with("movido-1:3,2") => fake.locked(false),
                _ => {}
            }
        }
    })
}

#[test]
fn a_page_is_told_when_the_compositor_releases_the_pointer() {
    let port = desktop::serve(Arc::new(|target: &str, _: &str| match target {
        "/" => desktop::page(PAGE),
        _ => desktop::not_found(),
    }));
    let guion = "escritorio\nesperar_titulo listo 300\nclic 450 400\nesperar_titulo suelto-1 300\n\
                 clic 450 400\nesperar_titulo movido-2:3,2 300\ncerrar_ventana\n";
    let sandbox = desktop::Sandbox::new("puntero");
    let locks = Arc::new(Mutex::new((0, 0)));
    let globals = &["zwp_pointer_constraints_v1", "zwp_relative_pointer_manager_v1"];
    sandbox.browse(&format!("http://127.0.0.1:{port}/"), guion, globals, compositor(Arc::clone(&locks)), &[]);
    // El soltado se deshace (no lo vuelve a poner el compositor por su cuenta) y el segundo, al
    // cerrar.
    assert_eq!(*locks.lock().unwrap(), (2, 2));
    let _ = std::fs::remove_dir_all(&sandbox.0);
}
