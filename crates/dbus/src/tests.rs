use crate::fake::Bus;
use crate::wire::{Reader, Writer};
use crate::*;
use std::io;

fn text(s: &str) -> Value {
    Value::Str(s.into())
}

fn variant(v: Value) -> Value {
    Value::Variant(Box::new(v))
}

fn entry(k: &str, v: Value) -> Value {
    Value::Entry(Box::new(text(k)), Box::new(v))
}

/// Un valor de cada clase.
fn every() -> Vec<Value> {
    vec![
        Value::Byte(7),
        Value::Bool(true),
        Value::Int16(-2),
        Value::Uint16(3),
        Value::Int32(-4),
        Value::Uint32(5),
        Value::Int64(-6),
        Value::Uint64(7),
        Value::Double(1.5),
        text("ñandu"),
        Value::Path("/a/b_1".into()),
        Value::Signature("a{sv}".into()),
        Value::Array("t".into(), Vec::new()),
        Value::Array("{sv}".into(), vec![entry("k", variant(Value::Struct(vec![Value::Byte(1), Value::Array("ay".into(), Vec::new())])))]),
        variant(variant(Value::Fd(0))),
    ]
}

fn message() -> Message {
    Message::call("a.b", "/a", "a.b", "C", &every()).unwrap()
}

#[test]
fn values_and_headers_survive_a_round_trip() {
    let bytes = message().encode(9).unwrap();
    let back = Message::decode(&bytes).unwrap();
    assert_eq!((back.kind, back.serial, back.destination.as_deref(), back.member.as_deref()), (Kind::Call, 9, Some("a.b"), Some("C")));
    assert_eq!(back.args().unwrap(), every());
    assert_eq!(message().args().unwrap(), every());
}

#[test]
fn big_endian_messages_are_read() {
    // Una senal `/ i.f M` con el argumento `u` 0x01020304.
    let mut bytes = vec![b'B', 4, 0, 1, 0, 0, 0, 4, 0, 0, 0, 5, 0, 0, 0, 55];
    bytes.extend([1, 1, b'o', 0, 0, 0, 0, 1, b'/', 0, 0, 0, 0, 0, 0, 0]);
    bytes.extend([2, 1, b's', 0, 0, 0, 0, 3, b'i', b'.', b'f', 0, 0, 0, 0, 0]);
    bytes.extend([3, 1, b's', 0, 0, 0, 0, 1, b'M', 0, 0, 0, 0, 0, 0, 0]);
    bytes.extend([8, 1, b'g', 0, 1, b'u', 0, 0]);
    bytes[15] = 55;
    bytes.extend([1, 2, 3, 4]);
    let m = Message::decode(&bytes).unwrap();
    assert_eq!((m.kind, m.serial, m.interface.as_deref()), (Kind::Signal, 5, Some("i.f")));
    assert_eq!(m.args().unwrap(), [Value::Uint32(0x0102_0304)]);
}

fn parse(signature: &str, bytes: &[u8]) -> Result<Vec<Value>, Malformed> {
    Reader::new(bytes, false).values(signature)
}

#[test]
fn what_the_specification_does_not_allow_is_an_error() {
    for bad in ["", "(", "()", "a", "{sv}", "a{vs}", "a{s}", "a{sss}", "z", "r"] {
        assert!(bad.is_empty() || parse(bad, &[0; 64]).is_err(), "{bad}");
    }
    // Demasiados niveles, en la firma y en variantes anidados.
    assert!(parse(&("a".repeat(40) + "u"), &[0; 64]).is_err());
    let mut nested: Vec<u8> = [1, b'v', 0].repeat(40);
    nested.extend([1, b'y', 0, 9]);
    assert_eq!(parse("v", &nested), Err(Malformed("demasiados valores o niveles")));
    for (signature, bytes) in [
        ("s", &[4, 0, 0, 0, b'a', 0][..]),
        ("s", &[1, 0, 0, 0, b'a', b'b']),
        ("s", &[1, 0, 0, 0, 0xFF, 0]),
        ("s", &[2, 0, 0, 0, b'a', 0, 0]),
        ("s", &[0xFF, 0xFF, 0xFF, 0xFF]),
        ("o", &[1, 0, 0, 0, b'a', 0]),
        ("o", &[2, 0, 0, 0, b'/', b'/', 0]),
        ("b", &[2, 0, 0, 0]),
        ("au", &[3, 0, 0, 0, 1, 0, 0, 0]),
        ("au", &[0xF0, 0xFF, 0xFF, 0xFF]),
        ("v", &[2, b'y', b'y', 0, 1, 2]),
        ("v", &[0, 0]),
        ("yu", &[1, 9, 0, 0, 1, 0, 0, 0]),
    ] {
        assert!(parse(signature, bytes).is_err(), "{signature} {bytes:?}");
    }
    // Muchos valores pequenos: tope aunque el mensaje quepa.
    let mut many = (MAX_VALUES as u32).to_le_bytes().to_vec();
    many.resize(4 + MAX_VALUES, 0);
    assert!(parse("ay", &many).is_err());
    let mut writer = Writer::default();
    assert!(writer.value(&text("a\0b")).is_err());
}

