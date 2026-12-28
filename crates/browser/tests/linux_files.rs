//! Linux, de extremo a extremo: los selectores de archivos son los del portal del escritorio (uno de
//! mentira), para `<input type=file>`, File System Access, «Guardar como PDF», «Guardar como» y
//! «preguntar donde guardar». A la pagina no le llega mas que lo elegido ni puede proponer donde.
#![cfg(target_os = "linux")]
#![forbid(unsafe_code)]

mod desktop;

use sillar_sys::fake_portal::Value;
use sillar_sys::fake_portal::fake::{Bus, Desk, serve};
use std::os::unix::net::UnixListener;
use std::path::Path;
use std::sync::{Arc, Mutex};

const PAGE: &str = r#"<!DOCTYPE html><meta charset=utf-8><title>cargando</title><body style="margin:0;height:100vh">
<input id=one type=file accept=".txt,image/png" hidden><input id=many type=file multiple hidden><input id=folder type=file webkitdirectory hidden>
<a id=down href=/bajar hidden></a>
<script>
const check = (name, got, want) => console.log((JSON.stringify(got) === JSON.stringify(want) ? 'bien ' : 'FALLO ') + name + ' ' + JSON.stringify(got));
let next = null;
document.body.addEventListener('click', e => { if (e.target === document.body) { const f = next; next = null; if (f) f(); } });
// Espera al clic del guion y llama a `f` dentro de el.
const click = (step, f) => new Promise((done, fail) => { next = () => f().then(done, fail); document.title = step; });
const failed = p => p.then(() => 'sin error', e => e.name);
const all = async it => { const out = []; for await (const v of it) out.push(v); return out; };
// Lo que acaba en la entrada: sus archivos, o `cancel` si se cierra sin elegir.
const pick = input => new Promise(done => {
  input.onchange = () => done([...input.files]);
  input.oncancel = () => done('cancel');
  input.click();
});
const names = files => files === 'cancel' ? files : files.map(f => f.name);
(async () => {
  // El portal contesta con dos a quien pidio uno.
  const single = await click('p1-', () => pick(one));
  check('uno', [names(single), one.value, await single[0].text(), single[0].webkitRelativePath], [['a.txt'], 'C:\\fakepath\\a.txt', 'hola\n', '']);
  check('varios', names(await click('p2-', () => pick(many))), ['a.txt', 'con espacio.txt']);
  const inside = await click('p3-', () => pick(folder));
  check('carpeta', inside.map(f => f.webkitRelativePath).sort(), ['arbol/sub/y.txt', 'arbol/x.txt']);
  one.value = '';
  check('cancelar', names(await click('p4-', () => pick(one))), 'cancel');
  // Algo que no es un archivo de este equipo: ni eso ni lo demas.
  check('ajeno', names(await click('p5-', () => pick(many))), 'cancel');

  const opened = await click('p6-', () => showOpenFilePicker({ multiple: true, startIn: 'desktop' }));
  check('abrir', opened.map(h => h.name), ['a.txt', 'b.png']);
  const saved = await click('p7-', () => showSaveFilePicker({ suggestedName: 'nota.txt', startIn: opened[0] }));
  const w = await saved.createWritable();
  await w.write('guardado');
  await w.close();
  check('guardar', [saved.name, await (await saved.getFile()).text()], ['nuevo.txt', 'guardado']);
  check('nombre con carpetas', await click('p8-', () => failed(showSaveFilePicker({ suggestedName: '/etc/../x.txt' }))), 'AbortError');
  const dir = await click('p9-', () => showDirectoryPicker({ mode: 'readwrite', startIn: 'documents' }));
  check('directorio', [dir.name, (await all(dir.keys())).sort(), await failed(dir.getFileHandle('..')), await dir.resolve(opened[0])],
    ['arbol', ['sub', 'x.txt'], 'TypeError', null]);
  check('sin elegir', await click('p10-', () => failed(showOpenFilePicker())), 'AbortError');

  await click('p11-', async () => print());
  await click('p12-', async () => down.click());
})().catch(e => console.log('FALLO ' + e));
</script>"#;

/// Pone en `run/bus` un bus de sesion con su portal: `desk` contesta a sus dialogos.
fn portal(sandbox: &desktop::Sandbox, desk: Arc<Mutex<Desk>>) {
    let listener = UnixListener::bind(sandbox.0.join("run/bus")).unwrap();
    std::thread::spawn(move || {
        for mut stream in listener.incoming().flatten() {
            let desk = Some(Arc::clone(&desk));
            std::thread::spawn(move || {
                let mut bus = Bus::default();
                bus.desk = desk;
                serve(&mut stream, &mut bus, "")
            });
        }
    });
}

