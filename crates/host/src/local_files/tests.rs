//! Lo que decide el navegador ante lo que diga un renderer, sea el que sea.

use super::LocalDoc;
use crate::host::{DocContext, SiteKey};
use crate::network::broker::{Reject, build_request};
use sillar_fsaccess::Places;
use sillar_protocol as p;
use sillar_url::{Site, Url};
use std::path::{Path, PathBuf};
use std::sync::Arc;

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
    let disk = doc(&url, LocalDoc::opened(places, &parsed));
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
