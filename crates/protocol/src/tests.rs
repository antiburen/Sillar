use super::*;
use crate::capture::{CaptureEvent, CaptureOp, DeviceKind, MediaDevice};
use crate::credentials::{
    Assertion, Attachment, Attestation, Conveyance, CreateRequest, CredentialsError, CredentialsEvent, CredentialsOp, Descriptor, GetRequest, Requirement,
};
use crate::devices::{DeviceEvent, DeviceOp, Fix, LocationError};

fn history_view() -> HistoryView {
    let item = HistoryItem { key: "k".into(), id: "i".into(), url: "https://a.example/".into(), same_document: true, state: Bytes(vec![1]) };
    HistoryView {
        entries: vec![item.clone()],
        current: 0,
        position: 1,
        length: 2,
        history_state: Bytes(vec![2]),
        from: Some(item),
        kind: 3,
        scroll: Some((0.0, 240.0)),
        form: FormState { url: "https://a.example/".into(), controls: vec![control()] },
    }
}

fn control() -> SavedControl {
    SavedControl { form: "No owner".into(), name: "q".into(), kind: "text".into(), nth: 1, values: vec!["hola".into()], card_code: true }
}

fn mods() -> Modifiers {
    Modifiers { shift: true, ctrl: false, alt: true, meta: false }
}

fn head() -> ResponseHead {
    ResponseHead {
        url: "https://example.org/a".into(),
        status: 200,
        status_text: "OK".into(),
        content_type: "text/html; charset=utf-8".into(),
        headers: vec![("content-type".into(), "text/html".into())],
        kind: ResponseKind::Basic,
        redirected: false,
    }
}

fn timing() -> ResourceTiming {
    ResourceTiming {
        marks: vec![0, 0, 1, 2, 3, 4, 5, 0, 6, 0, 7],
        next_hop_protocol: "h2".into(),
        from_cache: false,
        timing_allow_passed: true,
        ..Default::default()
    }
}

/// Los tiempos de Resource Timing se validan: once marcas, acotadas, en orden, y todo a 0 si son
/// opacos (el navegador ya decidio que lo son).
#[test]
fn a_password_field_is_only_told_of_an_editable_one() {
    let caret = Rect::new(1, 2, 1, 16);
    let told = |editable, password, around| ToBrowser::TextInputState { page: 1, editable, password, purpose: 0, caret, around };
    let state = |editable, password| told(editable, password, None);
    for (editable, password) in [(false, false), (true, false), (true, true)] {
        assert!(state(editable, password).validate().is_ok());
    }
    assert!(state(false, true).validate().is_err());
    // El proposito: uno de los `content_purpose` que hay.
    let purpose = |purpose| ToBrowser::TextInputState { page: 1, editable: true, password: false, purpose, caret, around: None };
    assert!(purpose(limits::MAX_INPUT_PURPOSE).validate().is_ok());
    assert!(purpose(limits::MAX_INPUT_PURPOSE + 1).validate().is_err());
    // El texto de alrededor: solo de un campo que no es contrasena, acotado y con los extremos de la
    // seleccion entre caracteres.
    let around = |text: &str, cursor, anchor| Some(SurroundingText { text: text.into(), cursor, anchor });
    let long = "a".repeat(limits::MAX_SURROUNDING);
    assert!(told(true, false, around("a\u{f1}o", 3, 0)).validate().is_ok());
    assert!(told(true, false, around(&long, 0, 4000)).validate().is_ok());
    for (editable, password, around) in [
        (true, true, around("clave", 5, 5)),
        (false, false, around("x", 0, 0)),
        (true, false, around(&format!("{long}a"), 0, 0)),
        (true, false, around("a\u{f1}o", 2, 0)),
        (true, false, around("a\u{f1}o", 0, 2)),
        (true, false, around("ab", 3, 0)),
    ] {
        assert!(told(editable, password, around).validate().is_err());
    }
    for (before, after, ok) in [(4000, 4000, true), (4001, 0, false), (0, u32::MAX, false)] {
        let event = InputEvent::ImeDelete { before, after };
        assert_eq!(ToRenderer::Input { page: 1, doc: 1, event }.validate().is_ok(), ok);
    }
}

#[test]
fn resource_timing_is_validated() {
    let msg = |t: ResourceTiming| ToRenderer::NetResponse { page: 1, request: 4, head: head(), timing: Box::new(t) };
    assert!(msg(timing()).validate().is_ok());
    let opaque = ResourceTiming { marks: vec![0; 11], ..Default::default() };
    assert!(msg(opaque.clone()).validate().is_ok());
    for bad in [
        ResourceTiming { marks: vec![0; 10], ..timing() },
        ResourceTiming { marks: vec![0, 0, 9, 2, 3, 4, 5, 0, 6, 0, 7], ..timing() },
        ResourceTiming { marks: vec![u32::MAX; 11], ..timing() },
        ResourceTiming { timing_allow_passed: false, ..timing() },
        ResourceTiming { next_hop_protocol: "h2".into(), ..opaque.clone() },
        // Ni lo que decian sus cabeceras.
        ResourceTiming { content_type: "text/html".into(), ..opaque.clone() },
        ResourceTiming { content_encoding: "br".into(), ..opaque.clone() },
        ResourceTiming { server_timing: "db".into(), ..opaque.clone() },
        ResourceTiming { content_type: "x".repeat(limits::MAX_BODY_TYPE + 1), ..timing() },
        ResourceTiming { content_encoding: "x".repeat(limits::MAX_BODY_CODING + 1), ..timing() },
        ResourceTiming { server_timing: "x".repeat(limits::MAX_SERVER_TIMING + 1), ..timing() },
        // Opaca no dice si vino de la cache.
        ResourceTiming { from_cache: true, ..opaque },
    ] {
        assert!(msg(bad).validate().is_err());
    }
}

fn create_request() -> CreateRequest {
    CreateRequest {
        rp_id: Some("example.org".into()),
        rp_name: "Sitio".into(),
        user_id: Bytes(vec![1; 16]),
        user_name: "a@example.org".into(),
        user_display_name: "A".into(),
        challenge: Bytes(vec![2; 32]),
        algorithms: vec![-7, -257],
        timeout_ms: Some(60_000),
        attachment: Attachment::Platform,
        resident_key: Requirement::Preferred,
        user_verification: Requirement::Required,
        attestation: Conveyance::Direct,
        exclude: vec![Descriptor { id: Bytes(vec![3; 32]), transports: 0x10 }],
    }
}

fn get_request() -> GetRequest {
    GetRequest { rp_id: None, challenge: Bytes(vec![4; 32]), timeout_ms: None, user_verification: Requirement::Discouraged, allow: vec![] }
}

fn assertion() -> Assertion {
    Assertion {
        client_data_json: Bytes(b"{}".to_vec()),
        credential_id: Bytes(vec![1; 16]),
        authenticator_data: Bytes(vec![2; 37]),
        signature: Bytes(vec![3; 70]),
        user_handle: Some(Bytes(vec![4; 16])),
        attachment: Some(Attachment::CrossPlatform),
    }
}

fn fix() -> Fix {
    Fix {
        latitude: 40.25,
        longitude: -3.5,
        accuracy: 30.0,
        altitude: Some(650.0),
        altitude_accuracy: None,
        heading: Some(90.0),
        speed: None,
        timestamp_ms: 1_700_000_000_000,
    }
}

/// Una posicion con un numero que no es finito no se decodifica.
#[test]
fn a_position_is_made_of_finite_numbers() {
    let message = |fix: Fix| ToRenderer::Device { page: 1, doc: 1, event: DeviceEvent::Position { id: 1, fix } };
    let ok = message(fix());
    assert_eq!(ToRenderer::decode(&ok.encode()).unwrap(), ok);
    for bad in [Fix { latitude: f64::NAN, ..fix() }, Fix { speed: Some(f64::INFINITY), ..fix() }] {
        assert!(ToRenderer::decode(&message(bad).encode()).is_err());
    }
}

/// Claves de acceso: listas, nombres y bytes acotados en los dos sentidos.
#[test]
fn credential_messages_are_bounded() {
    let op = |op: CredentialsOp| ToBrowser::Credentials { page: 1, doc: 1, op };
    let create = |c: CreateRequest| op(CredentialsOp::Create { id: 1, request: Box::new(c) });
    let get = |g: GetRequest| op(CredentialsOp::Get { id: 1, request: g });
    assert!(create(create_request()).validate().is_ok() && get(get_request()).validate().is_ok());
    let descriptor = Descriptor { id: Bytes(vec![0; 8]), transports: 0 };
    let base = create_request();
    for bad in [
        CreateRequest { user_id: Bytes(vec![0; credentials::MAX_USER_ID + 1]), ..base.clone() },
        CreateRequest { challenge: Bytes(vec![0; credentials::MAX_CHALLENGE + 1]), ..base.clone() },
        CreateRequest { algorithms: vec![], ..base.clone() },
        CreateRequest { algorithms: vec![-7; credentials::MAX_ALGORITHMS + 1], ..base.clone() },
        CreateRequest { rp_id: Some("a".repeat(credentials::MAX_RP_ID + 1)), ..base.clone() },
        CreateRequest { rp_id: Some("a\nb".into()), ..base.clone() },
        CreateRequest { rp_name: "n".repeat(credentials::MAX_NAME + 1), ..base.clone() },
        CreateRequest { user_name: "a\0b".into(), ..base.clone() },
        CreateRequest { exclude: vec![descriptor.clone(); credentials::MAX_DESCRIPTORS + 1], ..base.clone() },
        CreateRequest { exclude: vec![Descriptor { transports: 0x8, ..descriptor.clone() }], ..base.clone() },
        CreateRequest { exclude: vec![Descriptor { id: Bytes(vec![0; credentials::MAX_CREDENTIAL_ID + 1]), transports: 0 }], ..base },
    ] {
        assert!(create(bad.clone()).validate().is_err(), "{bad:?}");
    }
    assert!(get(GetRequest { allow: vec![descriptor; credentials::MAX_DESCRIPTORS + 1], ..get_request() }).validate().is_err());
    let back = |event: CredentialsEvent| ToRenderer::Credentials { page: 1, doc: 1, event };
    let ok = back(CredentialsEvent::Asserted { id: 1, response: assertion() });
    assert!(ok.validate().is_ok());
    assert_eq!(ToRenderer::decode(&ok.encode()).unwrap(), ok);
    let big = Assertion { signature: Bytes(vec![0; credentials::MAX_RESPONSE_FIELD + 1]), ..assertion() };
    assert!(back(CredentialsEvent::Asserted { id: 1, response: big }).validate().is_err());
    // Un codigo de error que no existe no se decodifica.
    let mut bytes = back(CredentialsEvent::Failed { id: 1, error: CredentialsError::Unknown }).encode();
    let last = bytes.len() - 1;
    bytes[last] = 200;
    assert!(ToRenderer::decode(&bytes).is_err());
}