#[test]
fn the_size_of_a_message_is_checked_before_reading_it() {
    let good = message().encode(1).unwrap();
    for at in [4, 12] {
        let mut huge = good.clone();
        huge[at..at + 4].copy_from_slice(&u32::MAX.to_le_bytes());
        assert!(Message::decode(&huge).is_err());
    }
    for len in 0..good.len() {
        assert!(Message::decode(&good[..len]).is_err(), "{len}");
    }
    let change = |at: usize, value: u8| {
        let mut bytes = good.clone();
        bytes[at] = value;
        Message::decode(&bytes).map(|m| m.kind)
    };
    assert!(change(0, b'x').is_err() && change(1, 0).is_err() && change(3, 2).is_err());
    assert_eq!(change(1, 9), Ok(Kind::Other));
    // Sin ruta no es una llamada; el numero cero no vale.
    let mut pathless = message();
    pathless.path = None;
    assert!(Message::decode(&pathless.encode(1).unwrap()).is_err());
    assert!(Message::decode(&message().encode(0).unwrap()).is_err());
}

/// xorshift64*.
struct Random(u64);

impl Random {
    fn below(&mut self, n: usize) -> usize {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        (self.0.wrapping_mul(0x2545_F491_4F6C_DD1D) >> 33) as usize % n
    }
}

#[test]
fn mutated_and_random_messages_never_panic() {
    let good = message().encode(1).unwrap();
    let mut random = Random(0x5EED_0006);
    let mut read = 0;
    for round in 0..40_000 {
        let mut bytes = good.clone();
        for _ in 0..=random.below(4) {
            let at = random.below(bytes.len());
            bytes[at] = if random.below(2) == 0 { random.below(256) as u8 } else { bytes[at].wrapping_add(1) };
        }
        if round % 4 == 0 {
            // El cuerpo y la firma a la vez con otra longitud.
            bytes.truncate(FIXED_LEN + random.below(bytes.len() - FIXED_LEN));
        }
        if let Ok(m) = Message::decode(&bytes) {
            read += usize::from(m.args().is_ok());
        }
    }
    assert!(read > 100, "{read}");
    let alphabet = b"ybnqiuxtdsoghva(){}";
    for _ in 0..40_000 {
        let signature: String = (0..random.below(12)).map(|_| char::from(alphabet[random.below(alphabet.len())])).collect();
        let bytes: Vec<u8> = (0..random.below(64)).map(|_| if random.below(3) == 0 { random.below(256) as u8 } else { random.below(3) as u8 }).collect();
        let _ = parse(&signature, &bytes);
    }
}

const FIXED_LEN: usize = 16;

fn bus_with(settings: &[(&str, &str, Value)]) -> Bus {
    Bus { settings: settings.iter().map(|(n, k, v)| (n.to_string(), k.to_string(), v.clone())).collect(), ..Bus::default() }
}

const APPEARANCE: &str = "org.freedesktop.appearance";
const GNOME: &str = "org.gnome.desktop.interface";

fn open(bus: Bus) -> Settings<Bus> {
    Settings::open(bus, 1000).unwrap()
}

