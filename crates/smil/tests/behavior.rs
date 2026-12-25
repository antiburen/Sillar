//! Tiempos, sincronia y valores de las animaciones, sobre documentos pequenos.
#![forbid(unsafe_code)]

use rsm_dom::{Document, NodeId};
use rsm_smil::{Timeline, Wake, is_animator, limits};

fn load(body: &str) -> (Document, Vec<NodeId>) {
    let doc = rsm_html::parse_document(&format!("<!DOCTYPE html><svg>{body}</svg>"), rsm_html::ParserOptions::default());
    let found = doc.descendants(doc.root()).filter(|&n| doc.element(n).is_some_and(|e| is_animator(&e.name.as_str()))).collect();
    (doc, found)
}

/// La linea de tiempo de `body`; el valor de partida es el atributo del documento.
fn timeline(body: &str) -> (Document, Timeline) {
    let (doc, found) = load(body);
    let mut t = Timeline::default();
    t.sync(&doc, &found, &|n, a| doc.attr(n, a).map(str::to_string));
    (doc, t)
}

/// Lo que se anima en el segundo `at`, como `id.atributo=valor`.
fn values(doc: &Document, t: &mut Timeline, at: f64) -> String {
    t.advance(at);
    let changes = t.sample();
    changes.iter().map(|c| format!("{}.{}={}", doc.attr(c.target, "id").unwrap_or("?"), c.attribute, c.value)).collect::<Vec<_>>().join(" ")
}

fn check(body: &str, expected: &[(f64, &str)]) {
    let (doc, mut t) = timeline(body);
    for &(at, want) in expected {
        assert_eq!(values(&doc, &mut t, at), want, "en {at}");
    }
}

#[test]
fn from_to_values_and_freeze() {
    check(
        "<rect id=r x=5><animate attributeName=x from=10 to=20 dur=2s /></rect>",
        &[(0.0, "r.x=10"), (1.0, "r.x=15"), (1.99, "r.x=19.95"), (2.0, ""), (3.0, "")],
    );
    check(
        "<rect id=r><animate attributeName=width values='0px;10px;30px;' dur=1s fill=freeze repeatCount=2 /></rect>",
        &[(0.25, "r.width=5px"), (0.75, "r.width=20px"), (1.25, "r.width=5px"), (2.0, "r.width=30px"), (9.0, "r.width=30px")],
    );
    // Parada a mitad de una repeticion, y hacia atras.
    check("<rect id=r><animate attributeName=x from=0 to=10 dur=1s repeatDur=2.5s fill=freeze /></rect>", &[(5.0, "r.x=5"), (0.5, "r.x=5"), (2.25, "r.x=2.5")]);
}

#[test]
fn to_by_additive_and_accumulate() {
    check("<rect id=r x=10><animate attributeName=x to=20 dur=2s /></rect>", &[(1.0, "r.x=15")]);
    check("<rect id=r x=10><animate attributeName=x by=20 dur=2s /></rect>", &[(1.0, "r.x=20")]);
    check("<rect id=r x=10><animate attributeName=x from=1 by=2 dur=2s /></rect>", &[(1.0, "r.x=2")]);
    check("<rect id=r x=10><animate attributeName=x from=0 to=4 additive=sum dur=2s /></rect>", &[(1.0, "r.x=12")]);
    check(
        "<rect id=r><animate attributeName=x from=0 to=10 dur=1s repeatCount=3 accumulate=sum fill=freeze /></rect>",
        &[(0.5, "r.x=5"), (1.5, "r.x=15"), (2.5, "r.x=25"), (3.0, "r.x=30")],
    );
}