fn samples_to_renderer() -> Vec<ToRenderer> {
    vec![
        ToRenderer::Init { version: PROTOCOL_VERSION, font_index: Bytes(vec![1, 2, 3]), font_files: 3, scheme: ColorScheme::Dark, locale: "es".into() },
        ToRenderer::CreatePage { page: 1, width: 800, height: 600, scale: 1.5, zoom: 1.0, visible: true, background: false },
        ToRenderer::ClosePage { page: 1 },
        ToRenderer::FrameRemoved { page: 1 },
        ToRenderer::Abandon { page: 1, after_ms: 5000 },
        ToRenderer::Surface { page: 1, surface: 2, handle: 0x1234, width: 800, height: 600 },
        ToRenderer::SurfaceAck { page: 1, surface: 2, buffer: 1 },
        ToRenderer::FrameTick { page: 1 },
        ToRenderer::LoadDocument { page: 1, doc: 9, response: head(), secure_context: true },
        ToRenderer::DocumentData { page: 1, doc: 9, data: Bytes(b"<p>hola</p>".to_vec()) },
        ToRenderer::DocumentTiming {
            page: 1,
            doc: 9,
            body: BodyTiming { response_end: 12, transfer_size: 400, encoded_body_size: 100, decoded_body_size: 300 },
        },
        ToRenderer::DocumentEnd { page: 1, doc: 9, error: Some(NetErrorCode::Aborted) },
        ToRenderer::NetResponse { page: 1, request: 4, head: head(), timing: Box::new(timing()) },
        ToRenderer::NetData { page: 1, request: 4, data: Bytes(vec![0; 10]) },
        ToRenderer::NetEnd {
            page: 1,
            request: 4,
            error: None,
            body: Some(BodyTiming { response_end: 90, transfer_size: 1300, encoded_body_size: 1000, decoded_body_size: 4000 }),
        },
        ToRenderer::Input { page: 1, doc: 1, event: InputEvent::MouseDown { button: MouseButton::Left, x: 3, y: -4, clicks: 2, mods: mods() } },
        ToRenderer::Input { page: 1, doc: 1, event: InputEvent::Wheel { x: 1, y: 2, dx: 0.0, dy: -1.5, precise: true, mods: mods() } },
        ToRenderer::Input { page: 1, doc: 1, event: InputEvent::ImePreedit { text: "ñá".into(), cursor: Some(2) } },
        ToRenderer::Input { page: 1, doc: 1, event: InputEvent::MouseLeave {} },
        ToRenderer::Input { page: 1, doc: 1, event: InputEvent::MouseMotion { dx: -7, dy: 3, buttons: 1, mods: mods() } },
        ToRenderer::Resize { page: 1, width: 10, height: 20, scale: 2.0 },
        ToRenderer::Visibility { page: 1, visible: false, background: true },
        ToRenderer::Find { page: 1, find_id: 3, text: "hola".into(), forward: true, match_case: false, find_next: true },
        ToRenderer::StopFind { page: 1, action: StopFindAction::Clear },
        ToRenderer::Zoom { page: 1, factor: 1.25 },
        ToRenderer::Stop { page: 1 },
        ToRenderer::TestEval { page: 1, code: "document.title".into() },
        ToRenderer::Edit {
            page: 1,
            command: EditCommand::Paste,
            command_id: 7,
            data: ClipboardData { text: Some("x".into()), html: Some("<b>x</b>".into()), width: 1, height: 2 },
        },
        ToRenderer::ClipboardPixels { page: 1, data: Bytes(vec![1; 8]) },
        ToRenderer::ClipboardReply { page: 1, doc: 9, request: 3, status: ClipboardStatus::NotFocused, data: ClipboardData::default() },
        ToRenderer::FontData { file: 2, shared: Some((0x44, 1234)), frozen: true },
        ToRenderer::WasmMemoryReply { id: 3, granted: true },
        ToRenderer::ZoneRulesReply { request: 7, changes: vec![(-5_364_662_400_000, -884), (0, 3_600)] },
        ToRenderer::DialogReply { page: 1, dialog: 1, accepted: true, text: None },
        ToRenderer::Print { page: 1, doc: 2, backgrounds: true },
        ToRenderer::PermissionReply { page: 1, request: 2, granted: None },
        ToRenderer::CookieReply { page: 1, request: 3, cookies: "a=b".into(), fresh_for: u32::MAX },
        ToRenderer::CookiesChanged {},
        ToRenderer::StorageChanged {
            to: vec![(1, 9)],
            change: Box::new(StorageChange { write: 3, writer: 9, key: Some("k".into()), new: Some("v".into()), event: true, ..StorageChange::default() }),
        },
        ToRenderer::StorageReply { page: 1, request: 3, result: StorageResult::Keys { keys: vec!["k".into()] } },
        ToRenderer::RestoreSameDocument {
            page: 1,
            doc: 9,
            url: "https://example.org/#x".into(),
            index: 2,
            history: Box::new(history_view()),
            user: true,
            cancelable: true,
        },
        ToRenderer::HistoryList { page: 1, doc: 9, history: Box::new(history_view()) },
        ToRenderer::TraversalLeaving { page: 1, doc: 9, key: "k".into() },
        ToRenderer::SetColorScheme { scheme: ColorScheme::Light },
        ToRenderer::Ping { seq: 5 },
        ToRenderer::Shutdown {},
        ToRenderer::Freeze { page: 3 },
        ToRenderer::Swap { page: 3, kind: 3, to: history_view().from.map(Box::new), transition: u64::MAX },
        ToRenderer::Swap { page: 3, kind: 0, to: None, transition: 0 },
        ToRenderer::Reveal { page: 3, entry: Box::new(history_view().entries.remove(0)), from: None, transition: 9 },
        ToRenderer::TransitionInbound { page: 3, transition: 9 },
        ToRenderer::BeforeUnload { page: 3, request: 7 },
        ToRenderer::Thaw { page: 3, session: Some(vec![("k".into(), "v".into())]) },
        ToRenderer::Environment {
            reduced_motion: true,
            time_zone: vec![(-5_364_662_400_000, -884), (1_711_846_800_000, 7_200)],
            zone: "America/Argentina/Buenos_Aires".into(),
            languages: vec!["es-ES".into(), "es".into()],
            pdf_viewer: true,
        },
        ToRenderer::WindowState { page: 1, doc: 2, state: WindowState::Member { window: WindowRef::Popup { key: 3 }, page: 4 } },
        ToRenderer::ScriptContext {
            page: 1,
            doc: 9,
            enabled: true,
            cookies_allowed: true,
            cookies: "a=b; c=d".into(),
            local: vec![("k".into(), "v".into())],
            session: Box::new(SessionStorageView { kept: true, area: 7, partition: "https://a.test".into(), items: vec![("s".into(), "1".into())] }),
            visited: vec!["https://example.org/x".into()],
            referrer: "https://example.org/".into(),
            history_length: 3,
            history: Box::new(history_view()),
            time_origin_ms: 1_700_000_000_000,
            navigation: Box::new(ResourceTiming {
                marks: vec![0, 0, 0, 10, 20, 20, 30, 0, 40, 0, 90],
                next_hop_protocol: "h2".into(),
                from_cache: false,
                timing_allow_passed: true,
                server_timing: "app;dur=1".into(),
                ..Default::default()
            }),
            navigation_kind: 1,
            redirects: 2,
            permissions: decisions::with(decisions::with(0, PermissionKind::Notifications, Some(true)), PermissionKind::ClipboardRead, Some(false)),
            cross_origin_isolated: true,
            data_blocked: true,
            features: frame_features::FULLSCREEN,
            agent: 7,
            sandbox: sandbox::ON | sandbox::SCRIPTS,
            inherited_origin: "https://example.org".into(),
            inherited_base: "https://example.org/a/b".into(),
        },
        ToRenderer::FrameContext {
            page: 4,
            doc: 9,
            tab: 1,
            depth: 1,
            ancestors: vec!["null".into(), "https://a.example".into()],
            origin: "https://b.example".into(),
            base: String::new(),
            name: "mapa".into(),
            parent: 2,
            key: 7,
            frame: 3,
            cookies_blocked: true,
            look: FrameLook { no_scrollbars: true, margin: (Some(0), None) },
        },
        ToRenderer::Fullscreen { page: 1, doc: 2, request: 3, on: true },
        ToRenderer::PermissionStates { page: 1, permissions: decisions::DELEGABLE },
        ToRenderer::Capture {
            page: 1,
            doc: 2,
            event: CaptureEvent::Devices {
                request: 3,
                devices: vec![MediaDevice { kind: DeviceKind::VideoInput, id: "a".repeat(64), label: "Camara".into(), group: "default".into() }],
            },
        },
        ToRenderer::Capture { page: 1, doc: 2, event: CaptureEvent::Changed {} },
        ToRenderer::PointerLock { page: 1, doc: 2, request: 3, result: PointerLockResult::Locked },
        ToRenderer::PictureInPicture { page: 1, doc: 2, player: 3, event: PipEvent::Entered, width: 4, height: 5 },
        ToRenderer::MediaButton { page: 1, button: MediaButton::SeekTo, position_ms: 5_000 },
        ToRenderer::FrameFullscreen { page: 1, doc: 2, frame: 3, on: false },
        ToRenderer::FrameLoaded { page: 1, doc: 2, frame: 3 },
        ToRenderer::FrameKept { page: 1, doc: 2, frame: 3 },
        ToRenderer::FrameMessage {
            page: 1,
            doc: 2,
            source: WindowRef::Child { frame: 3 },
            origin: "null".into(),
            data: Bytes(vec![1, 2]),
            ports: vec![(1, 2)],
        },
        ToRenderer::PortMessage { page: 1, doc: 2, port: 1 << 63, data: Bytes(vec![0]), ports: vec![] },
        ToRenderer::MessagePart { page: 1, first: true, data: Bytes(vec![5]) },
        ToRenderer::MessageCredit { bytes: 1 << 40, messages: 7 },
        ToRenderer::FrameRendered { page: 1, rendered: false },
        ToRenderer::FrameWatch { page: 1, doc: 2, frame: 3, watch: 6 },
        ToRenderer::Sight { page: 1, given: Some(Rect::new(0, -5, 10, 20)), place: None },
        ToRenderer::Sight {
            page: 1,
            given: None,
            place: Some(Place { shown: None, clip: Some(Rect::new(0, 0, 4, 4)), root: Some(Rect::new(-9, -9, 30, 30)), near: true }),
        },
        ToRenderer::FrameFocus { page: 1, doc: 2, at: FocusAt::Child { frame: 3 } },
        ToRenderer::FrameFocus { page: 1, doc: 2, at: FocusAt::Here {} },
        ToRenderer::FrameFocus { page: 1, doc: 2, at: FocusAt::Elsewhere {} },
        ToRenderer::TabEnter { page: 1, doc: 2, entry: TabEntry { after: Some(3), forward: false, commit: true } },
        ToRenderer::Idb { page: 1, doc: 2, ctx: 3, data: Bytes(vec![1, 0, 0, 0, 1]) },
        ToRenderer::ServiceWorker { page: 1, doc: 2, ctx: 1, data: Bytes(vec![1, 0, 0, 0, 1]) },
        ToRenderer::StartServiceWorker { page: 1, doc: 2, url: "https://a.test/sw.js".into(), module: true, start: Bytes(vec![1]) },
        ToRenderer::StartSharedWorker {
            page: 1,
            doc: 2,
            url: "https://a.test/w.js".into(),
            name: "uno".into(),
            module: false,
            credentials: Credentials::SameOrigin,
            source: Some(Bytes(vec![1])),
        },
        ToRenderer::SharedWorkerConnect { page: 1, doc: 2, port: 1 << 63, peer: (1 << 63) + 1 },
        ToRenderer::SharedWorkerError { page: 1, doc: 2, id: 3, message: "no".into() },
        ToRenderer::PortsArrive { page: 1, doc: 2, ctx: 1, ports: vec![(1 << 63, (1 << 63) + 1)] },
        ToRenderer::Gl { ctx: 1, data: Bytes(vec![1, 2, 3]) },
        ToRenderer::WsOpened { page: 1, doc: 2, socket: 3, protocol: "chat".into(), extensions: "permessage-deflate".into() },
        ToRenderer::WsMessage { page: 1, doc: 2, socket: 3, binary: true, data: Bytes(vec![1, 2, 3]) },
        ToRenderer::WsSent { page: 1, doc: 2, socket: 3, bytes: 99 },
        ToRenderer::WsPart { page: 1, doc: 2, socket: 3, data: Bytes(vec![4]) },
        ToRenderer::WsFailed { page: 1, doc: 2, socket: 3 },
        ToRenderer::WsClosed { page: 1, doc: 2, socket: 3, code: 1006, reason: "x".into(), clean: false },
        ToRenderer::Broadcast { page: 1, doc: 2, ctx: 3, channels: vec![1, 2], data: Bytes(vec![9]) },
        ToRenderer::Locks { page: 1, doc: 2, ctx: 0, event: LockEvent::Granted { id: 4 } },
        ToRenderer::Locks {
            page: 1,
            doc: 2,
            ctx: 0,
            event: LockEvent::Snapshot { id: 5, held: vec![LockInfo { name: "a".into(), exclusive: true, client: "c".into() }], pending: vec![] },
        },
        ToRenderer::Credentials {
            page: 1,
            doc: 2,
            event: CredentialsEvent::Created {
                id: 1,
                response: Attestation {
                    client_data_json: Bytes(b"{}".to_vec()),
                    credential_id: Bytes(vec![1; 16]),
                    authenticator_data: Bytes(vec![2; 37]),
                    attestation_object: Bytes(vec![3; 40]),
                    transports: 0x30,
                    attachment: None,
                    resident_key: Some(true),
                },
            },
        },
        ToRenderer::Credentials { page: 1, doc: 2, event: CredentialsEvent::Asserted { id: 2, response: assertion() } },
        ToRenderer::Credentials { page: 1, doc: 2, event: CredentialsEvent::Failed { id: 3, error: CredentialsError::Pending } },
        ToRenderer::Credentials { page: 1, doc: 2, event: CredentialsEvent::Available { id: 4, available: true } },
        ToRenderer::Device { page: 1, doc: 2, event: DeviceEvent::Locating { id: 1 } },
        ToRenderer::Device { page: 1, doc: 2, event: DeviceEvent::Position { id: 1, fix: fix() } },
        ToRenderer::Device { page: 1, doc: 2, event: DeviceEvent::LocationFailed { id: 1, error: LocationError::Policy } },
    ]
}