#[test]
fn the_settings_are_read_and_followed() {
    let settings = [(APPEARANCE, "color-scheme", Value::Uint32(1)), (GNOME, "enable-animations", Value::Bool(false))];
    let mut s = open(bus_with(&settings));
    assert_eq!(s.appearance(), Appearance { dark: true, reduced_motion: true });
    let bus = s.conn_mut().stream_mut();
    assert_eq!(bus.members(), ["Hello", "AddMatch", "AddMatch", "StartServiceByName", "GetNameOwner", "ReadAll"]);
    bus.change(APPEARANCE, "color-scheme", Value::Uint32(2), ":1.7");
    assert_eq!(s.changed().unwrap(), Appearance { dark: false, reduced_motion: true });
    // `reduced-motion`, si lo hay, manda sobre las animaciones.
    let bus = s.conn_mut().stream_mut();
    bus.change(APPEARANCE, "reduced-motion", Value::Uint32(0), ":1.7");
    assert_eq!(s.changed().unwrap(), Appearance { dark: false, reduced_motion: false });
}

#[test]
fn only_the_owner_of_the_portal_is_believed() {
    let mut s = open(bus_with(&[]));
    assert_eq!(s.appearance(), Appearance::default());
    let bus = s.conn_mut().stream_mut();
    bus.change(APPEARANCE, "color-scheme", Value::Uint32(1), ":1.666");
    // Un `NameOwnerChanged` que no es del bus no cambia a quien se cree.
    let args = [text("org.freedesktop.portal.Desktop"), text(":1.7"), text(":1.666")];
    bus.send(Message::signal("/org/freedesktop/DBus", "org.freedesktop.DBus", "NameOwnerChanged", &args).unwrap(), ":1.666");
    bus.change(APPEARANCE, "color-scheme", Value::Uint32(1), ":1.666");
    bus.change(APPEARANCE, "color-scheme", text("1"), ":1.7");
    // Sin nada mas que leer, se acaba: nada ha cambiado.
    assert_eq!(s.changed().err().map(|e| e.kind()), Some(io::ErrorKind::UnexpectedEof));
    assert_eq!(s.appearance(), Appearance::default());
}

#[test]
fn a_new_owner_is_asked_again() {
    let mut s = open(Bus { owner: String::new(), ..bus_with(&[(APPEARANCE, "color-scheme", Value::Uint32(1))]) });
    assert!(!s.appearance().dark);
    s.conn_mut().stream_mut().owner_changed(":1.9");
    assert!(s.changed().unwrap().dark);
}

#[test]
fn a_bus_that_does_not_admit_us_or_talks_nonsense_is_an_error() {
    let kind = |bus: Bus| Settings::open(bus, 0).err().map(|e| e.kind());
    assert_eq!(kind(Bus { auth: "REJECTED EXTERNAL", ..Bus::default() }), Some(io::ErrorKind::PermissionDenied));
    let endless: &'static str = Box::leak("x".repeat(600).into_boxed_str());
    assert_eq!(kind(Bus { auth: endless, ..Bus::default() }), Some(io::ErrorKind::InvalidData));
    // Tras la autorizacion, basura en vez de la respuesta a `Hello`.
    let mut bus = Bus::default();
    bus.raw(b"OK x\r\nbasura basura basura\r\n");
    assert_eq!(kind(bus), Some(io::ErrorKind::InvalidData));
}

#[test]
fn an_inhibition_waits_for_the_answer_of_the_portal() {
    let inhibitor = Inhibitor::new(Bus::default(), 1000, INHIBIT_IDLE | INHIBIT_SUSPEND, "motivo\0con nul").unwrap();
    drop(inhibitor);
    let denied = Inhibitor::new(Bus { response: Some(1), ..Bus::default() }, 1000, INHIBIT_IDLE, "").err();
    assert_eq!(denied.map(|e| e.kind()), Some(io::ErrorKind::PermissionDenied));
    let silent = Inhibitor::new(Bus { response: None, ..Bus::default() }, 1000, INHIBIT_IDLE, "").err();
    assert_eq!(silent.map(|e| e.kind()), Some(io::ErrorKind::UnexpectedEof));
    let none = Inhibitor::new(Bus { owner: String::new(), ..Bus::default() }, 1000, INHIBIT_IDLE, "").err();
    assert_eq!(none.map(|e| e.kind()), Some(io::ErrorKind::Unsupported));
    // Un escritorio cuyo portal no inhibe.
    let without = Inhibitor::new(Bus { missing: &["Inhibit"], ..Bus::default() }, 1000, INHIBIT_IDLE, "").err();
    assert_eq!(without.map(|e| e.kind()), Some(io::ErrorKind::Unsupported));
}

