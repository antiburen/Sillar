use super::*;
use sillar_protocol::{NetErrorCode, ResponseHead, ResponseKind};
use std::sync::mpsc;

fn head() -> ResponseHead {
    ResponseHead {
        url: "http://127.0.0.1/".into(),
        status: 200,
        status_text: "OK".into(),
        content_type: "text/plain".into(),
        headers: Vec::new(),
        kind: ResponseKind::Basic,
        redirected: false,
    }
}

fn ask(page: PageId, doc: DocumentId, n: u32, limit: Duration) -> Ask {
    let request = WAITED | n;
    Ask { at: (page, doc), request, message: ToBrowser::CancelFetch { page, request: n }, upload: None, limit, max: 16 }
}

/// Lanza una espera en su hilo; devuelve lo que manda y lo que acaba contestando.
fn start(waits: &Arc<Waits>, ask: Ask) -> (mpsc::Receiver<ToBrowser>, std::thread::JoinHandle<Answer>) {
    let (tx, rx) = mpsc::channel();
    let w = waits.clone();
    let t = std::thread::spawn(move || w.wait(ask, |m| tx.send(m).is_ok()));
    (rx, t)
}

const LONG: Duration = Duration::from_secs(60);

fn reply(waits: &Waits, page: PageId, n: u32, body: &[u8]) {
    let request = WAITED | n;
    assert!(waits.deliver(ToRenderer::NetResponse { page, request, head: head(), timing: Box::default() }).is_none());
    assert!(waits.deliver(ToRenderer::NetData { page, request, data: Bytes(body.to_vec()) }).is_none());
    assert!(waits.deliver(ToRenderer::NetEnd { page, request, error: None, body: None }).is_none());
}

#[test]
fn two_waits_at_once_get_their_own_answer_and_the_rest_goes_on() {
    let waits = Arc::new(Waits::default());
    let (a_sent, a) = start(&waits, ask(1, 1, 1, LONG));
    let (b_sent, b) = start(&waits, ask(2, 2, 2, LONG));
    a_sent.recv().expect("la primera salio");
    b_sent.recv().expect("la segunda salio");
    // Lo de una peticion que no se espera, y cualquier otro mensaje, pasan.
    assert!(waits.deliver(ToRenderer::NetEnd { page: 1, request: 1, error: None, body: None }).is_some());
    assert!(waits.deliver(ToRenderer::Ping { seq: 3 }).is_some());
    // Con el numero de una pero la pagina de otra, no le llega a ninguna.
    assert!(waits.deliver(ToRenderer::NetEnd { page: 2, request: WAITED | 1, error: None, body: None }).is_none());
    reply(&waits, 2, 2, b"dos");
    reply(&waits, 1, 1, b"uno");
    let (a, b) = (a.join().unwrap(), b.join().unwrap());
    assert!(a.ok && b.ok);
    assert_eq!((a.body.as_slice(), b.body.as_slice()), (&b"uno"[..], &b"dos"[..]));
    assert_eq!(waits.pending(), 0);
}

#[test]
fn an_expired_wait_cancels_its_request_and_what_comes_later_is_dropped() {
    let waits = Arc::new(Waits::default());
    let (sent, t) = start(&waits, ask(1, 1, 7, Duration::from_millis(20)));
    let got = t.join().unwrap();
    assert!(got.timed_out && !got.ok);
    let all: Vec<ToBrowser> = sent.iter().collect();
    assert!(matches!(all.as_slice(), [_, ToBrowser::CancelFetch { page: 1, request }] if *request == WAITED | 7), "{all:?}");
    // La respuesta tardia no entra en ninguna parte ni llega al motor.
    reply(&waits, 1, 7, b"tarde");
    assert_eq!(waits.pending(), 0);
    // Y no se la queda la espera siguiente.
    let (sent, t) = start(&waits, ask(1, 1, 8, LONG));
    sent.recv().expect("salio");
    reply(&waits, 1, 7, b"tarde");
    reply(&waits, 1, 8, b"ocho");
    assert_eq!(t.join().unwrap().body, b"ocho");
}