fn samples_to_browser() -> Vec<ToBrowser> {
    vec![
        ToBrowser::Hello { version: PROTOCOL_VERSION },
        ToBrowser::Pong { seq: 5 },
        ToBrowser::Waited {},
        ToBrowser::FrameReady { page: 1, doc: 1, surface: 2, buffer: 0, seq: 1, damage: vec![Rect::new(0, 0, 10, 10)] },
        ToBrowser::TitleChanged { page: 1, doc: 2, title: "Titulo".into() },
        ToBrowser::FaviconChanged { page: 1, doc: 2, width: 2, height: 1, rgba: Bytes(vec![0; 8]) },
        ToBrowser::CursorChanged { page: 1, cursor: Cursor::Hand },
        ToBrowser::HoverLink { page: 1, doc: 2, url: Some("https://a.example/".into()) },
        ToBrowser::HoverTitle { page: 1, doc: 2, text: Some("Una\nnota".into()) },
        ToBrowser::HoverTitle { page: 1, doc: 2, text: None },
        ToBrowser::Navigate {
            page: 1,
            doc: 2,
            url: "https://a.example/".into(),
            method: "POST".into(),
            upload: None,
            files: Vec::new(),
            body: Some(Bytes(b"a=1".to_vec())),
            content_type: Some("application/x-www-form-urlencoded".into()),
            disposition: Disposition::NewBackgroundTab,
            user_gesture: true,
            replace: false,
            form: true,
            referrer_policy: ReferrerPolicy::Default,
        },
        ToBrowser::Dialog { page: 1, doc: 2, dialog: 1, kind: DialogKind::Prompt, message: "?".into(), default_text: "x".into() },
        ToBrowser::ContextMenu {
            page: 1,
            doc: 2,
            info: ContextMenuInfo {
                x: 1,
                y: 2,
                link_url: Some("https://a.example/".into()),
                link_text: "a".into(),
                src_url: None,
                media: MediaKind::None,
                media_flags: 0,
                selection: String::new(),
                editable: false,
                edit_flags: edit_flags::CAN_COPY,
            },
        },
        ToBrowser::LoadStateChanged { page: 1, doc: 2, state: LoadState::Complete, progress: 1.0 },
        ToBrowser::FindResult { page: 1, find_id: 3, matches: 4, active: 1, final_update: true },
        ToBrowser::GetCookies { page: 1, doc: 2, request: 1 },
        ToBrowser::SetCookie { page: 1, doc: 2, line: "a=b; path=/".into() },
        ToBrowser::Storage { page: 1, doc: 2, request: 1, op: StorageOp::Set { key: "k".into(), value: "v".into() } },
        ToBrowser::SessionStorage { page: 1, doc: 2, request: 4, op: StorageOp::Remove { key: "k".into() } },
        ToBrowser::ScrollPosition { page: 1, doc: 2, x: 0.0, y: 240.5 },
        ToBrowser::FormState { page: 1, doc: 2, state: Box::new(FormState { url: "https://a.example/".into(), controls: vec![control()] }) },
        ToBrowser::Console { page: 1, doc: 2, level: ConsoleLevel::Warning, message: "m".into(), source: "s".into(), line: 3 },
        ToBrowser::PermissionRequest { page: 1, doc: 2, request: 1, kind: PermissionKind::Geolocation },
        ToBrowser::Fetch {
            opaque_origin: false,
            page: 1,
            doc: 2,
            request: 1,
            url: "https://a.example/x.png".into(),
            method: "GET".into(),
            headers: vec![("accept".into(), "image/*".into())],
            upload: None,
            files: Vec::new(),
            progress: false,
            body: None,
            destination: Destination::Image,
            mode: RequestMode::NoCors,
            credentials: Credentials::SameOrigin,
            cache: CacheMode::Default,
            redirect: RedirectMode::Follow,
            referrer_policy: ReferrerPolicy::Default,
            referrer: Some("https://a.example/otra".into()),
            integrity: "sha256-x".into(),
            window_sync: false,
            keepalive: false,
            csp_src: Vec::new(),
            worker: 0,
            paced: true,
            priority: FetchPriority::Low,
        },
        ToBrowser::CancelFetch { page: 1, request: 1 },
        ToBrowser::NetRead { page: 1, request: 1, bytes: 65536 },
        ToBrowser::WasmMemory { id: 3, total: 1 << 29 },
        ToBrowser::ZoneRules { request: 7, name: "America/Argentina/Buenos_Aires".into() },
        ToBrowser::Preconnect { page: 1, doc: 2, url: "https://a.example".into(), dns_only: false, anonymous: true },
        ToBrowser::FontRequest { file: 3 },
        ToBrowser::ClipboardWrite { page: 1, doc: 2, command_id: 7, request: 0, data: ClipboardData { text: Some("x".into()), ..Default::default() } },
        ToBrowser::ClipboardPixels { page: 1, data: Bytes(vec![1; 8]) },
        ToBrowser::ClipboardRead { page: 1, doc: 2, request: 4, image: true },
        ToBrowser::SameDocumentNavigation {
            page: 1,
            doc: 2,
            url: "https://a.example/#b".into(),
            replace: false,
            key: "k".into(),
            id: "i".into(),
            state: Bytes(vec![1]),
            history_state: Bytes(vec![2]),
        },
        ToBrowser::HistoryTraverse { page: 1, doc: 2, key: "k".into() },
        ToBrowser::HistoryTraverseCanceled { page: 1, doc: 2, key: "k".into() },
        ToBrowser::HistoryStop { page: 1, doc: 2, frame: 3 },
        ToBrowser::HistoryNavigationState { page: 1, doc: 2, state: Bytes(vec![3]) },
        ToBrowser::TextInputState { page: 1, editable: true, password: true, purpose: 0, caret: Rect::new(1, 2, 1, 16), around: None },
        ToBrowser::TextInputState {
            page: 1,
            editable: true,
            password: false,
            purpose: 6,
            caret: Rect::new(1, 2, 1, 16),
            around: Some(SurroundingText { text: "ab".into(), cursor: 1, anchor: 2 }),
        },
        ToBrowser::HistoryGo { page: 1, doc: 2, delta: -1 },
        ToBrowser::SaveDocument { page: 1, doc: 2 },
        ToBrowser::PrintData { page: 1, data: Bytes(b"%PDF".to_vec()) },
        ToBrowser::PrintEnd { page: 1, ok: true },
        ToBrowser::Reload { page: 1, doc: 2 },
        ToBrowser::FrameRequest { page: 1 },
        ToBrowser::Frozen { page: 1, doc: 2, ok: true },
        ToBrowser::BeforeUnloadReply { page: 1, doc: 2, request: 7, wants: true },
        ToBrowser::BeforeUnloadListeners { page: 1, doc: 2, any: true },
        ToBrowser::FrameNavigate {
            page: 1,
            doc: 2,
            frame: 3,
            url: "about:srcdoc".into(),
            srcdoc: Some("<p>hola".into()),
            name: "n".into(),
            sandbox: sandbox::parse(Some("allow-scripts allow-forms")),
            referrer_policy: ReferrerPolicy::NoReferrer,
            replace: false,
            look: FrameLook { no_scrollbars: true, margin: (None, Some(7)) },
            allow: "fullscreen; cross-origin-isolated".into(),
            allowfullscreen: true,
            parsed: true,
        },
        ToBrowser::MetaPolicy { page: 1, doc: 2, policy: "frame-src 'none'".into() },
        ToBrowser::DocumentBase { page: 1, doc: 2, url: "https://a.example/base/".into() },
        ToBrowser::TabDone { page: 1, doc: 2, step: TabStep::Child { frame: 3 } },
        ToBrowser::TabDone { page: 1, doc: 2, step: TabStep::Stayed {} },
        ToBrowser::TabDone { page: 1, doc: 2, step: TabStep::Out {} },
        ToBrowser::KeyAnswer { page: 1, ask: 3, prevented: true },
        ToBrowser::FrameSandbox { page: 1, doc: 2, frame: 3, sandbox: sandbox::parse(Some("allow-scripts")) },
        ToBrowser::Fullscreen { page: 1, doc: 2, request: 3, on: true },
        ToBrowser::PointerLock { page: 1, doc: 2, request: 3, on: true, unadjusted: false },
        ToBrowser::ZoomWheel { page: 1, zoom_in: true },
        ToBrowser::PictureInPicture { page: 1, doc: 2, player: 3, ask: PipAsk::Request, width: 4, height: 5 },
        ToBrowser::MediaPanel { page: 1, doc: 2, panel: None },
        ToBrowser::MediaPanel {
            page: 1,
            doc: 2,
            panel: Some(MediaPanelInfo {
                title: "t".into(),
                artist: "a".into(),
                album: "b".into(),
                playing: true,
                next: true,
                previous: false,
                seek: true,
                duration_ms: 60_000,
                position_ms: 1_000,
                rate_milli: 1000,
            }),
        },
        ToBrowser::FrameFullscreen { page: 1, doc: 2, frame: 3, on: true },
        ToBrowser::FrameDetach { page: 1, doc: 2, frame: 3 },
        ToBrowser::FramePlacements {
            page: 1,
            frames: vec![FramePlacement {
                frame: 3,
                rect: Rect::new(10, -20, 300, 150),
                clip: Rect::new(10, 0, 300, 130),
                covers: vec![Rect::new(0, 0, 50, 20)],
                input: false,
                shape: Some(FrameShape { radii: [(8.0, 4.0); 4], k: [-100.0, 0.0, 1.0, 100.0], insets: [1.0, 2.0, 3.0, 4.0] }),
                zoom: 1500,
            }],
        },
        ToBrowser::PostMessage { page: 1, doc: 2, target: WindowRef::Parent {}, target_origin: "*".into(), data: Bytes(vec![7; 16]), ports: vec![(3, 4)] },
        ToBrowser::PortMessage { page: 1, doc: 2, port: 3, data: Bytes(vec![0]), ports: vec![(5, 6)] },
        ToBrowser::MessagePart { page: 1, doc: 2, first: false, data: Bytes(vec![5]) },
        ToBrowser::BodyLater {},
        ToBrowser::MessageBody { page: 1, doc: 2, data: Bytes(vec![6]) },
        ToBrowser::PortClose { page: 1, doc: 2, port: 3 },
        ToBrowser::FrameRendered { page: 1, doc: 2, frame: 3, rendered: true },
        ToBrowser::VisibilityWanted { page: 1, doc: 2, wanted: 1 },
        ToBrowser::FrameSight { page: 1, doc: 2, frame: 3, given: Some(Rect::new(0, 0, 10, 20)), place: Some(Place { near: true, ..Place::default() }) },
        ToBrowser::FrameSight { page: 1, doc: 2, frame: 3, given: None, place: None },
        ToBrowser::Idb { page: 1, doc: 2, ctx: 0, data: Bytes(vec![9; 8]) },
        ToBrowser::ServiceWorker { page: 1, doc: 2, ctx: 0, data: Bytes(vec![9; 8]) },
        ToBrowser::SharedWorker {
            page: 1,
            doc: 2,
            id: 3,
            url: "https://a.test/w.js".into(),
            name: "uno".into(),
            module: true,
            credentials: Credentials::Include,
            port: 4,
            peer: 5,
            csp_src: vec![vec!["'self'".into()]],
            source: None,
        },
        ToBrowser::SharedWorkerClosed { page: 1, doc: 2, failed: true },
        ToBrowser::NavigateFrame {
            page: 1,
            doc: 2,
            window: Some(WindowRef::Frame { id: 8 }),
            name: String::new(),
            url: "https://a.example/".into(),
            method: "GET".into(),
            upload: None,
            files: Vec::new(),
            body: None,
            content_type: None,
            user_gesture: true,
            replace: false,
            form: true,
            opener: true,
            referrer_policy: ReferrerPolicy::Origin,
        },
        ToBrowser::WsOpen {
            opaque_origin: false,
            page: 1,
            doc: 2,
            socket: 3,
            worker: 4,
            url: "wss://a.example/s".into(),
            protocols: vec!["a".into(), "b".into()],
        },
        ToBrowser::WsSend { page: 1, doc: 2, socket: 3, binary: false, data: Bytes(b"hola".to_vec()) },
        ToBrowser::WsClose { page: 1, doc: 2, socket: 3, code: Some(1000), reason: "adios".into() },
        ToBrowser::WsClose { page: 1, doc: 2, socket: 3, code: None, reason: String::new() },
        ToBrowser::WsAbort { page: 1, doc: 2, socket: 3 },
        ToBrowser::Broadcast { page: 1, doc: 2, ctx: 0, op: BroadcastOp::Open { channel: 1, name: "canal".into() } },
        ToBrowser::Broadcast { page: 1, doc: 2, ctx: 3, op: BroadcastOp::Post { channel: 1, data: Bytes(vec![1, 2]) } },
        ToBrowser::Broadcast { page: 1, doc: 2, ctx: 0, op: BroadcastOp::Delivered { bytes: 2 } },
        ToBrowser::Locks { page: 1, doc: 2, ctx: 0, op: LockOp::Request { id: 1, name: "l".into(), exclusive: true, if_available: false, steal: true } },
        ToBrowser::Locks { page: 1, doc: 2, ctx: 0, op: LockOp::Query { id: 2 } },
        ToBrowser::Locks { page: 1, doc: 2, ctx: 0, op: LockOp::SnapshotRead {} },
        ToBrowser::Credentials { page: 1, doc: 2, op: CredentialsOp::Create { id: 1, request: Box::new(create_request()) } },
        ToBrowser::Credentials { page: 1, doc: 2, op: CredentialsOp::Get { id: 2, request: get_request() } },
        ToBrowser::Credentials { page: 1, doc: 2, op: CredentialsOp::Abort { id: 2 } },
        ToBrowser::Credentials { page: 1, doc: 2, op: CredentialsOp::Available { id: 3 } },
        ToBrowser::Capture { page: 1, doc: 2, op: CaptureOp::Enumerate { request: 1 } },
        ToBrowser::Capture { page: 1, doc: 2, op: CaptureOp::Watch {} },
        ToBrowser::Device { page: 1, doc: 2, op: DeviceOp::Locate { id: 1, high_accuracy: true, watch: false, maximum_age_ms: 60_000 } },
        ToBrowser::Device { page: 1, doc: 2, op: DeviceOp::StopLocating { id: 1 } },
        ToBrowser::CoordGone { page: 1, doc: 2, ctx: 3 },
        ToBrowser::AudioOpen { page: 1, doc: 2, player: 3, sample_rate: 48_000 },
        ToBrowser::Gl { page: 1, doc: 2, ctx: 1, data: Bytes(vec![1, 2, 3]) },
    ]
}

