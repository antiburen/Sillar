//! Lo que decide el navegador ante lo que diga un renderer, sea el que sea.

use super::LocalDoc;
use crate::host::{DocContext, Processes, SiteKey};
use crate::network::broker::{Reject, build_request};
use sillar_fsaccess::Places;
use sillar_protocol as p;
use sillar_url::{Site, Url};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

fn file_url(p: &Path) -> String {
    format!("file:///{}", p.display().to_string().replace('\\', "/"))
}

fn doc(url: &str, local: Option<LocalDoc>) -> DocContext {
    let url = Url::parse(url).unwrap();
    DocContext {
        origin: url.origin(),
        top_site: Site::from_url(&url),
        top_origin: url.origin(),
        url,
        address_space: sillar_net::AddressSpace::Local,
        isolation: Default::default(),
        policy: Default::default(),
        sandbox: 0,
        top_file: local.as_ref().and_then(|l| l.store.clone()),
        local,
    }
}

fn ask(doc: &DocContext, url: &str, method: &str, dest: p::Destination, mode: p::RequestMode) -> Result<Option<PathBuf>, Reject> {
    let body = (method == "POST").then(|| sillar_net::Body::from(b"x".to_vec()));
    let r = build_request(
        doc,
        url,
        method,
        &[],
        body,
        dest,
        mode,
        p::Credentials::SameOrigin,
        p::CacheMode::Default,
        p::RedirectMode::Follow,
        p::ReferrerPolicy::Default,
    )?;
    Ok(r.local.map(|read| read.file))
}