#[test]
fn the_call_to_inhibit_says_what_and_why() {
    let mut bus = Bus::default();
    let long = "ñ".repeat(200);
    let inhibitor = Inhibitor::new(&mut bus, 1000, INHIBIT_IDLE, &long).unwrap();
    drop(inhibitor);
    let call = bus.calls.iter().find(|c| c.member.as_deref() == Some("Inhibit")).unwrap();
    let args = call.args().unwrap();
    assert_eq!(args[..2], [text(""), Value::Uint32(8)]);
    let reason = "ñ".repeat(128);
    assert_eq!(args[2], Value::Array("{sv}".into(), vec![entry("handle_token", variant(text("sillar"))), entry("reason", variant(text(&reason)))]));
}

#[test]
fn the_session_bus_is_where_the_environment_says() {
    let of = |variable: Option<&str>| session_addresses(variable.map(str::as_bytes), Some(b"/run/u"));
    let path = |p: &str| Address::Path(p.into());
    assert_eq!(of(None), [path("/run/u/bus")]);
    assert_eq!(of(Some("")), [path("/run/u/bus")]);
    assert_eq!(of(Some("unix:path=/a%20b,guid=1")), [path("/a b")]);
    assert_eq!(of(Some("unix:path=/%41%7e")), [path("/A~")]);
    assert_eq!(of(Some("tcp:host=x,port=1;unix:abstract=/tmp/c;unix:path=/d")), [Address::Abstract(b"/tmp/c".to_vec()), path("/d")]);
    for useless in ["tcp:host=x", "unix:path=relativa", "unix:path=/a%2", "unix:path=/a%zz", "unix:tmpdir=/tmp", "unix:", "autolaunch:"] {
        assert_eq!(of(Some(useless)), [], "{useless}");
    }
    assert_eq!(session_addresses(None, None), []);
    assert_eq!(session_addresses(None, Some(b"rel")), []);
}

/// `levels` diccionarios, uno dentro de un variante del otro.
fn dictionaries(levels: usize) -> Value {
    (0..levels).fold(Value::Byte(1), |inner, _| Value::Array("{sv}".into(), vec![entry("k", variant(inner))]))
}

#[test]
fn the_limits_are_where_they_say() {
    let read = |value: Value| {
        let mut writer = Writer::default();
        writer.value(&value).unwrap();
        parse("a{sv}", &writer.bytes)
    };
    // Cada diccionario son tres niveles: la lista, la pareja y el variante.
    assert!(read(dictionaries(MAX_DEPTH / 3)).is_ok());
    assert!(read(dictionaries(MAX_DEPTH / 3 + 2)).is_err());
    // La lista cuenta como un valor.
    let bytes = |n: usize| [&(n as u32).to_le_bytes()[..], &vec![0; n]].concat();
    assert!(parse("ay", &bytes(MAX_VALUES - 1)).is_ok());
    assert!(parse("ay", &bytes(MAX_VALUES)).is_err());
    // Un mensaje de justo el tope vale; con un byte mas, no.
    let sized = |n: usize| Message::signal("/a", "a.b", "C", &[text(&"x".repeat(n))]).unwrap().encode(1);
    let room = MAX_MESSAGE - sized(0).unwrap().len();
    let full = sized(room).unwrap();
    assert_eq!(full.len(), MAX_MESSAGE);
    assert!(Message::decode(&full).is_ok() && sized(room + 1).is_err());
}

/// Una llamada recibida con el numero `serial`.
fn numbered(serial: u32) -> Message {
    let mut m = message();
    m.serial = serial;
    m
}

#[test]
fn every_kind_needs_its_header_fields() {
    let call = message();
    let decoded = |m: &Message| Message::decode(&m.encode(1).unwrap()).map(drop);
    let error = Message::error(&numbered(3), "a.b").unwrap();
    let signal = Message::signal("/a", "a.b", "C", &[]).unwrap();
    assert!(decoded(&error).is_ok() && decoded(&signal).is_ok());
    let without = |base: &Message, take: fn(&mut Message)| {
        let mut m = base.clone();
        take(&mut m);
        decoded(&m).is_err()
    };
    assert!(without(&call, |m| m.member = None));
    assert!(without(&error, |m| m.reply_serial = None) && without(&error, |m| m.error_name = None));
    assert!(without(&signal, |m| m.path = None) && without(&signal, |m| m.interface = None) && without(&signal, |m| m.member = None));
}