/// Salida de Web Audio: frecuencia y anillo acotados.
#[test]
fn audio_output_is_validated() {
    let open = |sample_rate| ToBrowser::AudioOpen { page: 1, doc: 2, player: 3, sample_rate };
    assert!(open(3000).validate().is_ok() && open(768_000).validate().is_ok());
    assert!(open(2999).validate().is_err() && open(768_001).validate().is_err() && open(0).validate().is_err());
    let ring = |len| ToRenderer::MediaEvent { page: 1, doc: 2, player: 3, event: MediaEvent::AudioRing { handle: 9, len } };
    assert!(ring(1 << 20).validate().is_ok());
    assert!(ring(MAX_AUDIO_RING + 1).validate().is_err());
    let m = ring(4096);
    assert_eq!(ToRenderer::decode(&m.encode()).unwrap(), m);
}

/// El sonido de un elemento capturado: la orden y su anillo, acotado.
#[test]
fn element_capture_is_validated() {
    let order = ToBrowser::MediaCommand { page: 1, player: 3, command: MediaCommand::Capture {} };
    assert!(order.validate().is_ok());
    assert_eq!(ToBrowser::decode(&order.encode()).unwrap(), order);
    let ring = |len| ToRenderer::MediaEvent { page: 1, doc: 2, player: 3, event: MediaEvent::CaptureRing { handle: 9, len, control: 7 } };
    assert_eq!(ToRenderer::decode(&ring(4096).encode()).unwrap(), ring(4096));
    assert!(ring(MAX_AUDIO_RING).validate().is_ok());
    assert!(ring(MAX_AUDIO_RING + 1).validate().is_err());
}