#[test]
fn key_times_splines_discrete_and_paced() {
    let kt = "<rect id=r><animate attributeName=x values='0;10;20' keyTimes='0;0.8;1' dur=1s /></rect>";
    check(kt, &[(0.4, "r.x=5"), (0.9, "r.x=15")]);
    check("<rect id=r><animate attributeName=x values='0;10;40' calcMode=paced keyTimes='0;0.9;1' dur=1s /></rect>", &[(0.5, "r.x=20")]);
    check("<rect id=r><animate attributeName=x values='1;2;3;4' calcMode=discrete dur=1s /></rect>", &[(0.24, "r.x=1"), (0.26, "r.x=2"), (0.99, "r.x=4")]);
    let spline = "<rect id=r><animate attributeName=x values='0;100' calcMode=spline keySplines='0.5 0 0.5 1' dur=1s /></rect>";
    let (doc, mut t) = timeline(spline);
    let at = |v: String| v.trim_start_matches("r.x=").parse::<f64>().unwrap();
    assert!((at(values(&doc, &mut t, 0.5)) - 50.0).abs() < 0.01);
    assert!(at(values(&doc, &mut t, 0.25)) < 15.0);
    // Mal escrito, no hace nada.
    for bad in ["keyTimes='0;0.5' values='0;1;2'", "keyTimes='0;0.5;0.9' values='0;1;2'", "calcMode=spline values='0;1'", "values='0;1' keyTimes='1;0'"] {
        check(&format!("<rect id=r><animate attributeName=x {bad} dur=1s /></rect>"), &[(0.5, "")]);
    }
}

#[test]
fn colours_paths_and_words() {
    check("<rect id=r><animate attributeName=fill values='red;#0000ff' dur=1s /></rect>", &[(0.5, "r.fill=rgb(128, 0, 128)")]);
    check("<path id=p><animate attributeName=d from='M0 0L10-10' to='M10,10 L20 0' dur=1s /></path>", &[(0.5, "p.d=M5,5 L15 -5")]);
    check(
        "<rect id=r><animate attributeName=visibility from=hidden to=visible dur=1s /></rect>",
        &[(0.4, "r.visibility=hidden"), (0.6, "r.visibility=visible")],
    );
    check("<rect id=r><set attributeName=display to=none begin=1s /></rect>", &[(0.5, ""), (1.0, "r.display=none"), (99.0, "r.display=none")]);
}

#[test]
fn transforms() {
    let spin = "<g id=g><animateTransform attributeName=transform type=rotate from='0 12 12' to='360 12 12' dur=1s repeatCount=indefinite /></g>";
    check(spin, &[(0.25, "g.transform=rotate(90 12 12)"), (7.5, "g.transform=rotate(180 12 12)")]);
    check(
        "<g id=g transform='translate(1 1)'><animateTransform attributeName=transform type=scale from=1 to=3 additive=sum dur=2s /></g>",
        &[(1.0, "g.transform=translate(1 1) scale(2 2)")],
    );
    check(
        "<g id=g><animateTransform attributeName=transform type=translate values='0;10' dur=1s accumulate=sum repeatCount=2 />\
         <animateTransform attributeName=transform type=rotate from=0 to=90 dur=2s additive=sum /></g>",
        &[(1.5, "g.transform=translate(15 0) rotate(67.5 0 0)")],
    );
    // Solo con `to`: desde la transformacion de ese tipo que hubiera, y la sustituye.
    let to = |base: &str| format!("<g id=g {base}><animateTransform attributeName=transform type=translate to='8 8' additive=sum dur=2s /></g>");
    check(&to("transform='translate(4)'"), &[(1.0, "g.transform=translate(6 4)")]);
    check(&to("transform='scale(2)'"), &[(1.0, "g.transform=translate(4 4)")]);
    let paced = "<g id=g><animateTransform attributeName=transform type=translate values='0 0;3 4;3 40' calcMode=paced dur=1s /></g>";
    check(paced, &[(0.5, "g.transform=translate(3 4)")]);
}

#[test]
fn targets_and_priority() {
    // Por `href` y por `xlink:href`; la que empieza despues manda.
    check(
        "<rect id=r x=1 /><set href='#r' attributeName=x to=2 /><set xlink:href='#r' attributeName=x to=3 begin=1s />\
         <set href='#nadie' attributeName=x to=9 />",
        &[(0.0, "r.x=2"), (1.0, "r.x=3")],
    );
}