#[test]
fn the_browser_gives_a_file_only_to_a_document_of_the_disk_and_for_what_it_is() {
    use p::Destination as D;
    use p::RequestMode as M;
    let base = std::env::temp_dir().join(format!("sillar-host-disco-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    let home = base.join("yo");
    let docs = home.join("Downloads");
    std::fs::create_dir_all(docs.join("sub")).unwrap();
    for f in ["a.html", "c.js", "i.png", "f.ttf", "sub/g.png", "../secreto.png", "d.json"] {
        std::fs::write(docs.join(f), b"x").unwrap();
    }
    let var = |name: &str| (name == "USERPROFILE").then(|| home.clone().into_os_string());
    let places = Arc::new(Places::from_env(var, &[], &[]));
    let url = file_url(&docs.join("a.html"));
    let parsed = Url::parse(&url).unwrap();
    let disk = doc(&url, LocalDoc::loaded(places, Default::default(), &parsed, None));
    let here = |name: &str| file_url(&docs.join(name));

    // Lo suyo, para lo que es.
    for (name, dest, mode) in [("c.js", D::Script, M::NoCors), ("i.png", D::Image, M::NoCors), ("sub/g.png", D::Image, M::NoCors), ("f.ttf", D::Font, M::Cors)]
    {
        assert!(matches!(ask(&disk, &here(name), "GET", dest, mode), Ok(Some(_))), "{name}");
    }
    // Ni con `fetch`, ni para un worker, ni con CORS, ni escribiendo, ni para otra cosa.
    for (name, method, dest, mode) in [
        ("d.json", "GET", D::Empty, M::Cors),
        ("d.json", "GET", D::Empty, M::NoCors),
        ("d.json", "GET", D::Empty, M::SameOrigin),
        ("c.js", "GET", D::Worker, M::SameOrigin),
        ("c.js", "GET", D::Script, M::Cors),
        ("i.png", "GET", D::Image, M::Cors),
        ("c.js", "POST", D::Script, M::NoCors),
        ("c.js", "HEAD", D::Script, M::NoCors),
        ("d.json", "GET", D::Script, M::NoCors),
        ("c.js", "GET", D::Image, M::NoCors),
    ] {
        assert!(ask(&disk, &here(name), method, dest, mode).is_err(), "{name} {method} {dest:?} {mode:?}");
    }
    // Lo de fuera de su carpeta, se escriba como se escriba.
    let outside = file_url(&home.join("secreto.png"));
    for target in [
        outside.clone(),
        here("../secreto.png"),
        here("sub/../../secreto.png"),
        here("%2e%2e/secreto.png"),
        here("..%2Fsecreto.png"),
        here("..%5Csecreto.png"),
        here("i.png::$DATA"),
        here("i.png%3a%3a$DATA"),
        here("i.png."),
        "file://127.0.0.1/compartida/i.png".to_string(),
        "file:////127.0.0.1/compartida/i.png".to_string(),
        "file:///%5C%5C.%5Cpipe%5Cx.png".to_string(),
    ] {
        assert!(ask(&disk, &target, "GET", D::Image, M::NoCors).is_err(), "{target}");
    }

    // Una pagina de la red, una `data:` y un `about:` sin carpeta: ninguna lee nada.
    for from in ["https://a.example/pagina", "http://127.0.0.1:1/", "data:text/html,x", "about:blank"] {
        let web = doc(from, None);
        assert!(ask(&web, &here("i.png"), "GET", D::Image, M::NoCors).is_err(), "{from}");
        assert!(web.local_target(&parsed).is_none(), "{from}");
    }
    // Navegar, a lo que se ensena.
    assert!(disk.local_target(&parsed).is_some());
    assert!(disk.local_target(&Url::parse(&outside).unwrap()).is_none());

    // Cada documento del disco, en su proceso, que no es de nadie mas.
    let (one, two) = (SiteKey::for_url(&parsed, false), SiteKey::for_url(&parsed, false));
    assert!(one.is_local() && two.is_local() && one != two);
    assert!(!SiteKey::for_url(&Url::parse("data:text/html,x").unwrap(), false).is_local());
    assert!(!SiteKey::for_url(&Url::parse("https://a.example/").unwrap(), false).is_local());
    let _ = std::fs::remove_dir_all(&base);
}

/// El ajuste «todo el disco» ante el navegador: vale para lo que se carga despues, al quitarlo
/// tambien para lo abierto, y nunca da nada a la red.
#[test]
fn the_whole_disk_setting_opens_and_closes_what_the_browser_gives() {
    use p::Destination as D;
    use p::RequestMode as M;
    let base = std::env::temp_dir().join(format!("sillar-host-ajuste-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    let home = base.join("yo");
    let docs = home.join("Downloads");
    let data = home.join("datos");
    for dir in [&docs, &home.join("Documents"), &data] {
        std::fs::create_dir_all(dir).unwrap();
    }
    for f in [docs.join("a.html"), home.join("Documents").join("i.png"), data.join("i.png")] {
        std::fs::write(f, b"x").unwrap();
    }
    let var = |name: &str| (name == "USERPROFILE").then(|| home.clone().into_os_string());
    let places = Arc::new(Places::from_env(var, &[], &[]).with_data(std::slice::from_ref(&data)));
    let setting = Arc::new(AtomicBool::new(false));
    let url = file_url(&docs.join("a.html"));
    let parsed = Url::parse(&url).unwrap();
    let load = || doc(&url, LocalDoc::loaded(places.clone(), setting.clone(), &parsed, None));
    let other = file_url(&home.join("Documents").join("i.png"));
    let reads = |d: &DocContext, what: &str| ask(d, what, "GET", D::Image, M::NoCors).is_ok();

    let before = load();
    assert!(!reads(&before, &other), "de entrada, solo su carpeta");
    setting.store(true, Ordering::Relaxed);
    assert!(!reads(&before, &other), "lo abierto no gana acceso sin volver a cargar");
    let after = load();
    assert!(reads(&after, &other));
    assert!(after.local_target(&Url::parse(&file_url(&home.join("Documents").join("i.png"))).unwrap()).is_some());
    // Con todo el disco, lo que nunca.
    for never in [
        file_url(&data.join("i.png")),
        "file://127.0.0.1/compartida/i.png".to_string(),
        "file:////127.0.0.1/compartida/i.png".to_string(),
        "file:///%5C%5C127.0.0.1%5Ccompartida%5Ci.png".to_string(),
        "file:///%5C%5C.%5Cpipe%5Cx.png".to_string(),
        format!("{other}::$DATA"),
    ] {
        assert!(!reads(&after, &never), "{never}");
    }
    for (method, dest, mode) in [("GET", D::Empty, M::Cors), ("GET", D::Image, M::Cors), ("GET", D::Worker, M::SameOrigin), ("POST", D::Image, M::NoCors)] {
        assert!(ask(&after, &other, method, dest, mode).is_err(), "{method} {dest:?} {mode:?}");
    }
    for from in ["https://a.example/pagina", "http://127.0.0.1:1/", "data:text/html,x", "about:blank", "blob:https://a.example/1"] {
        let web = doc(from, None);
        assert!(!reads(&web, &other), "{from}");
        assert!(web.local_target(&parsed).is_none(), "{from}");
    }
    setting.store(false, Ordering::Relaxed);
    assert!(!reads(&after, &other), "quitarlo vale al momento");
    let _ = std::fs::remove_dir_all(&base);
}

#[test]
fn the_setting_is_off_unless_saved_as_on() {
    use super::{ALL_DISK_KEY, all_disk_setting, set_all_disk_setting};
    assert!(!all_disk_setting(&[]));
    for unknown in [0, 2, 3, u32::MAX] {
        assert!(!all_disk_setting(&[(ALL_DISK_KEY.to_string(), unknown)]), "{unknown}");
    }
    assert!(!all_disk_setting(&[("sistema:otra".to_string(), 1)]));
    let mut saved = Vec::new();
    set_all_disk_setting(&mut saved, true);
    set_all_disk_setting(&mut saved, true);
    assert_eq!(saved, [(ALL_DISK_KEY.to_string(), 1)]);
    // Es una preferencia: «restablecer permisos» no la toca.
    assert!(crate::network::scripts::ScriptPolicy::is_preference(ALL_DISK_KEY));
    set_all_disk_setting(&mut saved, false);
    assert!(saved.is_empty());
}

/// Lo que guarda un documento del disco va con la clave de su archivo, la que el navegador apunto
/// al cargarlo, y solo en quien puede guardar.
#[test]
fn each_file_has_its_own_storage_key() {
    use super::store_key;
    let base = std::env::temp_dir().join(format!("sillar-host-clave-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    std::fs::create_dir_all(&base).unwrap();
    for f in ["a.html", "b.html"] {
        std::fs::write(base.join(f), b"x").unwrap();
    }
    let key = |url: &str| store_key(&Url::parse(url).unwrap());
    let url = file_url(&base.join("a.html"));
    let a = key(&url).expect("clave");
    for other in [format!("{url}?v=2#x"), url.replacen("file:///", "file://localhost/", 1), url.replace("a.html", "a%2Ehtml")] {
        assert_eq!(key(&other).as_deref(), Some(&*a), "{other}");
    }
    // Ni un listado, ni un servidor ajeno, ni lo que no es del disco.
    let folder = format!("{}/", file_url(&base));
    for url in [&*folder, "file://127.0.0.1/c$/a.html", "file:////127.0.0.1/c$/a.html", "https://a.example/a.html", "data:text/html,x", "about:blank"] {
        assert_eq!(key(url), None, "{url}");
    }

    // En el documento: el del archivo y los que el escribe; aislado sin su origen, ninguno.
    let var = |name: &str| (name == "USERPROFILE").then(|| base.clone().into_os_string());
    let places = Arc::new(Places::from_env(var, &[], &[]));
    let parsed = Url::parse(&url).unwrap();
    let load = |sandbox: u32| {
        let mut d = doc(&url, LocalDoc::loaded(places.clone(), Default::default(), &parsed, None));
        d.sandbox = sandbox;
        d
    };
    let plain = load(0);
    assert_eq!(plain.store_origin().as_deref(), Some(&*a));
    assert_eq!(plain.top_file.as_deref(), Some(&*a));
    assert_ne!(plain.features() & sillar_protocol::frame_features::FILE_STORAGE, 0);
    assert!(plain.lent_local().is_some_and(|l| l.store.as_ref() == Some(&a)));
    let boxed = load(sillar_protocol::sandbox::ON | sillar_protocol::sandbox::SCRIPTS);
    assert_eq!(boxed.store_origin(), None);
    assert_eq!(boxed.features() & sillar_protocol::frame_features::FILE_STORAGE, 0);
    assert!(boxed.lent_local().is_some_and(|l| l.store.is_none()), "no presta lo que no tiene");
    let allowed = load(sillar_protocol::sandbox::ON | sillar_protocol::sandbox::SAME_ORIGIN);
    assert_eq!(allowed.store_origin().as_deref(), Some(&*a));
    // Lo de la red no tiene archivo, ni aunque alguien le diera el del que lo pidio.
    let web = doc("https://a.example/", None);
    assert_eq!(web.store_origin().as_deref(), Some("https://a.example"));
    assert_eq!(web.file_store(), None);
    let mut lent = doc("https://a.example/", LocalDoc::loaded(places.clone(), Default::default(), &parsed, None));
    assert_eq!(lent.file_store(), None, "con origen propio no usa la clave del archivo");
    lent.local = None;
    assert_eq!(doc("data:text/html,x", None).store_origin(), None);
    // Un marco de la red va particionado por el archivo de arriba, como por el sitio de arriba.
    let client = sillar_net::Client::new(sillar_net::Config { incognito: true, ..Default::default() }).unwrap();
    let net = crate::host::NetContext { client, storage: Arc::new(crate::storage::LocalStorage::new()), incognito: false };
    let mut framed = doc("https://a.example/marco", None);
    assert_ne!(crate::frames::storage_access::storage_partition(&framed, &net), *a);
    framed.top_file = plain.top_file.clone();
    assert_eq!(crate::frames::storage_access::storage_partition(&framed, &net), *a);
    assert_eq!(crate::storage_events::session_partition(true, &framed), *a);
    // Y lo que ese marco pide borrar con `Clear-Site-Data` es eso. El sitio de arriba de un archivo
    // es opaco y propio del documento: el de otro no llega a lo suyo.
    let cleared = |top: &Site, docs: &[&DocContext]| {
        let origin = Url::parse("https://a.example/").unwrap().origin();
        let clear = sillar_net::DataClear { origin, top: top.clone(), storage: true, cache: false };
        crate::site_data::cleared_areas(&clear, docs.iter().copied(), &net)
    };
    assert_eq!(cleared(&plain.top_site, &[&web, &plain]), (a.to_string(), a.to_string()));
    let another = load(0);
    assert_ne!(cleared(&another.top_site, &[&web, &plain]).0, *a);
    assert_eq!(cleared(&web.top_site, &[&web, &plain]), ("https://a.example".into(), String::new()));
    // El documento de otro, cargado con la carpeta que le pasa este, tiene la clave suya.
    let next = Url::parse(&file_url(&base.join("b.html"))).unwrap();
    let folder = Arc::new(sillar_net::LocalFolder { shown: base.clone(), root: base.canonicalize().unwrap(), deep: true, lent: true });
    let inherited = LocalDoc::loaded(places, Default::default(), &next, Some(folder)).unwrap();
    assert!(inherited.store.is_some_and(|k| k.ends_with("/b.html")));
    let _ = std::fs::remove_dir_all(&base);
}

/// Lo que guarda una entrada es por que carpeta se leyo, no el archivo: al repetirla se mira otra
/// vez con el ajuste de ahora.
#[test]
fn repeating_a_request_asks_again_what_may_be_read() {
    let base = std::env::temp_dir().join(format!("sillar-host-repetir-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    let docs = base.join("Downloads");
    std::fs::create_dir_all(&docs).unwrap();
    std::fs::create_dir_all(base.join("Documents")).unwrap();
    for f in [docs.join("a.html"), base.join("Documents").join("b.html")] {
        std::fs::write(f, b"x").unwrap();
    }
    let mut cfg = crate::host::HostConfig::default();
    cfg.fs.user_dir = Some(base.clone());
    let mut procs = Processes::new(cfg, Arc::new(crate::host::fonts::FontShare::system()), Arc::new(|| {}));
    procs.set_all_disk(true);
    let places = procs.places();
    let a = Url::parse(&file_url(&docs.join("a.html"))).unwrap();
    let opened = LocalDoc::loaded(places, procs.fs.all_disk.clone(), &a, None).unwrap();
    assert!(opened.asked_folder().is_none(), "lo abrio el usuario");
    let (own, outside) = (a.clone(), Url::parse(&file_url(&base.join("Documents").join("b.html"))).unwrap());
    let page = doc(a.as_str(), Some(opened));
    let asked = |url: &Url| {
        let mut r = sillar_net::Request::navigate(url.clone());
        r.local = page.local_target(url);
        r.initiator = Some(page.origin.clone());
        crate::Asked::of(&r)
    };
    let (own_entry, outside_entry) = (asked(&own), asked(&outside));
    let mut again = |entry: &crate::Asked, url: &Url| {
        let mut r = sillar_net::Request::navigate(url.clone());
        let ok = procs.repeat(entry, &mut r);
        // Si no, tampoco es una navegacion del usuario.
        assert!(r.initiator.is_some() && r.local.is_some() == ok);
        let was = ok;
        procs.set_all_disk(false);
        let mut r = sillar_net::Request::navigate(url.clone());
        let ok = procs.repeat(entry, &mut r);
        assert!(r.initiator.is_some() && r.local.is_some() == ok);
        procs.set_all_disk(true);
        (was, ok)
    };
    assert_eq!(again(&own_entry, &own), (true, true));
    assert_eq!(again(&outside_entry, &outside), (true, false));
    let _ = std::fs::remove_dir_all(&base);
}

/// Un enlace abierto por el usuario que lleva a otra carpeta no lee ni guarda nada: ni la carpeta
/// de donde esta ni lo de a donde va. Windows no deja crear enlaces a archivos sin permiso.
#[cfg(unix)]
#[test]
fn a_link_to_another_folder_neither_reads_nor_keeps() {
    let base = std::env::temp_dir().join(format!("sillar-host-enlace-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    let (hostile, victim) = (base.join("entregado"), base.join("victima"));
    std::fs::create_dir_all(&hostile).unwrap();
    std::fs::create_dir_all(&victim).unwrap();
    std::fs::write(victim.join("pagina.html"), b"<script src=lib.js></script>").unwrap();
    std::fs::write(hostile.join("lib.js"), b"x").unwrap();
    std::os::unix::fs::symlink(victim.join("pagina.html"), hostile.join("pagina.html")).unwrap();
    let var = |name: &str| (name == "HOME").then(|| base.clone().into_os_string());
    let places = Arc::new(Places::from_env(var, &[], &[]));
    let load = |p: &Path| LocalDoc::loaded(places.clone(), Default::default(), &Url::parse(&format!("file://{}", p.display())).unwrap(), None);
    assert!(load(&hostile.join("pagina.html")).is_none());
    assert!(load(&victim.join("pagina.html")).is_some_and(|d| d.store.is_some()));
    let _ = std::fs::remove_dir_all(&base);
}