#[test]
fn roundtrip_all() {
    for m in samples_to_renderer() {
        let b = m.encode();
        assert_eq!(ToRenderer::decode(&b).unwrap(), m, "{}", m.name());
    }
    for m in samples_to_browser() {
        let b = m.encode();
        assert_eq!(ToBrowser::decode(&b).unwrap(), m, "{}", m.name());
    }
}

#[test]
fn every_truncation_fails() {
    for m in samples_to_browser() {
        let b = m.encode();
        for n in 0..b.len() {
            assert!(ToBrowser::decode(&b[..n]).is_err(), "{} truncado a {n}", m.name());
        }
        let mut extra = b.clone();
        extra.push(0);
        assert_eq!(ToBrowser::decode(&extra), Err(DecodeError::TrailingBytes));
    }
    for m in samples_to_renderer() {
        let b = m.encode();
        for n in 0..b.len() {
            assert!(ToRenderer::decode(&b[..n]).is_err(), "{} truncado a {n}", m.name());
        }
    }
}

#[test]
fn version_and_tags() {
    let mut b = ToBrowser::Pong { seq: 1 }.encode();
    b[0] = 99;
    assert_eq!(ToBrowser::decode(&b), Err(DecodeError::Version(99)));
    let mut b = ToBrowser::Pong { seq: 1 }.encode();
    b[2] = 0xFF;
    assert!(matches!(ToBrowser::decode(&b), Err(DecodeError::BadTag(..))));
}

#[test]
fn semantic_validation() {
    let shared = |url: &str, size: usize| ToBrowser::SharedWorker {
        page: 1,
        doc: 1,
        id: 1,
        url: url.into(),
        name: String::new(),
        module: false,
        credentials: Credentials::SameOrigin,
        port: 1,
        peer: 2,
        csp_src: Vec::new(),
        source: Some(Bytes(vec![0; size])),
    };
    let bad = [
        // Solo un `blob:` manda su script, y en un mensaje no caben mas que sus trozos.
        shared("https://a.test/w.js", 1),
        shared("data:text/javascript,1", 1),
        shared("blob:https://a.test/u", limits::MAX_MESSAGE + 1),
        ToBrowser::FrameReady { page: 1, doc: 1, surface: 1, buffer: 2, seq: 0, damage: vec![] },
        ToBrowser::FrameReady { page: 1, doc: 1, surface: 1, buffer: 0, seq: 0, damage: vec![Rect::new(0, 0, -5, 3)] },
        ToBrowser::FrameReady { page: 1, doc: 1, surface: 1, buffer: 0, seq: 0, damage: vec![Rect::new(0, 0, 1, 1); 65] },
        ToBrowser::FaviconChanged { page: 1, doc: 1, width: 2, height: 2, rgba: Bytes(vec![0; 15]) },
        ToBrowser::FaviconChanged { page: 1, doc: 1, width: 1000, height: 1, rgba: Bytes(vec![0; 4000]) },
        ToBrowser::TitleChanged { page: 1, doc: 1, title: "x".repeat(5000) },
        ToBrowser::LoadStateChanged { page: 1, doc: 1, state: LoadState::Started, progress: 2.0 },
        ToBrowser::FindResult { page: 1, find_id: 1, matches: 1, active: 2, final_update: true },
        ToBrowser::SetCookie { page: 1, doc: 1, line: "a=b\nc".into() },
        ToBrowser::Navigate {
            page: 1,
            doc: 1,
            url: String::new(),
            method: "GET".into(),
            upload: None,
            files: Vec::new(),
            body: None,
            content_type: None,
            disposition: Disposition::CurrentTab,
            user_gesture: false,
            replace: false,
            form: false,
            referrer_policy: ReferrerPolicy::Default,
        },
    ];
    for m in bad {
        let b = m.encode();
        assert!(ToBrowser::decode(&b).is_err(), "{m:?}");
    }
}

/// Los antepasados de un marco: como mucho los de la profundidad maxima, y cada uno un origen.
#[test]
fn frame_ancestors_are_bounded() {
    let m = |ancestors| ToRenderer::FrameContext {
        page: 1,
        doc: 1,
        tab: 1,
        depth: 1,
        ancestors,
        origin: "null".into(),
        base: String::new(),
        name: String::new(),
        cookies_blocked: false,
        look: FrameLook::default(),
        parent: 1,
        key: 1,
        frame: 1,
    };
    let most = limits::MAX_FRAME_DEPTH as usize + 1;
    let good = m(vec!["null".into(); most]);
    assert_eq!(ToRenderer::decode(&good.encode()).unwrap(), good);
    for bad in [m(vec!["null".into(); most + 1]), m(vec!["x".repeat(limits::MAX_ORIGIN + 1)])] {
        assert!(ToRenderer::decode(&bad.encode()).is_err());
    }
}

/// Lienzos WebGL de una superficie: como mucho 16, de un contexto (nunca el 0) y con
/// rectangulos sensatos de destino no vacio.
#[test]
fn gl_layers_are_validated() {
    let r = Rect::new(0, 0, 10, 10);
    let gl = |ctx, dest| GlRect { ctx, dest, area: r, backdrop: 0, after: 0 };
    let video = VideoRect { player: 1, dest: r, area: r };
    let m = |gl| ToBrowser::VideoLayers { page: 1, surface: 1, videos: vec![video], gl };
    let good = m(vec![gl(3, r), gl(4, Rect::new(-5, -5, 20, 20)), GlRect { backdrop: 0x1020_30FF, after: 1, ..gl(5, r) }]);
    assert_eq!(ToBrowser::decode(&good.encode()).unwrap(), good);
    // Debajo de mas videos de los que hay, o sobre un fondo que no es opaco, tampoco.
    let (deep, faint) = (GlRect { after: 2, ..gl(1, r) }, GlRect { backdrop: 0x1020_3080, ..gl(1, r) });
    for bad in [
        m(vec![deep]),
        m(vec![faint]),
        m(vec![gl(0, r)]),
        m(vec![gl(1, Rect::new(0, 0, 0, 5))]),
        m(vec![gl(1, Rect::new(0, 0, -1, 5))]),
        m(vec![gl(1, r); 17]),
        m(vec![GlRect { area: Rect::new(0, 0, 5, -1), ..gl(1, r) }]),
    ] {
        assert!(ToBrowser::decode(&bad.encode()).is_err(), "{bad:?}");
    }
    let on = ToRenderer::GlLayers { page: 7, on: true };
    assert_eq!(ToRenderer::decode(&on.encode()).unwrap(), on);
}

