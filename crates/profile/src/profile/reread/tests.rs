//! Con un archivo tomado por otro (sin dejar ni leerlo) al arrancar.

use super::super::*;
use sillar_protocol::StorageOp;
use std::fs::File;
use std::os::windows::fs::OpenOptionsExt;

fn folder(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("sillar-perfil-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    d
}

fn hold(path: &Path, share: u32) -> File {
    std::fs::OpenOptions::new().read(true).share_mode(share).open(path).unwrap()
}

fn urls(p: &Profile) -> Vec<&str> {
    let mut v: Vec<&str> = p.history.entries().iter().map(|e| e.url.as_str()).collect();
    v.sort_unstable();
    v
}

fn visit(p: &mut Profile, url: &str) {
    p.history.add_visit(url, "", false);
    p.dirty_history = true;
}

fn window(url: &str) -> Vec<SessionWindow> {
    let tabs = vec![SessionTab { url: url.into(), title: String::new(), pinned: false }];
    vec![SessionWindow { tabs, active: 0, bounds: (0, 0), size: (800, 600), maximized: false }]
}

#[test]
fn el_historial_tomado_se_junta_con_lo_nuevo_al_leerlo() {
    let d = folder("historial");
    let mut p = Profile::open(&d);
    visit(&mut p, "https://a.example/");
    visit(&mut p, "https://b.example/");
    assert!(p.save());
    let file = d.join(F_HISTORY);
    let original = std::fs::read(&file).unwrap();
    let held = hold(&file, 0);
    let mut p = Profile::open(&d);
    assert!(p.history.entries().is_empty());
    visit(&mut p, "https://a.example/");
    visit(&mut p, "https://c.example/");
    p.remove_history("https://b.example/");
    assert!(!p.save(), "queda pendiente");
    drop(held);
    assert_eq!(std::fs::read(&file).unwrap(), original, "pisado");
    p.reread(true);
    assert_eq!(urls(&p), ["https://a.example/", "https://c.example/"]);
    assert_eq!(p.history.entries().iter().map(|e| e.visits).sum::<u32>(), 3);
    assert!(p.save());
    assert_eq!(urls(&Profile::open(&d)), ["https://a.example/", "https://c.example/"]);
    let _ = std::fs::remove_dir_all(&d);
}

#[test]
fn lo_borrado_sin_leer_se_cumple_en_el_siguiente_arranque() {
    let d = folder("apuntado");
    let mut p = Profile::open(&d);
    visit(&mut p, "https://a.example/");
    visit(&mut p, "https://b.example/");
    p.toggle_bookmark("https://a.example/", "A");
    p.toggle_bookmark("https://b.example/", "B");
    assert!(p.save());
    let held = (hold(&d.join(F_HISTORY), 0), hold(&d.join(F_BOOKMARKS), 0));
    let mut p = Profile::open(&d);
    p.remove_history("https://a.example/");
    p.remove_bookmark("https://b.example/");
    p.save();
    drop(p);
    drop(held);
    let p = Profile::open(&d);
    assert_eq!(urls(&p), ["https://b.example/"]);
    assert_eq!(p.bookmarks.iter().map(|b| b.url.as_str()).collect::<Vec<_>>(), ["https://a.example/"]);
    assert!(!d.join("historial.bin.borrar").exists() && !d.join("marcadores.bin.borrar").exists());
    let _ = std::fs::remove_dir_all(&d);
}

#[test]
fn borrar_todo_el_historial_se_cumple_sin_leerlo() {
    let d = folder("todo");
    let mut p = Profile::open(&d);
    visit(&mut p, "https://a.example/");
    p.save_session(window("https://a.example/"));
    assert!(p.save());
    // Ni leerlo se deja; borrarlo si.
    let held = (hold(&d.join(F_HISTORY), 4), hold(&d.join(F_SESSION), 4));
    let mut p = Profile::open(&d);
    p.clear_history_since(-1);
    drop(held);
    let got = p.reread(true);
    assert!(got.session.is_empty(), "la sesion anterior no vuelve");
    assert!(p.save());
    let p = Profile::open(&d);
    assert!(p.history.entries().is_empty() && p.session.is_empty());
    let _ = std::fs::remove_dir_all(&d);
}

#[test]
fn los_ajustes_tomados_conservan_los_cambios_de_la_sesion() {
    let d = folder("ajustes");
    let mut p = Profile::open(&d);
    p.settings.theme = THEME_DARK;
    p.settings.set_zoom("a.example", 1.5);
    p.settings.set_permission("https://a.example", 1, Some(true));
    p.settings.set_permission("https://b.example", 1, Some(true));
    p.dirty_settings = true;
    p.save_session(window("https://antes.example/"));
    assert!(p.save());
    let file = d.join(F_SETTINGS);
    let original = std::fs::read(&file).unwrap();
    // Tambien la copia: sin ninguna de las dos no se sabe nada.
    let held = (hold(&file, 0), hold(&d.join(settings_file::F_SETTINGS_COPY), 0));
    let mut p = Profile::open(&d);
    assert_eq!(p.settings.theme, THEME_SYSTEM);
    assert!(p.session.is_empty(), "sin saber si habia que restaurarla");
    p.settings.show_home_button = true;
    p.dirty_settings = true;
    p.remove_permissions("https://a.example");
    p.save_session(window("https://ahora.example/"));
    assert!(!p.save());
    drop(held);
    assert_eq!(std::fs::read(&file).unwrap(), original, "pisado");
    let got = p.reread(true);
    assert!(got.settings);
    assert_eq!(got.session[0].tabs[0].url, "https://antes.example/");
    let s = &p.settings;
    assert_eq!((s.theme, s.show_home_button, s.zoom_for("a.example")), (THEME_DARK, true, 1.5));
    assert_eq!(s.permissions, [("https://b.example".to_string(), 3)]);
    assert!(p.save());
    let p = Profile::open(&d);
    assert_eq!(p.session[0].tabs[0].url, "https://ahora.example/");
    assert!(p.settings.show_home_button && p.settings.permissions.len() == 1);
    let _ = std::fs::remove_dir_all(&d);
}

#[test]
fn restablecer_permisos_sin_leerlos_se_cumple_al_arrancar_otra_vez() {
    fn reset(p: &mut Vec<(String, u32)>) {
        p.retain(|(k, _)| k == "preferencia");
    }
    let d = folder("restablecer");
    let mut p = Profile::open(&d);
    p.settings.set_permission("https://a.example", 1, Some(true));
    p.settings.permissions.push(("preferencia".into(), 1));
    p.dirty_settings = true;
    assert!(p.save());
    let held = [F_SETTINGS, settings_file::F_SETTINGS_COPY].map(|f| hold(&d.join(f), 0));
    let mut p = Profile::open_with(&d, Some(reset));
    p.reset_site_settings(reset);
    drop(p);
    drop(held);
    // Sin saber como se cumple no se leen: escribirlos perderia el borrado.
    let mut p = Profile::open(&d);
    assert!(p.settings.permissions.is_empty());
    p.dirty_settings = true;
    assert!(!p.save());
    let p = Profile::open_with(&d, Some(reset));
    assert_eq!(p.settings.permissions, [("preferencia".to_string(), 1)]);
    let _ = std::fs::remove_dir_all(&d);
}

#[test]
fn las_descargas_tomadas_llegan_sin_las_borradas() {
    let d = folder("descargas");
    let record = |id, started| DownloadRecord {
        id,
        url: "https://a.example/f".into(),
        path: "f".into(),
        name: "f".into(),
        received: 1,
        total: 1,
        state: DL_IN_PROGRESS,
        started,
    };
    let mut p = Profile::open(&d);
    p.downloads = vec![record(1, 100), record(2, 200)];
    p.dirty_downloads = true;
    assert!(p.save());
    let held = hold(&d.join(F_DOWNLOADS), 0);
    let mut p = Profile::open(&d);
    p.forget_downloads(150);
    assert!(!p.save());
    drop(held);
    let got = p.reread(true);
    assert_eq!(got.downloads.iter().map(|r| (r.id, r.state)).collect::<Vec<_>>(), [(1, DL_FAILED)]);
    let _ = std::fs::remove_dir_all(&d);
}

#[test]
fn el_archivo_de_pestanas_tomado_no_se_reescribe() {
    let d = folder("pestanas");
    let mut p = Profile::open(&d);
    let area = SessionArea { window: 0, tab: 0, url: "https://a.example/".into(), items: Vec::new() };
    assert!(p.save_session_storage(std::slice::from_ref(&area)));
    let file = d.join(F_SESSION_STORAGE);
    let original = std::fs::read(&file).unwrap();
    let held = hold(&file, 0);
    let mut p = Profile::open(&d);
    assert!(p.read_session_storage().is_empty());
    drop(held);
    assert!(p.save_session_storage(&[]), "lo de ahora va al lado");
    assert_eq!(std::fs::read(&file).unwrap(), original);
    let _ = std::fs::remove_dir_all(&d);
}

#[test]
fn lo_danado_se_aparta() {
    let d = folder("danado");
    std::fs::create_dir_all(&d).unwrap();
    std::fs::write(d.join(F_HISTORY), b"basura").unwrap();
    let mut p = Profile::open(&d);
    assert!(p.history.entries().is_empty());
    assert_eq!(std::fs::read(d.join("historial.bin.apartado")).unwrap(), b"basura");
    visit(&mut p, "https://a.example/");
    assert!(p.save());
    p.clear_history_since(-1);
    assert!(!d.join("historial.bin.apartado").exists());
    let _ = std::fs::remove_dir_all(&d);
}

/// Borrar todo sin haber podido leer ni borrar: se apunta y se borra en cuanto se deja.
#[test]
fn borrar_todo_que_no_se_deja_se_cumple_despues() {
    for reinicia in [false, true] {
        let d = folder(&format!("no-se-deja-{reinicia}"));
        let mut p = Profile::open(&d);
        visit(&mut p, "https://a.example/");
        p.downloads = vec![DownloadRecord {
            id: 1,
            url: "https://a.example/f".into(),
            path: "f".into(),
            name: "f".into(),
            received: 1,
            total: 1,
            state: DL_COMPLETE,
            started: 100,
        }];
        p.dirty_downloads = true;
        assert!(p.save());
        let files = [F_HISTORY, F_DOWNLOADS];
        let held = files.map(|f| hold(&d.join(f), 0));
        let mut p = Profile::open(&d);
        // Con una carpeta donde iria la marca de borrado, tampoco se puede dejar.
        let asides = files.map(|f| d.join(format!("{f}.nuevo")));
        asides.iter().for_each(|a| std::fs::create_dir(a).unwrap());
        p.clear_history_since(-1);
        p.forget_downloads(0);
        drop(held);
        asides.iter().for_each(|a| std::fs::remove_dir(a).unwrap());
        let got = if reinicia {
            p = Profile::open(&d);
            Vec::new()
        } else {
            p.reread(false).downloads
        };
        assert!(got.is_empty() && p.downloads.is_empty() && p.history.entries().is_empty(), "han vuelto (reinicia: {reinicia})");
        assert!(p.save());
        let p = Profile::open(&d);
        assert!(p.history.entries().is_empty() && p.downloads.is_empty());
        let _ = std::fs::remove_dir_all(&d);
    }
}

/// En un perfil de otra cuenta, «borrar datos» se lleva lo de antes, lo nuevo y lo apartado.
#[test]
fn borrar_datos_se_lleva_lo_de_antes_lo_nuevo_y_lo_apartado() {
    let d = folder("copiado-borrar");
    let mut p = Profile::open(&d);
    visit(&mut p, "https://a.example/");
    assert!(p.save());
    let file = d.join(F_HISTORY);
    let mut other = std::fs::read(&file).unwrap();
    *other.last_mut().unwrap() ^= 1;
    std::fs::write(&file, &other).unwrap();
    let kept = d.join(format!("{F_HISTORY}.apartado"));
    std::fs::write(&kept, &other).unwrap();
    let mut p = Profile::open(&d);
    visit(&mut p, "https://b.example/");
    assert!(!p.save(), "queda pendiente");
    let side = sillar_sys::replace::beside(&file);
    assert!(side.exists());
    p.clear_history_since(-1);
    assert!(p.save());
    assert!(!side.exists() && !kept.exists());
    assert!(Profile::open(&d).history.entries().is_empty());
    let _ = std::fs::remove_dir_all(&d);
}

#[test]
fn el_local_storage_tomado_se_junta_sin_lo_borrado() {
    let set = |s: &LocalStorage, origin: &str, key: &str, value: &str| {
        s.apply(origin, origin, &StorageOp::Set { key: key.into(), value: value.into() });
    };
    let items = |s: &LocalStorage| {
        let mut v = Vec::new();
        for o in s.origins() {
            v.extend(s.area(&o, &o).into_iter().map(|(k, val)| format!("{o} {k}={val}")));
        }
        v
    };
    let d = folder("local");
    let p = Profile::open(&d);
    let s = LocalStorage::new();
    for (key, value) in [("se-queda", "disco"), ("se-quita", "disco"), ("se-cambia", "disco")] {
        set(&s, "https://a.example", key, value);
    }
    set(&s, "https://b.example", "k", "disco");
    set(&s, "https://sale.example", "k", "disco");
    assert!(p.flush_storage(&s));
    let file = d.join(F_STORAGE);
    let original = std::fs::read(&file).unwrap();
    let held = hold(&file, 0);
    let mut p = Profile::open(&d);
    let s = LocalStorage::new();
    p.open_storage(&s);
    assert!(s.is_held() && s.origins().is_empty());
    set(&s, "https://a.example", "se-cambia", "ahora");
    s.apply("https://a.example", "https://a.example", &StorageOp::Remove { key: "se-quita".into() });
    s.clear_host("b.example");
    assert!(!p.flush_storage(&s), "queda pendiente");
    p.reread_storage(&s, false, |_| false);
    assert!(s.is_held());
    drop(held);
    assert_eq!(std::fs::read(&file).unwrap(), original, "pisado");
    p.reread_storage(&s, true, |o| o == "https://sale.example");
    assert!(!s.is_held());
    assert_eq!(items(&s), ["https://a.example se-cambia=ahora", "https://a.example se-queda=disco"]);
    assert!(p.flush_storage(&s));
    assert!(!d.join("almacenamiento.bin.borrar").exists());

    // Lo borrado sin leer se cumple al arrancar otra vez, y borrarlo todo no necesita leerlo.
    let held = hold(&file, 0);
    let mut p = Profile::open(&d);
    let s = LocalStorage::new();
    p.open_storage(&s);
    s.apply("https://a.example", "https://a.example", &StorageOp::Remove { key: "se-queda".into() });
    p.reread_storage(&s, false, |_| false);
    drop((p, held));
    let mut p = Profile::open(&d);
    let s = LocalStorage::new();
    p.open_storage(&s);
    assert_eq!(items(&s), ["https://a.example se-cambia=ahora"]);
    assert!(p.flush_storage(&s));
    let held = hold(&file, 4);
    let mut p = Profile::open(&d);
    let s = LocalStorage::new();
    p.open_storage(&s);
    s.clear();
    p.reread_storage(&s, false, |_| false);
    assert!(!s.is_held() && s.origins().is_empty());
    drop(held);
    assert!(p.flush_storage(&s));
    let mut p = Profile::open(&d);
    let s = LocalStorage::new();
    p.open_storage(&s);
    assert!(s.origins().is_empty(), "ha vuelto");
    let _ = std::fs::remove_dir_all(&d);
}

/// Pone en `path` un numero de formato del archivo.
fn version(path: &Path, v: u8) {
    let mut raw = std::fs::read(path).unwrap();
    raw[4] = v;
    std::fs::write(path, raw).unwrap();
}

/// Volver a una version anterior: lo de un formato posterior ni se aparta ni se pisa, se trabaje
/// lo que se trabaje y por muchos arranques que pasen, y al volver sigue ahi.
#[test]
fn lo_de_una_version_posterior_queda_como_esta() {
    let d = folder("posterior");
    let mut p = Profile::open(&d);
    let storage = LocalStorage::new();
    p.open_storage(&storage);
    p.settings.theme = THEME_DARK;
    p.dirty_settings = true;
    visit(&mut p, "https://a.example/");
    p.toggle_bookmark("https://a.example/", "A");
    p.downloads.push(DownloadRecord { id: 1, url: "u".into(), path: "p".into(), name: "n".into(), received: 1, total: 1, state: DL_COMPLETE, started: now() });
    p.dirty_downloads = true;
    p.save_session(window("https://a.example/"));
    let back = [SessionBack { window: 0, tab: 0, url: "https://a.example/".into(), entries: Vec::new(), current: 0 }];
    let areas = [SessionArea { window: 0, tab: 0, url: "https://a.example/".into(), items: Vec::new() }];
    let scroll = [SessionScroll { window: 0, tab: 0, url: "https://a.example/".into(), at: (0.0, 5.0) }];
    assert!(p.save_session_back(&back) && p.save_session_storage(&areas) && p.save_session_scroll(&scroll));
    storage.apply("https://a.example", "https://a.example", &StorageOp::Set { key: "k".into(), value: "v".into() });
    assert!(p.save() && p.flush_storage(&storage));
    let mut passwords = crate::passwords::PasswordStore::open(Some(&d));
    passwords.set_never("https://a.example", true);
    assert!(passwords.save());
    let names = [
        F_SETTINGS,
        "ajustes-copia.bin",
        F_HISTORY,
        F_BOOKMARKS,
        F_DOWNLOADS,
        F_SESSION,
        F_SESSION_BACK,
        F_SESSION_STORAGE,
        F_SESSION_SCROLL,
        F_STORAGE,
        "contrasenas.bin",
    ];
    for name in names {
        version(&d.join(name), 2);
    }
    let original: Vec<Vec<u8>> = names.iter().map(|n| std::fs::read(d.join(n)).unwrap()).collect();
    for start in 0..4 {
        let mut p = Profile::open(&d);
        let storage = LocalStorage::new();
        p.open_storage(&storage);
        p.settings.theme = THEME_LIGHT;
        p.dirty_settings = true;
        visit(&mut p, "https://b.example/");
        p.toggle_bookmark(&format!("https://b.example/{start}"), "B");
        p.dirty_downloads = true;
        p.save_session(window("https://b.example/"));
        p.save_session_back(&back);
        p.save_session_storage(&areas);
        p.save_session_scroll(&scroll);
        p.reread(true);
        p.save();
        p.flush_storage(&storage);
        let mut passwords = crate::passwords::PasswordStore::open(Some(&d));
        passwords.set_never("https://b.example", true);
        passwords.save();
        for (name, was) in names.iter().zip(&original) {
            assert_eq!(&std::fs::read(d.join(name)).unwrap(), was, "{name}, arranque {start}");
        }
    }
    let left: Vec<String> = std::fs::read_dir(&d).unwrap().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
    assert!(!left.iter().any(|n| n.contains(".apartado") || n.ends_with(".fallos")), "{left:?}");
    // De vuelta a la version que lo escribio: esta lo suyo, con lo que se hizo entretanto.
    for name in names {
        version(&d.join(name), 1);
    }
    let p = Profile::open(&d);
    assert_eq!(urls(&p), ["https://a.example/", "https://b.example/"]);
    assert!(p.is_bookmarked("https://a.example/") && p.is_bookmarked("https://b.example/3"));
    let _ = std::fs::remove_dir_all(&d);
}

/// El numero de formato que va dentro de un archivo de pestanas tambien cuenta, aunque se escriba
/// sin haberlo leido; borrar el historial si se lo lleva.
#[test]
fn las_pestanas_de_un_formato_posterior_no_se_pisan() {
    let d = folder("pestanas-posteriores");
    let mut p = Profile::open(&d);
    let files = [
        (F_SESSION_BACK, E_SESSION_BACK, SESSION_BACK_FORMAT),
        (F_SESSION_FORMS, E_SESSION_FORMS, SESSION_FORMS_FORMAT),
        (F_SESSION_SCROLL, E_SESSION_SCROLL, SESSION_SCROLL_FORMAT),
    ];
    for (name, entropy, format) in files {
        save_file(&d.join(name), Some(entropy), &encode(&(format + 1, 0u32))).unwrap();
    }
    let original: Vec<Vec<u8>> = files.iter().map(|f| std::fs::read(d.join(f.0)).unwrap()).collect();
    let back = [SessionBack { window: 0, tab: 0, url: "https://b.example/".into(), entries: Vec::new(), current: 0 }];
    let forms = [SessionForm { window: 0, tab: 0, tab_url: "u".into(), key: "k".into(), frame: Vec::new(), form: Default::default() }];
    let scroll = [SessionScroll { window: 0, tab: 0, url: "https://b.example/".into(), at: (0.0, 5.0) }];
    assert!(p.save_session_back(&back));
    assert!(p.save_session_forms(&forms));
    assert!(p.save_session_scroll(&scroll));
    for (file, was) in files.iter().zip(&original) {
        assert_eq!(&std::fs::read(d.join(file.0)).unwrap(), was, "{}", file.0);
    }
    // Lo de ahora esta al lado y es lo que se restaura.
    let mut p = Profile::open(&d);
    assert_eq!(p.read_session_back().len(), 1);
    p.clear_history_since(-1);
    for (name, ..) in files {
        assert!(!sillar_sys::replace::exists(&d.join(name)), "{name}");
    }
    let _ = std::fs::remove_dir_all(&d);
}