#[test]
fn a_call_takes_only_its_own_answer_and_keeps_a_bounded_rest() {
    let mut conn = Conn::connect(Bus::default(), 0).unwrap();
    let signal = |n: u32| Message::signal("/a", "a.b", "S", &[Value::Uint32(n)]).unwrap();
    let answer = |serial: u32, what: &str| Message::reply(&numbered(serial), &[text(what)]).unwrap();
    // La llamada sera la segunda: antes llegan muchas senales de quien contesta, la respuesta a otra, una
    // respuesta a esta que no es de quien se pregunta y una senal que dice contestarla.
    let bus = conn.stream_mut();
    for n in 0..MAX_PENDING as u32 {
        bus.send(signal(n), ":1.5");
    }
    bus.send(answer(1, "otra"), ":1.5");
    bus.send(answer(2, "impostor"), ":1.66");
    let mut pretend = signal(999);
    pretend.reply_serial = Some(2);
    bus.send(pretend, ":1.5");
    bus.send(answer(2, "buena"), ":1.5");
    let call = Message::call("a.b", "/a", "a.b", "C", &[]).unwrap();
    assert_eq!(conn.call(&call, ":1.5").unwrap().first_str().as_deref(), Some("buena"));
    // Se conservan las ultimas: de lo mas viejo, tres han dejado su sitio.
    let kept: Vec<Message> = std::iter::from_fn(|| conn.receive().ok()).collect();
    // Detras, lo que el bus de mentira contesta a una llamada que no conoce.
    assert_eq!((kept.len(), kept[MAX_PENDING].kind), (MAX_PENDING + 1, Kind::Error));
    assert_eq!(kept[0].args().unwrap(), [Value::Uint32(3)]);
}

#[test]
fn only_the_response_of_the_request_counts() {
    let path = "/org/freedesktop/portal/desktop/request/1_42/sillar";
    let response = |path: &str, interface: &str, member: &str| {
        Message::signal(path, interface, member, &[Value::Uint32(0), Value::Array("{sv}".into(), Vec::new())]).unwrap()
    };
    let request = "org.freedesktop.portal.Request";
    let mut not_a_signal = response(path, request, "Response");
    not_a_signal.kind = Kind::Call;
    // Todos dicen que si; el de verdad, que no.
    let decoys = vec![
        (response(path, request, "Response"), ":1.66"),
        (response("/org/freedesktop/portal/desktop/request/1_42/otra", request, "Response"), ":1.7"),
        (response(path, "org.freedesktop.portal.Session", "Response"), ":1.7"),
        (response(path, request, "Closed"), ":1.7"),
        (not_a_signal, ":1.7"),
    ];
    let mut bus = Bus { response: Some(1), decoys, ..Bus::default() };
    let denied = Inhibitor::new(&mut bus, 1000, INHIBIT_IDLE, "").err();
    assert_eq!(denied.map(|e| e.kind()), Some(io::ErrorKind::PermissionDenied));
    // La ruta es la que se esperaba: no hace falta apuntarse dos veces.
    assert_eq!(bus.members().iter().filter(|&&m| m == "AddMatch").count(), 1);
}

fn asked(kind: FileKind) -> FileRequest<'static> {
    FileRequest { kind, parent: "wayland:abc", title: "Abrir\0ya", filters: &[], name: "", folder: None }
}

fn chooser_bus(chosen: &[&str]) -> Bus {
    Bus { chosen: chosen.iter().map(|&c| c.to_string()).collect(), ..Bus::default() }
}

fn chosen(bus: Bus, kind: FileKind) -> Result<Vec<String>, io::ErrorKind> {
    FileChooser::ask(bus, 0, &asked(kind)).and_then(FileChooser::wait).map_err(|e| e.kind())
}