#[test]
fn rejects_non_canonical_primitives() {
    // Booleano 2 en HoverLink { url: None } -> la opcion vale 2.
    let mut b = ToBrowser::HoverLink { page: 1, doc: 1, url: None }.encode();
    let last = b.len() - 1;
    b[last] = 2;
    assert!(ToBrowser::decode(&b).is_err());
    // NaN en el progreso.
    let mut b = ToBrowser::LoadStateChanged { page: 1, doc: 1, state: LoadState::Started, progress: 0.5 }.encode();
    let n = b.len();
    b[n - 4..].copy_from_slice(&f32::NAN.to_bits().to_le_bytes());
    assert!(ToBrowser::decode(&b).is_err());
    // UTF-8 invalido.
    let mut b = ToBrowser::TitleChanged { page: 1, doc: 1, title: "ab".into() }.encode();
    let n = b.len();
    b[n - 1] = 0xFF;
    assert_eq!(ToBrowser::decode(&b), Err(DecodeError::InvalidUtf8));
}

#[test]
fn declared_lengths_do_not_allocate() {
    // Lista de danos declarando u32::MAX elementos con 0 bytes detras.
    let mut w = wire::Writer::new();
    w.u16(PROTOCOL_VERSION);
    w.u16(3);
    for v in [1u32, 1] {
        w.u32(v);
    }
    w.u8(0);
    w.u32(0);
    w.u32(u32::MAX);
    assert!(ToBrowser::decode(&w.buf).is_err());
    let mut w = wire::Writer::new();
    w.u16(PROTOCOL_VERSION);
    w.u16(4);
    w.u32(1);
    w.u64(1);
    w.u32(3_000_000);
    assert!(ToBrowser::decode(&w.buf).is_err());
}

/// Mutaciones aleatorias deterministas: nunca debe haber panico.
#[test]
fn fuzz_mutations_never_panic() {
    let mut seed = 0x9E37_79B9_7F4A_7C15u64;
    let mut next = move || {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        seed
    };
    let mut base: Vec<Vec<u8>> = samples_to_browser().iter().map(ToBrowser::encode).collect();
    base.extend(samples_to_renderer().iter().map(ToRenderer::encode));
    let mut ok = 0;
    for i in 0..60_000 {
        let mut b = base[i % base.len()].clone();
        let flips = 1 + (next() % 4) as usize;
        for _ in 0..flips {
            if b.is_empty() {
                break;
            }
            let p = (next() as usize) % b.len();
            match next() % 3 {
                0 => b[p] = next() as u8,
                1 => {
                    b.truncate(p);
                }
                _ => b.insert(p, next() as u8),
            }
        }
        if ToBrowser::decode(&b).is_ok() {
            ok += 1;
        }
        let _ = ToRenderer::decode(&b);
    }
    // Algunas mutaciones siguen siendo validas (valores numericos); la mayoria no.
    assert!(ok < 60_000);
    // Basura pura.
    for len in 0..512usize {
        let b: Vec<u8> = (0..len).map(|_| next() as u8).collect();
        let _ = ToBrowser::decode(&b);
        let _ = ToRenderer::decode(&b);
    }
}

#[test]
fn surface_layout() {
    let l = SurfaceLayout::new(100, 50).unwrap();
    assert_eq!(l.stride(), 400);
    assert_eq!(l.buffer_offset(0), Some(64));
    assert_eq!(l.buffer_offset(1), Some(64 + 20_000));
    assert_eq!(l.buffer_offset(2), None);
    assert_eq!(l.total_len(), 64 + 40_000);
    assert!(SurfaceLayout::new(0, 10).is_none());
    assert!(SurfaceLayout::new(16_384, 16_384).is_none(), "2 GiB supera el maximo");
    assert_eq!(Rect::new(-5, -5, 10, 10).clip(3, 3), Some(Rect::new(0, 0, 3, 3)));
    assert_eq!(Rect::new(5, 5, 10, 10).clip(3, 3), None);
}

#[test]
fn frame_messages_are_bounded() {
    let meta = |len: usize| ToBrowser::MetaPolicy { page: 1, doc: 1, policy: "a".repeat(len) };
    assert!(meta(limits::MAX_META_CSP).validate().is_ok());
    assert!(meta(limits::MAX_META_CSP + 1).validate().is_err());
    let nav = |name: &str, sandbox: u32| ToBrowser::FrameNavigate {
        page: 1,
        doc: 1,
        frame: 1,
        url: "about:blank".into(),
        srcdoc: None,
        name: name.into(),
        sandbox,
        referrer_policy: ReferrerPolicy::Default,
        replace: false,
        look: FrameLook::default(),
        allow: if sandbox == 7 { "a".repeat(limits::MAX_FRAME_ALLOW + 1) } else { String::new() },
        allowfullscreen: false,
        parsed: false,
    };
    assert!(nav("ok", 0).validate().is_ok());
    assert!(nav("ok", 7).validate().is_err());
    assert!(nav(&"n".repeat(limits::MAX_WINDOW_NAME), 0).validate().is_ok());
    assert!(nav(&"n".repeat(limits::MAX_WINDOW_NAME + 1), 0).validate().is_err());
    assert!(nav("ok", sandbox::ALL + 1).validate().is_err());
    let changed = |sandbox: u32| ToBrowser::FrameSandbox { page: 1, doc: 1, frame: 1, sandbox };
    assert!(changed(sandbox::ALL).validate().is_ok());
    assert!(changed(sandbox::ALL + 1).validate().is_err());
    let margin = |m: Option<u32>| ToBrowser::FrameNavigate {
        page: 1,
        doc: 1,
        frame: 1,
        url: "about:blank".into(),
        srcdoc: None,
        name: "ok".into(),
        sandbox: 0,
        referrer_policy: ReferrerPolicy::Default,
        replace: false,
        look: FrameLook { margin: (m, m), ..FrameLook::default() },
        allow: String::new(),
        allowfullscreen: false,
        parsed: false,
    };
    assert!(margin(Some(limits::MAX_FRAME_MARGIN)).validate().is_ok());
    assert!(margin(Some(limits::MAX_FRAME_MARGIN + 1)).validate().is_err());
    // Un marco por nombre o posicion: base conocida, y nombre o posicion, no los dos.
    let post = |target: WindowRef| ToBrowser::PostMessage { page: 1, doc: 1, target, target_origin: "*".into(), data: Bytes(vec![0]), ports: vec![] };
    let named = |base: u8, index: u32, name: &str| WindowRef::Named { base, id: 0, index, name: name.into() };
    assert!(post(named(window_base::PARENT, u32::MAX, "ctl")).validate().is_ok());
    assert!(post(named(window_base::TOP, 2, "")).validate().is_ok());
    assert!(post(named(0, u32::MAX, "ctl")).validate().is_err());
    assert!(post(named(window_base::FRAME + 1, 0, "")).validate().is_err());
    assert!(post(named(window_base::PARENT, 1, "a")).validate().is_err());
    assert!(post(named(window_base::PARENT, u32::MAX, "")).validate().is_err());
    assert!(post(named(window_base::PARENT, u32::MAX, &"n".repeat(limits::MAX_FRAME_NAME + 1))).validate().is_err());
    let m = post(named(window_base::CHILD, u32::MAX, "uno"));
    assert_eq!(ToBrowser::decode(&m.encode()).unwrap(), m);
    let place = |n: usize, covers: usize| ToBrowser::FramePlacements {
        page: 1,
        frames: (0..n)
            .map(|i| FramePlacement {
                frame: i as u32,
                rect: Rect::new(0, 0, 1, 1),
                clip: Rect::new(0, 0, 1, 1),
                covers: vec![Rect::new(0, 0, 1, 1); covers],
                input: true,
                shape: None,
                zoom: 1000,
            })
            .collect(),
    };
    assert!(place(limits::MAX_FRAMES_PER_DOCUMENT, 1).validate().is_ok());
    assert!(place(limits::MAX_FRAMES_PER_DOCUMENT + 1, 0).validate().is_err());
    assert!(place(1, limits::MAX_FRAME_COVERS + 1).validate().is_err());
    // Y el `zoom` del elemento: 0 vale (el navegador lo toma por 1); uno enorme, no.
    for (zoom, ok) in [(0, true), (1_000_000, true), (1_000_001, false), (u32::MAX, false)] {
        let mut m = place(1, 0);
        if let ToBrowser::FramePlacements { frames, .. } = &mut m {
            frames[0].zoom = zoom;
        }
        assert_eq!(m.validate().is_ok(), ok, "{zoom}");
    }
    // La forma de las esquinas la manda contenido hostil: fuera de tope, el mensaje no vale.
    let shaped = |shape: FrameShape| {
        let mut m = place(1, 0);
        if let ToBrowser::FramePlacements { frames, .. } = &mut m {
            frames[0].shape = Some(shape);
        }
        m
    };
    let good = FrameShape { radii: [(10.0, 10.0); 4], k: [0.0; 4], insets: [0.0; 4] };
    assert!(shaped(good.clone()).validate().is_ok());
    for bad in [
        FrameShape { radii: [(-1.0, 1.0); 4], ..good.clone() },
        FrameShape { radii: [(1.0, 2e6); 4], ..good.clone() },
        FrameShape { k: [1e9, 0.0, 0.0, 0.0], ..good.clone() },
        FrameShape { insets: [0.0, 0.0, -5.0, 0.0], ..good.clone() },
    ] {
        assert!(shaped(bad.clone()).validate().is_err(), "{bad:?}");
    }
    // Un numero que no es finito no llega a leerse, ni un mensaje cortado a media forma.
    for bad in [FrameShape { k: [f32::NAN; 4], ..good.clone() }, FrameShape { radii: [(f32::INFINITY, 1.0); 4], ..good.clone() }] {
        assert!(ToBrowser::decode(&shaped(bad).encode()).is_err());
    }
    let whole = shaped(good).encode();
    assert!((1..40).all(|cut| ToBrowser::decode(&whole[..whole.len() - cut]).is_err()));
    let post = |origin: &str| ToBrowser::PostMessage {
        page: 1,
        doc: 1,
        target: WindowRef::Top {},
        target_origin: origin.into(),
        data: Bytes(Vec::new()),
        ports: Vec::new(),
    };
    assert!(post("*").validate().is_ok() && post("").validate().is_err());
    // El atributo `sandbox`: vacio lo quita todo; sin atributo no hay aislamiento.
    assert_eq!(sandbox::parse(None), 0);
    assert_eq!(sandbox::parse(Some("")), sandbox::ON);
    assert!(sandbox::allows(0, sandbox::SCRIPTS) && !sandbox::allows(sandbox::ON, sandbox::SCRIPTS));
    assert!(sandbox::allows(sandbox::parse(Some("ALLOW-SCRIPTS otra")), sandbox::SCRIPTS));
    // Un marco anidado nunca gana permisos sobre el que lo contiene.
    let (outer, inner) = (sandbox::parse(Some("allow-scripts")), sandbox::parse(Some("allow-scripts allow-forms")));
    assert_eq!(sandbox::inherit(outer, inner), outer);
    assert_eq!(sandbox::inherit(outer, 0), outer);
    assert_eq!(sandbox::inherit(0, inner), inner);
}