/// Lo que se le pidio a un dialogo: `OpenFile` o `SaveFile`, su titulo y sus opciones.
struct Asked(String, String, Vec<(String, Value)>);

impl Asked {
    fn option(&self, name: &str) -> Option<&Value> {
        self.2.iter().find(|o| o.0 == name).map(|o| &o.1)
    }

    fn text(&self, name: &str) -> Option<&str> {
        self.option(name).and_then(Value::as_str)
    }

    fn is(&self, name: &str) -> bool {
        self.option(name) == Some(&Value::Bool(true))
    }

    /// Los patrones de sus filtros, separados por `;` dentro de cada uno.
    fn filters(&self) -> Vec<String> {
        let Some(Value::Array(_, filters)) = self.option("filters") else { return Vec::new() };
        let patterns = |f: &Value| {
            let Value::Struct(f) = f else { return String::new() };
            let Some(Value::Array(_, list)) = f.get(1) else { return String::new() };
            let pattern = |p: &Value| if let Value::Struct(p) = p { p.get(1).and_then(Value::as_str).unwrap_or_default().to_string() } else { String::new() };
            list.iter().map(pattern).collect::<Vec<_>>().join(";")
        };
        filters.iter().map(patterns).collect()
    }

    fn folder(&self) -> Option<Vec<u8>> {
        let Some(Value::Array(_, bytes)) = self.option("current_folder") else { return None };
        Some(bytes.iter().filter_map(|b| if let Value::Byte(b) = b { Some(*b) } else { None }).filter(|&b| b != 0).collect())
    }
}

fn asked(desk: &Desk) -> Vec<Asked> {
    let one = |call: &sillar_sys::fake_portal::Message| {
        let args = call.args().unwrap();
        let Some(Value::Array(_, entries)) = args.get(2) else { panic!("sin opciones") };
        let option = |e: &Value| {
            let Value::Entry(key, value) = e else { panic!("opcion rara") };
            (key.as_str().unwrap_or_default().to_string(), value.unwrapped().clone())
        };
        let text = |i: usize| args.get(i).and_then(Value::as_str).unwrap_or_default().to_string();
        Asked(call.member.clone().unwrap_or_default(), text(1), entries.iter().map(option).collect())
    };
    desk.asked.iter().map(one).collect()
}

fn uri(path: &Path) -> String {
    format!("file://{}", path.display().to_string().replace(' ', "%20"))
}