#[test]
fn the_file_chooser_says_what_it_wants() {
    let filters = [("Texto".to_string(), vec!["*.txt".to_string(), "*.md".to_string()]), ("Todo".to_string(), vec!["*".to_string()])];
    let ask = FileRequest { filters: &filters, name: "a.txt", folder: Some(b"/tmp/\xff"), ..asked(FileKind::Save) };
    let mut bus = chooser_bus(&["file:///x"]);
    FileChooser::ask(&mut bus, 0, &ask).unwrap().wait().unwrap();
    let call = bus.calls.iter().find(|c| c.member.as_deref() == Some("SaveFile")).unwrap();
    let args = call.args().unwrap();
    assert_eq!(args[..2], [text("wayland:abc"), text("Abrir ya")]);
    let pattern = |p: &str| Value::Struct(vec![Value::Uint32(0), text(p)]);
    let named = |n: &str, p: Vec<Value>| Value::Struct(vec![text(n), Value::Array("(us)".into(), p)]);
    let first = named("Texto", vec![pattern("*.txt"), pattern("*.md")]);
    let folder = Value::Array("y".into(), b"/tmp/\xff\0".iter().map(|&b| Value::Byte(b)).collect());
    let expected = vec![
        entry("handle_token", variant(text("sillar"))),
        entry("modal", variant(Value::Bool(true))),
        entry("filters", variant(Value::Array("(sa(us))".into(), vec![first.clone(), named("Todo", vec![pattern("*")])]))),
        entry("current_filter", variant(first)),
        entry("current_name", variant(text("a.txt"))),
        entry("current_folder", variant(folder)),
    ];
    assert_eq!(args[2], Value::Array("{sv}".into(), expected));

    for (kind, keys) in [
        (FileKind::Open { multiple: false }, vec!["handle_token", "modal"]),
        (FileKind::Open { multiple: true }, vec!["handle_token", "modal", "multiple"]),
        (FileKind::Folder, vec!["handle_token", "modal", "directory"]),
    ] {
        let mut bus = chooser_bus(&["file:///x"]);
        let folder = Some(&b"/a\0b"[..]);
        FileChooser::ask(&mut bus, 0, &FileRequest { folder, ..asked(kind) }).unwrap();
        let args = bus.calls.iter().find(|c| c.member.as_deref() == Some("OpenFile")).unwrap().args().unwrap();
        let Value::Array(_, entries) = &args[2] else { panic!("sin opciones") };
        let got: Vec<&str> = entries.iter().filter_map(|e| if let Value::Entry(k, _) = e { k.as_str() } else { None }).collect();
        assert_eq!(got, keys, "{kind:?}");
    }
}

#[test]
fn the_chosen_addresses_arrive_and_cancelling_gives_none() {
    let two = ["file:///a", "file:///b"];
    assert_eq!(chosen(chooser_bus(&two), FileKind::Open { multiple: true }), Ok(two.map(String::from).to_vec()));
    assert_eq!(chosen(chooser_bus(&two), FileKind::Open { multiple: false }), Ok(vec!["file:///a".into()]));
    assert_eq!(chosen(chooser_bus(&two), FileKind::Save), Ok(vec!["file:///a".into()]));
    for code in [1, 2] {
        assert_eq!(chosen(Bus { response: Some(code), ..chooser_bus(&two) }, FileKind::Save), Ok(Vec::new()));
    }
    assert_eq!(chosen(Bus { response: Some(3), ..chooser_bus(&two) }, FileKind::Save), Err(io::ErrorKind::InvalidData));
    assert_eq!(chosen(chooser_bus(&[]), FileKind::Save), Err(io::ErrorKind::InvalidData));
    let many = vec!["file:///a".to_string(); MAX_CHOSEN + 1];
    let multiple = FileKind::Open { multiple: true };
    assert_eq!(chosen(Bus { chosen: many[1..].to_vec(), ..Bus::default() }, multiple).map(|c| c.len()), Ok(MAX_CHOSEN));
    assert_eq!(chosen(Bus { chosen: many, ..Bus::default() }, multiple), Err(io::ErrorKind::InvalidData));
}

#[test]
fn without_a_file_chooser_it_says_so() {
    let unsupported = |bus: Bus, kind| assert_eq!(chosen(bus, kind), Err(io::ErrorKind::Unsupported));
    unsupported(Bus { owner: String::new(), ..chooser_bus(&["file:///a"]) }, FileKind::Save);
    unsupported(Bus { chooser: 0, ..chooser_bus(&["file:///a"]) }, FileKind::Save);
    unsupported(Bus { chooser: 2, ..chooser_bus(&["file:///a"]) }, FileKind::Folder);
    unsupported(Bus { missing: &["SaveFile"], ..chooser_bus(&["file:///a"]) }, FileKind::Save);
    assert!(chosen(Bus { chooser: 2, ..chooser_bus(&["file:///a"]) }, FileKind::Save).is_ok());
    assert!(chosen(Bus { chooser: 3, ..chooser_bus(&["file:///a"]) }, FileKind::Folder).is_ok());
}