#[test]
fn idb_chunks_are_bounded() {
    let big = ToBrowser::Idb { page: 1, doc: 1, ctx: 0, data: Bytes(vec![0; limits::MAX_IDB_CHUNK + 1]) };
    assert!(ToBrowser::decode(&big.encode()).is_err());
    let empty = ToBrowser::Idb { page: 1, doc: 1, ctx: 0, data: Bytes(vec![]) };
    assert!(ToBrowser::decode(&empty.encode()).is_err());
}

#[test]
fn websocket_messages_are_bounded() {
    let open =
        |url: &str, protocols: Vec<String>| ToBrowser::WsOpen { opaque_origin: false, page: 1, doc: 1, socket: 1, worker: 0, url: url.into(), protocols };
    assert!(open("wss://a.example/", vec!["chat".into()]).validate().is_ok());
    assert!(open("", vec![]).validate().is_err());
    assert!(open("wss://a.example/", vec!["a b".into()]).validate().is_err(), "espacio en un subprotocolo");
    assert!(open("wss://a.example/", vec![String::new()]).validate().is_err());
    assert!(open("wss://a.example/", (0..=limits::MAX_WS_PROTOCOLS).map(|i| format!("p{i}")).collect()).validate().is_err());
    let send = |n: usize| ToBrowser::WsSend { page: 1, doc: 1, socket: 1, binary: true, data: Bytes(vec![0; n]) };
    assert!(send(limits::MAX_WS_SEND).validate().is_ok() && send(limits::MAX_WS_SEND + 1).validate().is_err());
    let close = |code: Option<u16>, reason: &str| ToBrowser::WsClose { page: 1, doc: 1, socket: 1, code, reason: reason.into() };
    assert!(
        close(None, "").validate().is_ok()
            && close(Some(1000), "ok").validate().is_ok()
            && close(Some(3000), "").validate().is_ok()
            && close(Some(4999), "").validate().is_ok()
    );
    for bad in [999, 1001, 1005, 1006, 2999, 5000] {
        assert!(close(Some(bad), "").validate().is_err(), "{bad}");
    }
    assert!(close(Some(1000), &"x".repeat(limits::MAX_WS_REASON + 1)).validate().is_err());
    let msg = |n: usize| ToRenderer::WsMessage { page: 1, doc: 1, socket: 1, binary: false, data: Bytes(vec![b'a'; n]) };
    assert!(msg(limits::MAX_MESSAGE).validate().is_ok() && msg(limits::MAX_MESSAGE + 1).validate().is_err());
}

/// `BroadcastChannel` y Web Locks: nombres y mensajes acotados, y lo que el estandar no permite
/// (nombres con `-` delante, `steal` con `ifAvailable` o compartido) ni siquiera llega.
#[test]
fn coordination_messages_are_bounded() {
    let bc = |op: BroadcastOp| ToBrowser::Broadcast { page: 1, doc: 1, ctx: 0, op };
    let name = |n: usize| "x".repeat(n);
    assert!(bc(BroadcastOp::Open { channel: 1, name: name(limits::MAX_COORD_NAME) }).validate().is_ok());
    assert!(bc(BroadcastOp::Open { channel: 1, name: name(limits::MAX_COORD_NAME + 1) }).validate().is_err());
    assert!(bc(BroadcastOp::Post { channel: 1, data: Bytes(vec![0; limits::MAX_MESSAGE]) }).validate().is_ok());
    assert!(bc(BroadcastOp::Post { channel: 1, data: Bytes(vec![0; limits::MAX_MESSAGE + 1]) }).validate().is_err());
    let lock = |name: &str, exclusive, if_available, steal| ToBrowser::Locks {
        page: 1,
        doc: 1,
        ctx: 0,
        op: LockOp::Request { id: 1, name: name.into(), exclusive, if_available, steal },
    };
    assert!(lock("a", true, false, true).validate().is_ok() && lock("a", false, true, false).validate().is_ok());
    // Con `-` solo los codificados (unidades UTF-16 en hexadecimal).
    assert!(lock("-d800", true, false, false).validate().is_ok() && lock("-dc00d800", true, false, false).validate().is_ok());
    for bad in [
        lock("-a", true, false, false),
        lock("-", true, false, false),
        lock("-foo", true, false, false),
        lock("-zzzz", true, false, false),
        lock("-d800d", true, false, false),
        lock("a", true, true, true),
        lock("a", false, false, true),
        lock(&name(limits::MAX_COORD_NAME + 1), true, false, false),
    ] {
        assert!(bad.validate().is_err(), "{bad:?}");
    }
    assert!(ToBrowser::CoordGone { page: 1, doc: 1, ctx: 0 }.validate().is_err(), "el documento no es un worker");
    let to = |channels: Vec<u32>| ToRenderer::Broadcast { page: 1, doc: 1, ctx: 0, channels, data: Bytes(vec![]) };
    assert!(to(vec![1]).validate().is_ok());
    assert!(to(vec![]).validate().is_err() && to(vec![1; limits::MAX_CLIENT_CHANNELS + 1]).validate().is_err());
    let info = |client: usize| LockInfo { name: "a".into(), exclusive: false, client: name(client) };
    let snap = |held: Vec<LockInfo>| ToRenderer::Locks { page: 1, doc: 1, ctx: 0, event: LockEvent::Snapshot { id: 1, held, pending: vec![] } };
    assert!(snap(vec![info(limits::MAX_CLIENT_ID)]).validate().is_ok());
    assert!(snap(vec![info(limits::MAX_CLIENT_ID + 1)]).validate().is_err());
    assert!(snap(vec![info(1); limits::MAX_LOCK_SNAPSHOT + 1]).validate().is_err());
}

/// Muestras de Media Source: el relleno del final (`DiscardPadding`) nunca negativo ni enorme.
#[test]
fn mse_frames_are_validated() {
    let op = |duration: i64, discard: i64| MseOp::Frames { track: 1, frames: vec![MseFrame { pts: 0, dts: 0, duration, size: 1, key: true, discard }] };
    assert!(op(200_000, 0).is_valid() && op(200_000, 65_000).is_valid() && op(0, MAX_MEDIA_TICKS).is_valid());
    assert!(!op(200_000, -1).is_valid() && !op(200_000, MAX_MEDIA_TICKS + 1).is_valid() && !op(-1, 0).is_valid());
}

/// Una seccion de `MediaSource` vacia o mayor que el tope no pasa.
#[test]
fn mse_shared_sections_are_bounded() {
    let op = |len: usize| MseOp::Shared { track: 1, section: u64::MAX, len: len as u32 };
    assert!(op(1).is_valid() && op(MAX_MSE_SHARED).is_valid());
    assert!(!op(0).is_valid() && !op(MAX_MSE_SHARED + 1).is_valid() && !op(u32::MAX as usize).is_valid());
    let send = |len| ToBrowser::decode(&ToBrowser::MediaMse { page: 1, player: 2, op: op(len) }.encode());
    assert!(send(4096).is_ok() && send(MAX_MSE_SHARED + 1).is_err());
}