#[test]
fn begins_follow_other_animations() {
    // La forma de los indicadores de carga: uno detras de otro, y vuelta a empezar.
    let spinner = "<circle id=a><animate id=one attributeName=r values='0;3' dur=1s begin='0;two.end+0.25s' /></circle>\
                   <circle id=b><animate id=two attributeName=r values='0;3' dur=1s begin=one.begin+0.5s /></circle>";
    check(spinner, &[(0.25, "a.r=0.75"), (0.75, "a.r=2.25 b.r=0.75"), (1.25, "b.r=2.25"), (1.6, ""), (2.0, "a.r=0.75"), (2.5, "a.r=2.25 b.r=0.75")]);
    check(spinner, &[(175.75, "a.r=2.25 b.r=0.75")]);
    // `end` por sincronia corta.
    check(
        "<rect id=r><set id=s attributeName=x to=1 end=t.begin /></rect><rect><set id=t attributeName=x to=1 begin=2s /></rect>",
        &[(1.0, "r.x=1"), (2.0, "?.x=1")],
    );
}

#[test]
fn end_and_restart() {
    check("<rect id=r><set attributeName=x to=1 begin='0;5s' end=2s /></rect>", &[(1.0, "r.x=1"), (2.0, ""), (5.5, "")]);
    let long = |restart: &str| format!("<rect id=r><animate attributeName=x from=0 to=8 dur=4s begin='0;2s;5s' restart={restart} /></rect>");
    check(&long("always"), &[(3.0, "r.x=2"), (5.5, "r.x=1")]);
    check(&long("whenNotActive"), &[(3.0, "r.x=6"), (5.5, "r.x=1")]);
    check(&long("never"), &[(3.0, "r.x=6"), (5.5, "")]);
}

#[test]
fn hostile_timing_ends() {
    // Ciclos sin avance se cortan solos.
    check(
        "<rect id=r><set id=a attributeName=x to=1 begin='0;b.begin;b.end' /><set id=b attributeName=y to=1 begin='a.begin;a.end' dur=1s /></rect>",
        &[(0.0, "r.x=1 r.y=1"), (50.5, "r.x=1 r.y=1")],
    );
    check(
        "<rect id=r><set id=a attributeName=x to=1 begin='0;b.begin-1s' dur=1s /><set id=b attributeName=y to=1 begin='a.begin-1s' dur=1s /></rect>",
        &[(0.0, "r.x=1")],
    );
    // Uno que casi no avanza: miles de intervalos y la sincronia se para, sin colgar.
    let (doc, mut t) = timeline("<rect id=r><set id=a attributeName=x to=1 dur=1ms begin='0;a.end+0.000001ms' /></rect>");
    values(&doc, &mut t, 1.0);
    assert!(t.steps() >= 1000);
    values(&doc, &mut t, 1e9);
    assert!(t.steps() <= (limits::MAX_STEPS + limits::MAX_JUMP) as u64);
    assert_eq!(t.wake(), Wake::Never);
    // Duracion diminuta sin fin: se calcula, no se recorre.
    let (doc, mut t) = timeline("<rect id=r><animate attributeName=x from=0 to=1 dur=0.000000001s repeatCount=indefinite /></rect>");
    values(&doc, &mut t, 1e8);
    assert_eq!((t.steps(), t.wake()), (1, Wake::Frame));
    // Numeros que no lo son.
    let wild = ["1e38", "1e400", "inf", "NaN", "-1", "", "99999999999999999999h", "1:99"];
    for v in wild {
        let body = format!(
            "<rect id=r x=1><animate attributeName=x values='{v};{v}' dur='{v}' begin='{v}' end='{v}' repeatCount='{v}' repeatDur='{v}' \
             keyTimes='0;{v}' keySplines='{v} {v} {v} {v}' calcMode=spline accumulate=sum additive=sum fill=freeze /></rect>"
        );
        let (doc, mut t) = timeline(&body);
        for at in [0.0, 1.0, 1e40, f64::NAN, f64::INFINITY, -5.0] {
            let out = values(&doc, &mut t, at);
            assert!(!out.contains("inf") && !out.contains("NaN"), "{v} {out}");
        }
    }
    // Mas animaciones de las que se atienden.
    let many = "<set attributeName=x to=1 />".repeat(limits::MAX_ANIMATORS + 100);
    let (doc, mut t) = timeline(&format!("<rect id=r>{many}</rect>"));
    assert_eq!(values(&doc, &mut t, 1.0), "r.x=1");
}