#[test]
fn an_answer_that_never_comes_or_a_portal_that_leaves_is_an_error() {
    let silent = Bus { response: None, ..chooser_bus(&["file:///a"]) };
    assert_eq!(chosen(silent, FileKind::Save), Err(io::ErrorKind::UnexpectedEof));
    let left = |who: &'static str, old: &str| {
        let args = [text("org.freedesktop.portal.Desktop"), text(old), text("")];
        let signal = Message::signal("/org/freedesktop/DBus", "org.freedesktop.DBus", "NameOwnerChanged", &args).unwrap();
        chosen(Bus { response: None, decoys: vec![(signal, who)], ..chooser_bus(&["file:///a"]) }, FileKind::Save)
    };
    assert_eq!(left("org.freedesktop.DBus", ":1.7"), Err(io::ErrorKind::BrokenPipe));
    // Ni otro que no sea el bus, ni el cambio de otro nombre.
    assert_eq!(left(":1.66", ":1.7"), Err(io::ErrorKind::UnexpectedEof));
    assert_eq!(left("org.freedesktop.DBus", ":1.8"), Err(io::ErrorKind::UnexpectedEof));
}

#[test]
fn a_mutated_answer_of_the_file_chooser_never_panics() {
    // La respuesta buena, estropeada.
    let results = Value::Array("{sv}".into(), vec![entry("uris", variant(Value::Array("s".into(), vec![text("file:///a")])))]);
    let path = "/org/freedesktop/portal/desktop/request/1_42/sillar";
    let response = Message::signal(path, "org.freedesktop.portal.Request", "Response", &[Value::Uint32(0), results]).unwrap();
    // Con el remitente que se cree.
    let mut sent = Bus::default();
    sent.send(response, ":1.7");
    let good: Vec<u8> = {
        let mut out = Vec::new();
        io::Read::read_to_end(&mut sent, &mut out).unwrap();
        out
    };
    let mut random = Random(0x9E37_79B9_7F4A_7C15);
    let (mut fine, mut wrong) = (0, 0);
    for _ in 0..3000 {
        let mut bytes = good.clone();
        for _ in 0..1 + random.below(3) {
            let at = random.below(bytes.len());
            match random.below(3) {
                0 => bytes[at] ^= 1 << random.below(8),
                1 => bytes[at] = [0, 1, 4, 0x7F, 0xFF][random.below(5)],
                _ => bytes.truncate(at.max(1)),
            }
        }
        let asked = asked(FileKind::Open { multiple: true });
        let mut spoiled = Spoiled { bus: Bus { response: None, ..chooser_bus(&[]) }, bytes: Some(bytes) };
        match FileChooser::ask(&mut spoiled, 0, &asked).and_then(FileChooser::wait) {
            Ok(chosen) => {
                assert!(chosen.len() <= MAX_CHOSEN);
                fine += 1;
            }
            Err(_) => wrong += 1,
        }
    }
    assert!(fine > 50 && wrong > 1000, "buenas {fine}, malas {wrong}");
}

/// Un bus que, tras aceptar la peticion, manda los bytes que se le den.
struct Spoiled {
    bus: Bus,
    bytes: Option<Vec<u8>>,
}

impl io::Read for Spoiled {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let n = self.bus.read(buf)?;
        if n == 0
            && self.bus.members().contains(&"OpenFile")
            && let Some(bytes) = self.bytes.take()
        {
            self.bus.raw(&bytes);
            return self.bus.read(buf);
        }
        Ok(n)
    }
}

impl io::Write for Spoiled {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.bus.write(bytes)
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

#[test]
fn reaching_the_portal_asks_only_the_bus() {
    let reach = |bus: &mut Bus| Inhibitor::reach(bus, 0).map(drop).map_err(|e| e.kind());
    let mut bus = Bus::default();
    assert_eq!(reach(&mut bus), Ok(()));
    assert_eq!(bus.members(), ["Hello", "GetNameOwner"]);
    let mut bus = Bus { owner: String::new(), activatable: true, ..Bus::default() };
    assert_eq!(reach(&mut bus), Ok(()));
    assert_eq!(bus.members(), ["Hello", "GetNameOwner", "ListActivatableNames"]);
    assert_eq!(reach(&mut Bus { owner: String::new(), ..Bus::default() }), Err(io::ErrorKind::Unsupported));
}