/// Un renderer hostil: texto y HTML que juntos pasan del tope, imagenes de tamano absurdo y trozos
/// demasiado grandes no se decodifican.
#[test]
fn hostile_clipboard_messages_are_rejected() {
    let write = |data: ClipboardData| ToBrowser::decode(&ToBrowser::ClipboardWrite { page: 1, doc: 2, command_id: 0, request: 1, data }.encode());
    let half = "a".repeat(limits::MAX_CLIPBOARD_TEXT / 2 + 1);
    assert!(write(ClipboardData { text: Some(half.clone()), ..Default::default() }).is_ok());
    assert!(write(ClipboardData { text: Some(half.clone()), html: Some(half), ..Default::default() }).is_err());
    let image = |width, height| write(ClipboardData { width, height, ..Default::default() });
    assert!(image(4096, 4096).is_ok());
    assert!(image(4097, 4096).is_err());
    assert!(image(limits::MAX_CLIPBOARD_SIDE + 1, 1).is_err());
    assert!(image(u32::MAX, u32::MAX).is_err());
    assert!(image(0, 10).is_err() && image(10, 0).is_err());
    let chunk = |n| ToBrowser::decode(&ToBrowser::ClipboardPixels { page: 1, data: Bytes(vec![0; n]) }.encode());
    assert!(chunk(limits::MAX_CLIPBOARD_CHUNK).is_ok());
    assert!(chunk(limits::MAX_CLIPBOARD_CHUNK + 1).is_err());
}

/// `Swap` y `Reveal`: un tipo de navegacion que existe y entradas dentro de sus topes.
#[test]
fn hostile_swap_messages_are_rejected() {
    let item = history_view().from.unwrap();
    let swap = |kind, to: Option<HistoryItem>| ToRenderer::decode(&ToRenderer::Swap { page: 1, kind, to: to.map(Box::new), transition: 0 }.encode());
    assert!(swap(3, Some(item.clone())).is_ok() && swap(0, None).is_ok());
    assert!(swap(4, None).is_err());
    let long = HistoryItem { url: "a".repeat(limits::MAX_URL + 1), ..item.clone() };
    let key = HistoryItem { key: "k".repeat(limits::MAX_HISTORY_KEY + 1), ..item.clone() };
    assert!(swap(0, Some(long.clone())).is_err() && swap(0, Some(key.clone())).is_err());
    let reveal = |entry, from: Option<HistoryItem>| {
        ToRenderer::decode(&ToRenderer::Reveal { page: 1, entry: Box::new(entry), from: from.map(Box::new), transition: 0 }.encode())
    };
    assert!(reveal(item.clone(), Some(item.clone())).is_ok());
    assert!(reveal(long, None).is_err() && reveal(item, Some(key)).is_err());
}

/// Los marcos de las ventanas ajenas: acotados en numero y en nombre.
#[test]
fn frame_trees_are_bounded() {
    let tree = |names: Vec<String>, kids: usize| ToRenderer::FrameTree {
        page: 1,
        doc: 1,
        self_index: 0,
        top: names.clone(),
        parent: names,
        children: (0..kids).map(|i| (i as u32, vec!["a".to_string()])).collect(),
        same_top: Some(1),
        same_parent: None,
        same_siblings: Vec::new(),
        same_children: (0..kids.min(1)).map(|i| (i as u32, 2)).collect(),
        same_grandchildren: Vec::new(),
        alive: vec![1, 2],
        elsewhere: Vec::new(),
        next_frame: 3,
    };
    let ok = tree(vec![String::new(), "uno".into()], 2);
    assert!(ok.validate().is_ok());
    assert_eq!(ToRenderer::decode(&ok.encode()).unwrap(), ok);
    assert!(tree(vec![String::new(); limits::MAX_FRAMES_PER_DOCUMENT + 1], 0).validate().is_err());
    assert!(tree(vec!["n".repeat(limits::MAX_FRAME_NAME + 1)], 0).validate().is_err());
    assert!(tree(Vec::new(), limits::MAX_FRAMES_PER_DOCUMENT + 1).validate().is_err());
    // No hay mas hermanos del mismo agente que marcos tiene el padre.
    let mut extra = tree(vec!["a".into()], 0);
    if let ToRenderer::FrameTree { same_siblings, .. } = &mut extra {
        *same_siblings = vec![(0, 2), (1, 3)];
    }
    assert!(extra.validate().is_err());
    let mut many = tree(Vec::new(), 0);
    if let ToRenderer::FrameTree { alive, .. } = &mut many {
        *alive = vec![1; limits::MAX_FRAMES_PER_TAB + 1];
    }
    assert!(many.validate().is_err());
}

/// La directiva `sandbox` de CSP: la primera de cada politica; las de varias se unen.
#[test]
fn csp_sandbox_policies_are_joined() {
    use crate::sandbox::{FORMS, ON, SCRIPTS, from_csp};
    assert_eq!(from_csp(["default-src 'self'", "script-src x; sandbox-x", "x sandbox"]), 0);
    assert_eq!(from_csp(["sandbox"]), ON);
    assert_eq!(from_csp([" SandBox\tallow-scripts ;default-src x"]), ON | SCRIPTS);
    assert_eq!(from_csp(["sandbox allow-scripts; sandbox allow-forms"]), ON | SCRIPTS);
    assert_eq!(from_csp(["sandbox allow-scripts allow-forms", "sandbox allow-scripts allow-modals"]), ON | SCRIPTS);
    assert_eq!(from_csp(["img-src *, sandbox allow-forms"]), ON | FORMS);
}

/// Lo mas largo que da el sistema cabe entero; lo que no cabria, o un cursor en medio de un
/// caracter, se ajusta en vez de llegar al renderer, que se cerraria.
#[test]
fn an_input_text_always_fits() {
    let valid = |event: &InputEvent| ToRenderer::Input { page: 1, doc: 1, event: event.clone() }.validate();
    let whole = "\u{4E2D}".repeat(8192);
    let mut e = InputEvent::ImeCommit { text: whole.clone() };
    e.fit();
    assert_eq!((valid(&e), e), (Ok(()), InputEvent::ImeCommit { text: whole }));
    let mut e = InputEvent::ImePreedit { text: "\u{4E2D}".repeat(limits::MAX_INPUT_TEXT), cursor: Some(4) };
    assert!(valid(&e).is_err());
    e.fit();
    let InputEvent::ImePreedit { text, cursor } = &e else { unreachable!() };
    assert_eq!((valid(&e), text.len(), *cursor), (Ok(()), limits::MAX_INPUT_TEXT / 3 * 3, Some(3)));
}

/// Un rectangulo descomunal no pasa en ningun sentido, ni suelto ni dentro de `Place`.
#[test]
fn frame_places_out_of_range_are_refused() {
    let huge = Some(Rect::new(0, 0, i32::MAX, 1));
    let far = Some(Rect::new(i32::MIN, 0, 1, 1));
    for bad in [huge, far] {
        for place in [Place { shown: bad, ..Place::default() }, Place { clip: bad, ..Place::default() }, Place { root: bad, ..Place::default() }] {
            assert!(ToRenderer::decode(&ToRenderer::Sight { page: 1, given: None, place: Some(place) }.encode()).is_err(), "{place:?}");
            let up = ToBrowser::FrameSight { page: 1, doc: 2, frame: 3, given: None, place: Some(place) };
            assert!(ToBrowser::decode(&up.encode()).is_err(), "{place:?}");
        }
    }
}

/// El texto bajo el raton viene de una pagina: con tope.
#[test]
fn a_tooltip_longer_than_its_limit_is_refused() {
    let m = |n: usize| ToBrowser::HoverTitle { page: 1, doc: 1, text: Some("a".repeat(n)) }.encode();
    assert!(ToBrowser::decode(&m(limits::MAX_TOOLTIP)).is_ok());
    assert!(ToBrowser::decode(&m(limits::MAX_TOOLTIP + 1)).is_err());
}

/// La ventana flotante de documento es siempre en blanco, sin nombre, con quien la abrio y tras un
/// gesto: un renderer no la pide de otra forma.
#[test]
fn a_document_window_request_is_blank() {
    use crate::types::{PopupFeatures, ReferrerPolicy, WindowOp};
    let features = |picture| Some(PopupFeatures { width: Some(1), height: Some(1), left: None, top: None, picture });
    let open = |url: &str, name: &str, noopener, user_gesture, picture| {
        let op = WindowOp::Open {
            key: 1,
            url: url.into(),
            name: name.into(),
            features: features(picture),
            noopener,
            referrer_policy: ReferrerPolicy::Default,
            user_gesture,
        };
        ToBrowser::Window { page: 1, doc: 2, op }
    };
    let good = open("", "", false, true, Some(true));
    assert!(good.validate().is_ok());
    assert_eq!(ToBrowser::decode(&good.encode()).unwrap(), good);
    assert!(open("https://a.invalid/", "", false, true, Some(false)).validate().is_err());
    assert!(open("", "n", false, true, Some(false)).validate().is_err());
    assert!(open("", "", true, true, Some(false)).validate().is_err());
    assert!(open("", "", false, false, Some(false)).validate().is_err());
    // Las demas emergentes, como estaban.
    assert!(open("https://a.invalid/", "n", true, false, None).validate().is_ok());
}

/// El listado de `FileSystemObserver` pasa las mismas comprobaciones de ruta que `List`.
#[test]
fn a_survey_of_an_impossible_path_is_rejected() {
    let survey = |path: Vec<String>| ToBrowser::FsCall { page: 1, doc: 2, request: 3, call: crate::types::FsCall::Survey { root: 4, path } };
    let good = survey(vec!["a".into()]);
    assert!(good.validate().is_ok());
    assert_eq!(ToBrowser::decode(&good.encode()).unwrap(), good);
    assert!(survey(vec!["a".into(); crate::limits::MAX_FS_DEPTH + 1]).validate().is_err());
    assert!(survey(vec!["a".repeat(crate::limits::MAX_FILE_NAME + 1)]).validate().is_err());
}