#[test]
fn animated_links_never_run_script() {
    let body = "<a id=a href='#ok'><set attributeName=href to=' \tJaVa\nScript:alert(1)' /></a>\
                <a id=b href='#ok'><animate attributeName=xlink:href values='javascript:x;javascript:y' dur=1s /></a>\
                <a id=c href='#ok'><set attributeName=href to='#otro' /></a>";
    check(body, &[(0.5, "c.href=#otro")]);
}

#[test]
fn wake_only_when_something_will_change() {
    let wake = |body: &str, at: f64| {
        let (doc, mut t) = timeline(body);
        values(&doc, &mut t, at);
        t.wake()
    };
    assert_eq!(wake("<rect><set attributeName=x to=1 /></rect>", 0.0), Wake::Never);
    assert_eq!(wake("<rect><set attributeName=x to=1 begin=3s /></rect>", 0.0), Wake::At(3.0));
    assert_eq!(wake("<rect><set attributeName=x to=1 dur=2s /></rect>", 0.0), Wake::At(2.0));
    let once = "<rect><animate attributeName=x from=0 to=1 dur=1s fill=freeze /></rect>";
    assert_eq!((wake(once, 0.5), wake(once, 2.0)), (Wake::Frame, Wake::Never));
    assert!(timeline("<rect />").1.is_empty());
}

/// Muchos enlaces que salen de una animacion que se reinicia sola: ni la cola ni el trabajo
/// crecen sin fin.
#[test]
fn a_restarting_source_with_many_listeners_is_bounded() {
    let mut body = String::from("<rect id=r><set id=a attributeName=x to=1 begin='0;a.begin+0.001ms' />");
    let begin: String = (0..256).map(|i| format!("a.begin+{}s;", i + 100)).collect();
    for _ in 0..limits::MAX_ANIMATORS - 1 {
        body.push_str(&format!("<set attributeName=y to=1 begin='{begin}' />"));
    }
    body.push_str("</rect>");
    let (doc, mut t) = timeline(&body);
    values(&doc, &mut t, 0.00005);
    assert!(t.queued() <= limits::MAX_QUEUE, "{}", t.queued());
    let began = std::time::Instant::now();
    for frame in 1..200 {
        values(&doc, &mut t, f64::from(frame) / 60.0);
    }
    assert!(t.queued() <= limits::MAX_QUEUE && began.elapsed().as_secs() < 20, "{} {:?}", t.queued(), began.elapsed());
    println!("cola {} en {:?}", t.queued(), began.elapsed());
}

/// Miles de sumas sobre un mismo valor: ni lo que sale ni el trabajo de cada muestra crecen sin fin.
#[test]
fn many_sums_on_one_value_are_bounded() {
    let spin = "<animateTransform attributeName=transform type=rotate from=0 to=90 dur=1s additive=sum />".repeat(limits::MAX_ANIMATORS);
    let (doc, mut t) = timeline(&format!("<g id=g>{spin}</g>"));
    let began = std::time::Instant::now();
    for frame in 0..20 {
        assert!(values(&doc, &mut t, f64::from(frame) / 40.0).len() <= limits::MAX_TRANSFORM + 16);
    }
    println!("transform {:?}", began.elapsed());
    let long = "1 ".repeat(30_000);
    let add = "<animate attributeName=x values='1;2' dur=1s additive=sum />".repeat(limits::MAX_ANIMATORS);
    let (doc, mut t) = timeline(&format!("<rect id=r x='{long}'>{add}</rect>"));
    let began = std::time::Instant::now();
    values(&doc, &mut t, 0.5);
    println!("numeros {:?}", began.elapsed());
    assert!(began.elapsed().as_secs() < 5);
}