#[test]
fn files_are_chosen_and_saved_through_the_desktop_portal() {
    let sandbox = desktop::Sandbox::new("archivos");
    let home = sandbox.0.join("casa/ficheros");
    std::fs::create_dir_all(home.join("arbol/sub")).unwrap();
    for (name, bytes) in
        [("a.txt", "hola\n"), ("b.png", "png"), ("con espacio.txt", "e"), ("secreto.txt", "no"), ("arbol/x.txt", "equis"), ("arbol/sub/y.txt", "y")]
    {
        std::fs::write(home.join(name), bytes).unwrap();
    }
    // Donde empieza «Guardar como»: la carpeta de descargas, que la elige el navegador.
    let downloads = sandbox.0.join("perfil/Descargas");
    std::fs::create_dir_all(&downloads).unwrap();
    let (a, b) = (uri(&home.join("a.txt")), uri(&home.join("b.png")));
    let tree = uri(&home.join("arbol"));
    let out = |name: &str| uri(&sandbox.out(name));
    let answers = [
        vec![a.clone(), b.clone()],
        vec![a.clone(), uri(&home.join("con espacio.txt"))],
        vec![tree.clone()],
        vec![],
        vec![a.clone(), "https://example.org/x".into()],
        vec![a.clone(), b.clone()],
        vec![out("nuevo.txt")],
        vec![],
        vec![tree],
        vec![],
        vec![out("doc.pdf")],
        vec![out("menu.pdf")],
        vec![out("bajado.bin")],
        vec![],
        vec![out("copia.pdf")],
    ];
    let total = answers.len();
    let desk = Arc::new(Mutex::new(Desk { answers: answers.into_iter().collect(), asked: Vec::new() }));
    portal(&sandbox, Arc::clone(&desk));
    let printed = sandbox.out("doc.pdf");
    let port = desktop::serve(Arc::new(move |target: &str, _: &str| match target {
        "/" => desktop::page(PAGE),
        "/bajar" => (
            "200 OK",
            "Content-Type: application/octet-stream\r\nContent-Disposition: attachment; filename=\"../informe final.bin\"\r\n".into(),
            b"bajado".to_vec(),
        ),
        "/doc.pdf" => ("200 OK", "Content-Type: application/pdf\r\n".into(), std::fs::read(&printed).unwrap_or_default()),
        _ => desktop::not_found(),
    }));
    let step = |n: u32| format!("esperar_titulo p{n}- 300\nclic 450 400\n");
    let confirm = "esperar_dialogo 120\nreloj 500\nclic_pregunta permitir\n";
    let print = "esperar_dialogo 120\nreloj 500\ntecla enter\n";
    let guion = [
        "escritorio\n".to_string(),
        step(1),
        step(2),
        step(3) + confirm,
        step(4),
        step(5),
        step(6),
        step(7),
        step(8),
        step(9) + confirm,
        step(10),
        step(11) + print,
        "esperar_titulo p12- 300\nesperar_archivo doc.pdf 120\n".to_string(),
        format!("tecla ctrl+p\n{print}esperar_archivo menu.pdf 120\n"),
        "orden preguntar_descargas\n".to_string() + &step(12),
        "esperar_descargas 1 120\nconsola consola.txt\n".to_string(),
        format!("navegar http://127.0.0.1:{port}/doc.pdf\nesperar_carga\nreloj 500\ncapturar visor.png\n"),
        "tecla escape\nreloj 500\nclic 940 110\nclic 940 110\nesperar_descargas 2 120\ncerrar_ventana\n".to_string(),
    ]
    .concat();
    sandbox.browse(&format!("http://127.0.0.1:{port}/"), &guion, &[], Box::new(|_| {}), &[]);

    let console = sandbox.text("consola.txt");
    assert!(!console.contains("FALLO"), "{console}");
    assert_eq!(console.matches("bien ").count(), 10, "{console}");
    let read = |name: &str| std::fs::read(sandbox.out(name)).unwrap_or_default();
    assert_eq!((read("nuevo.txt"), read("bajado.bin")), (b"guardado".to_vec(), b"bajado".to_vec()));
    for pdf in ["doc.pdf", "menu.pdf"] {
        assert!(read(pdf).starts_with(b"%PDF-1."), "{pdf}");
    }
    assert_eq!(read("copia.pdf"), read("doc.pdf"));
    // Con «preguntar donde guardar» no se deja nada en la carpeta de descargas por su cuenta.
    assert_eq!(std::fs::read_dir(&downloads).unwrap().count(), 0);

    let desk = desk.lock().unwrap();
    let asked = asked(&desk);
    assert_eq!((asked.len(), desk.answers.len()), (total, 0));
    let members: Vec<&str> = asked.iter().map(|a| a.0.as_str()).collect();
    let (open, save) = ("OpenFile", "SaveFile");
    assert_eq!(members, [open, open, open, open, open, open, save, save, open, open, save, save, save, save, save]);
    // Una pagina no propone carpeta; en «Guardar como» la propone el navegador: la de descargas.
    let folders: Vec<_> = asked.iter().map(Asked::folder).collect();
    let ours = Some(downloads.as_os_str().as_encoded_bytes().to_vec());
    assert!(folders[..12].iter().all(Option::is_none), "{folders:?}");
    assert_eq!(folders[12..], [ours.clone(), ours.clone(), ours]);
    assert!(asked[0].1.contains("127.0.0.1"), "{}", asked[0].1);
    assert_eq!(asked[0].filters(), ["*.[pP][nN][gG];*.[tT][xX][tT]", "*"]);
    let kinds: Vec<(bool, bool)> = asked[..5].iter().map(|a| (a.is("multiple"), a.is("directory"))).collect();
    assert_eq!(kinds, [(false, false), (true, false), (false, true), (false, false), (true, false)]);
    let name = |i: usize| asked[i].text("current_name").unwrap_or_default();
    assert_eq!((name(6), name(10), name(11), name(14)), ("nota.txt", "p11-.pdf", "p12-.pdf", "doc.pdf"));
    for i in [7, 12] {
        assert!(!name(i).contains(['/', '\\']) && name(i).contains(if i == 7 { "x.txt" } else { "informe final.bin" }), "{}", name(i));
    }
    assert_eq!(asked[10].filters(), ["*.[pP][dD][fF]"]);
    assert_eq!((asked[12].1.as_str(), asked[14].1.as_str()), ("Guardar como", "Guardar como"));
    let _ = std::fs::remove_dir_all(&sandbox.0);
}