#[test]
fn a_body_over_the_limit_is_cancelled_and_not_kept() {
    let waits = Arc::new(Waits::default());
    let (sent, t) = start(&waits, ask(1, 1, 1, LONG));
    sent.recv().expect("salio");
    let request = WAITED | 1;
    assert!(waits.deliver(ToRenderer::NetData { page: 1, request, data: Bytes(vec![0; 10]) }).is_none());
    assert!(waits.deliver(ToRenderer::NetData { page: 1, request, data: Bytes(vec![0; 10]) }).is_none());
    let got = t.join().unwrap();
    assert!(!got.ok && !got.timed_out && got.body.is_empty());
    assert!(matches!(sent.recv(), Ok(ToBrowser::CancelFetch { .. })));
}

#[test]
fn a_page_that_leaves_stops_waiting_and_its_old_document_does_not_wait_again() {
    let waits = Arc::new(Waits::default());
    let response = ResponseHead { url: "about:blank".into(), ..head() };
    let load = ToRenderer::LoadDocument { page: 1, doc: 9, response, secure_context: false };
    for (m, cancels) in
        [(ToRenderer::Stop { page: 1 }, true), (ToRenderer::Freeze { page: 1 }, true), (load, false), (ToRenderer::ClosePage { page: 1 }, false)]
    {
        let (sent, t) = start(&waits, ask(1, 9, 1, LONG));
        sent.recv().expect("salio");
        assert!(waits.deliver(m.clone()).is_some(), "el motor tambien lo recibe");
        let got = t.join().unwrap();
        assert!(!got.ok && !got.timed_out, "{m:?}");
        assert_eq!(sent.try_iter().any(|m| matches!(m, ToBrowser::CancelFetch { .. })), cancels, "{m:?}");
    }
    // Cerrada: ni se manda.
    let (sent, t) = start(&waits, ask(1, 9, 2, LONG));
    assert!(!t.join().unwrap().ok);
    assert_eq!(sent.iter().count(), 0);
}

#[test]
fn a_failed_request_and_a_cut_channel_end_the_wait() {
    let waits = Arc::new(Waits::default());
    let (sent, t) = start(&waits, ask(1, 1, 1, LONG));
    sent.recv().expect("salio");
    let request = WAITED | 1;
    assert!(waits.deliver(ToRenderer::NetBlocked { page: 1, request, blocked: "http://otro".into(), requested: "http://pedida/".into() }).is_none());
    assert!(waits.deliver(ToRenderer::NetEnd { page: 1, request, error: Some(NetErrorCode::Blocked), body: None }).is_none());
    let got = t.join().unwrap();
    assert!(!got.ok);
    assert_eq!(got.blocked.as_deref(), Some("http://otro"));
    let (sent, t) = start(&waits, ask(1, 1, 2, LONG));
    sent.recv().expect("salio");
    waits.close();
    assert!(!t.join().unwrap().ok);
    assert!(!waits.wait(ask(1, 1, 3, LONG), |_| panic!("con el canal cortado no sale nada")).ok);
}

#[test]
fn a_large_body_goes_out_as_the_browser_admits_it() {
    let waits = Arc::new(Waits::default());
    let body: Arc<[u8]> = (0..10u8).collect::<Vec<_>>().into();
    let (sent, t) = start(&waits, Ask { upload: Some(body), ..ask(1, 1, 1, LONG) });
    sent.recv().expect("salio");
    let request = WAITED | 1;
    let mut got = Vec::new();
    for credit in [4, 6] {
        assert!(waits.deliver(ToRenderer::UploadCredit { page: 1, request, bytes: credit }).is_none());
        match sent.recv() {
            Ok(ToBrowser::UploadChunk { offset, data, .. }) => {
                assert_eq!(offset, got.len() as u64);
                got.extend(data.0);
            }
            other => panic!("{other:?}"),
        }
    }
    assert_eq!(got, (0..10u8).collect::<Vec<_>>());
    reply(&waits, 1, 1, b"ok");
    assert!(t.join().unwrap().ok);
}
