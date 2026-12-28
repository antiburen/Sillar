//! Un escritorio de Windows propio para la prueba que necesita un cliente: lo que alli pase con el
//! foco no llega al del usuario, y no se pide el derecho a cambiar a el.

use std::fs::File;
use std::os::windows::io::AsRawHandle;

use sillar_sys_ffi::dll_api;
use sillar_sys_ffi::k32::{self, PROCESS_INFORMATION, STARTUPINFOW};
use sillar_sys_ffi::w32::{BOOL, HANDLE, from_wide, wide};
use std::ffi::c_void;

pub const PREFIX: &str = "sillar-a11y-test-";

/// Leer, crear ventanas y menus, enganches, enumerar y escribir: todo menos `DESKTOP_SWITCHDESKTOP`.
const ACCESS: u32 = 0x1 | 0x2 | 0x4 | 0x8 | 0x40 | 0x80;

dll_api! { struct Desktops from "user32.dll" {
    fn CreateDesktopW(name: *const u16, device: *const u16, mode: *const c_void, flags: u32, access: u32, security: *const c_void) -> HANDLE;
    fn CloseDesktop(desktop: HANDLE) -> BOOL;
    fn GetThreadDesktop(thread: u32) -> HANDLE;
    fn GetUserObjectInformationW(object: HANDLE, index: i32, info: *mut c_void, len: u32, needed: *mut u32) -> BOOL;
}}

dll_api! { struct Processes from "kernel32.dll" {
    fn CreateProcessW(app: *const u16, line: *mut u16, process: *const c_void, thread: *const c_void, inherit: BOOL, flags: u32, env: *const c_void, dir: *const u16, startup: *const STARTUPINFOW, info: *mut PROCESS_INFORMATION) -> BOOL;
    fn SetHandleInformation(handle: HANDLE, mask: u32, flags: u32) -> BOOL;
    fn TerminateProcess(process: HANDLE, code: u32) -> BOOL;
}}

/// El nombre del escritorio del hilo que pregunta.
pub fn current_desktop() -> String {
    let api = Desktops::get().unwrap();
    let mut name = [0u16; 256];
    let mut needed = 0;
    // SAFETY: el escritorio del hilo no hay que cerrarlo; `name` es escribible y dice sus bytes; 2 es `UOI_NAME`.
    let ok = unsafe {
        let desktop = (api.GetThreadDesktop)(k32::GetCurrentThreadId());
        (api.GetUserObjectInformationW)(desktop, 2, name.as_mut_ptr().cast(), size_of_val(&name) as u32, &mut needed)
    };
    assert_ne!(ok, 0, "{}", std::io::Error::last_os_error());
    from_wide(&name)
}

/// Crea un escritorio, ejecuta en el solo la prueba `test` de este mismo programa y exige que se haya
/// hecho y haya salido bien.
pub fn run_on_own_desktop(test: &str) {
    let desktops = Desktops::get().unwrap();
    let processes = Processes::get().unwrap();
    let name = format!("{PREFIX}{}", std::process::id());
    let mut wide_name = wide(&name).unwrap();
    let nothing = std::ptr::null();
    // SAFETY: el nombre acaba en NUL; sin dispositivo, modo ni descriptor de seguridad.
    let desktop = unsafe { (desktops.CreateDesktopW)(wide_name.as_ptr(), std::ptr::null(), nothing, 0, ACCESS, nothing) };
    assert!(!desktop.is_null(), "{}", std::io::Error::last_os_error());

    let path = std::env::temp_dir().join(format!("{name}.log"));
    let log = File::create(&path).unwrap();
    let handle = log.as_raw_handle() as HANDLE;
    // SAFETY: un handle propio y abierto; 1 es `HANDLE_FLAG_INHERIT`.
    assert_ne!(unsafe { (processes.SetHandleInformation)(handle, 1, 1) }, 0);

    let exe = std::env::current_exe().unwrap();
    let mut line = wide(format!("\"{}\" --exact {test} --nocapture", exe.display())).unwrap();
    let application = wide(&exe).unwrap();
    // SAFETY: la estructura a cero es valida; se rellena lo que se usa.
    let mut startup: STARTUPINFOW = unsafe { std::mem::zeroed() };
    startup.cb = size_of::<STARTUPINFOW>() as u32;
    startup.lpDesktop = wide_name.as_mut_ptr();
    // `STARTF_USESTDHANDLES`.
    startup.dwFlags = 0x100;
    (startup.hStdOutput, startup.hStdError) = (handle, handle);
    // SAFETY: igual, es de salida.
    let mut process: PROCESS_INFORMATION = unsafe { std::mem::zeroed() };
    // SAFETY: cadenas terminadas en NUL que viven durante la llamada (la linea, escribible) y
    // estructuras con su tamano.
    let started = unsafe {
        (processes.CreateProcessW)(application.as_ptr(), line.as_mut_ptr(), nothing, nothing, 1, 0, nothing, std::ptr::null(), &startup, &mut process)
    };
    assert_ne!(started, 0, "{}", std::io::Error::last_os_error());
    let mut code = u32::MAX;
    // SAFETY: los handles que acaba de dar `CreateProcessW`, propios, y el escritorio creado arriba;
    // cada uno se cierra una vez.
    unsafe {
        // Holgado: el hijo se pone su propio limite de 60 s por paso.
        if k32::WaitForSingleObject(process.hProcess, 300_000) != 0 {
            (processes.TerminateProcess)(process.hProcess, 1);
        }
        k32::GetExitCodeProcess(process.hProcess, &mut code);
        k32::CloseHandle(process.hThread);
        k32::CloseHandle(process.hProcess);
        (desktops.CloseDesktop)(desktop);
    }
    drop(log);
    let said = std::fs::read_to_string(&path).unwrap_or_default();
    let _ = std::fs::remove_file(&path);
    // Que se haya ejecutado de verdad: un nombre mal escrito no ejecutaria nada y saldria bien.
    assert!(code == 0 && said.contains("1 passed"), "codigo {code}: {said}");
}
