use super::*;
use rsm_protocol::Bytes;
use rsm_protocol::media::MAX_MEDIA_CHUNK;
use std::collections::HashSet;
use std::sync::mpsc;

// ---- H.264 escrito a mano ----
//
// Imagenes enteras de macrobloques I_PCM (muestras sin comprimir) de un solo tono, con el orden de
// presentacion que se pida (POC de tipo 0) y sin `bitstream_restriction`: asi se ve que sale cada
// una, en su sitio, con una piramide de B o sin ella.

#[derive(Default)]
struct Bits {
    out: Vec<u8>,
    used: u32,
}

impl Bits {
    fn u(&mut self, n: u32, v: u32) {
        for i in (0..n).rev() {
            if self.used == 0 {
                self.out.push(0);
            }
            if let Some(last) = self.out.last_mut() {
                *last |= (((v >> i) & 1) as u8) << (7 - self.used);
            }
            self.used = (self.used + 1) % 8;
        }
    }
    fn ue(&mut self, v: u32) {
        let n = 32 - (v + 1).leading_zeros();
        self.u(n - 1, 0);
        self.u(n, v + 1);
    }
    fn align(&mut self) {
        self.used = 0;
    }
    fn end(mut self) -> Vec<u8> {
        self.u(1, 1);
        self.out
    }
}

fn nal(header: u8, rbsp: Vec<u8>) -> Vec<u8> {
    let mut out = vec![header];
    let mut zeros = 0;
    for b in rbsp {
        if zeros >= 2 && b <= 3 {
            out.push(3);
            zeros = 0;
        }
        zeros = if b == 0 { zeros + 1 } else { 0 };
        out.push(b);
    }
    out
}

fn sps(mb_width: u32, mb_height: u32) -> Vec<u8> {
    sps_of(mb_width, mb_height, 0)
}

/// `order_type`: 0, el orden de presentacion va en cada rodaja; 2, es el de decodificacion.
fn sps_of(mb_width: u32, mb_height: u32, order_type: u32) -> Vec<u8> {
    let mut b = Bits::default();
    b.u(8, 77); // Main
    b.u(8, 0);
    b.u(8, 30);
    b.ue(0); // sps
    b.ue(0); // log2 de frame_num
    b.ue(order_type);
    if order_type == 0 {
        b.ue(4); // log2 de POC
    }
    b.ue(1); // imagenes de referencia
    b.u(1, 0);
    b.ue(mb_width - 1);
    b.ue(mb_height - 1);
    b.u(4, 0b1100); // solo fotogramas, direct 8x8, sin recorte, sin VUI
    nal(0x67, b.end())
}

fn pps() -> Vec<u8> {
    let mut b = Bits::default();
    b.ue(0);
    b.ue(0);
    b.u(2, 0);
    for v in [0, 0, 0] {
        b.ue(v);
    }
    b.u(3, 0);
    for v in [0, 0, 0] {
        b.ue(v); // qp, qs y desplazamiento de croma: cero se escribe igual con signo
    }
    b.u(3, 0b100); // con control del filtro
    nal(0x68, b.end())
}

fn slice(idr: bool, frame_num: u32, poc: Option<u32>, macroblocks: u32, luma: u8) -> Vec<u8> {
    let mut b = Bits::default();
    b.ue(0);
    b.ue(7); // I
    b.ue(0);
    b.u(4, frame_num % 16);
    if idr {
        b.ue(0);
    }
    if let Some(poc) = poc {
        b.u(8, poc % 256);
    }
    b.u(if idr { 2 } else { 1 }, 0); // marcado de referencias
    b.ue(0); // qp
    b.ue(1); // sin filtro
    for _ in 0..macroblocks {
        b.ue(25); // I_PCM
        b.align();
        b.out.extend(std::iter::repeat_n(luma, 256));
        b.out.extend(std::iter::repeat_n(128, 128));
    }
    nal(if idr { 0x65 } else { 0x41 }, b.end())
}

/// El tono de la imagen que se presenta en el puesto `n`.
fn tone(n: u32) -> u8 {
    (32 + 18 * n) as u8
}

/// Las rodajas de las imagenes en orden de decodificacion; `order`: el puesto en que se presenta
/// cada una. La primera es IDR.
fn pictures(mb_width: u32, mb_height: u32, order: &[u32]) -> Vec<Vec<u8>> {
    order.iter().enumerate().map(|(i, &at)| slice(i == 0, i as u32, Some(2 * at), mb_width * mb_height, tone(at))).collect()
}

fn annexb(nals: &[&[u8]]) -> Vec<u8> {
    nals.iter().flat_map(|n| [&[0, 0, 0, 1][..], n].concat()).collect()
}

/// Los trozos Annex B de un flujo: el primero con sus conjuntos de parametros.
fn chunks(mb_width: u32, mb_height: u32, order: &[u32]) -> Vec<(bool, Vec<u8>)> {
    let (s, p) = (sps(mb_width, mb_height), pps());
    let slices = pictures(mb_width, mb_height, order);
    slices.iter().enumerate().map(|(i, x)| if i == 0 { (true, annexb(&[&s, &p, x])) } else { (false, annexb(&[x])) }).collect()
}

fn avcc(mb_width: u32, mb_height: u32) -> Vec<u8> {
    let (s, p) = (sps(mb_width, mb_height), pps());
    let mut v = vec![1, 77, 0, 30, 0xff, 0xe1];
    v.extend((s.len() as u16).to_be_bytes());
    v.extend(&s);
    v.push(1);
    v.extend((p.len() as u16).to_be_bytes());
    v.extend(&p);
    v
}

fn with_length(x: &[u8]) -> Vec<u8> {
    [&(x.len() as u32).to_be_bytes()[..], x].concat()
}

// ---- El navegador de la prueba ----

#[derive(Debug, Clone, Copy, PartialEq)]
struct Shown {
    number: u32,
    generation: u32,
    memory: u32,
    slot: u32,
    size: (u32, u32),
    visible: (u32, u32),
    luma: u8,
}

struct Browser {
    codecs: Codecs,
    from: mpsc::Receiver<FromMedia>,
    /// Las memorias de cada (decodificador, numero): region, ancho y alto.
    memories: HashMap<(u32, u32), (Arc<Shm>, u32, u32)>,
    /// La memoria del ultimo fotograma de cada decodificador.
    used: HashMap<u32, u32>,
    /// Lo pedido: (decodificador, huecos, ancho, alto).
    needs: Vec<(u32, u32, u32, u32)>,
    taken: Vec<(u32, u32)>,
}

impl Browser {
    fn new(idle: Duration) -> Browser {
        let (mine, theirs) = Channel::pair().unwrap();
        let (tx, from) = mpsc::channel();
        std::thread::spawn(move || {
            while let Ok(b) = theirs.recv() {
                let _ = tx.send(FromMedia::decode(&b).expect("mensaje valido"));
            }
        });
        let mut codecs = Codecs::new(Arc::new(mine), Watch::default());
        codecs.idle = idle;
        Browser { codecs, from, memories: HashMap::new(), used: HashMap::new(), needs: Vec::new(), taken: Vec::new() }
    }

    fn open(&mut self, decoder: u32, size: (u32, u32), config: Vec<u8>) {
        self.codecs.message(ToMedia::CodecOpen { decoder, codec: VIDEO_CODEC_H264, width: size.0, height: size.1, config: Bytes(config) });
    }

    fn chunk(&mut self, decoder: u32, number: u32, key: bool, data: &[u8]) {
        let total = data.len() as u32;
        let mut parts: Vec<&[u8]> = data.chunks(MAX_MEDIA_CHUNK).collect();
        if parts.is_empty() {
            parts.push(&[]);
        }
        let mut offset = 0;
        for part in parts {
            self.codecs.message(ToMedia::CodecChunk { decoder, number, offset, total, key, data: Bytes(part.to_vec()) });
            offset += part.len() as u32;
        }
    }

    /// Los trozos, numerados desde `first`, y un vaciado.
    fn send(&mut self, decoder: u32, first: u32, chunks: &[(bool, Vec<u8>)]) {
        for (i, (key, data)) in chunks.iter().enumerate() {
            self.chunk(decoder, first + i as u32, *key, data);
        }
        self.codecs.message(ToMedia::CodecFlush { decoder });
    }

    fn free(&mut self, decoder: u32, f: &Shown) {
        self.codecs.message(ToMedia::CodecFree { decoder, memory: f.memory, slot: f.slot });
    }

    /// El siguiente mensaje que no sea de memoria ni de trozos admitidos: la memoria se concede.
    fn next(&mut self) -> (u32, Result<Shown, FromMedia>) {
        loop {
            // El tope solo corta un cuelgue.
            let m = self.from.recv_timeout(Duration::from_secs(60)).expect("el proceso de medios no contesta");
            match m {
                FromMedia::CodecNeeds { decoder, memory, slots, width, height } => {
                    self.needs.push((decoder, slots, width, height));
                    let shm = Arc::new(Shm(SharedMemory::create(slots as usize * codec_slot_len(width, height)).unwrap()));
                    self.codecs.memory(decoder, memory, shm.clone(), slots, (width, height));
                    self.memories.insert((decoder, memory), (shm, width, height));
                }
                FromMedia::CodecTaken { decoder, number, .. } => self.taken.push((decoder, number)),
                FromMedia::CodecFrame { decoder, generation, number, memory, slot, width, height, crop_x, crop_y, visible_width, visible_height, .. } => {
                    // Mientras llega una nueva puede seguir en la anterior; despues, ya no vuelve.
                    let before = self.used.insert(decoder, memory).unwrap_or(0);
                    assert!(memory >= before, "vuelve a la memoria {memory} tras la {before}");
                    let (shm, w, h) = &self.memories[&(decoder, memory)];
                    let mut luma = [0];
                    let at = slot as usize * codec_slot_len(*w, *h) + (crop_y * width + crop_x) as usize;
                    assert!(shm.read(at, &mut luma));
                    let shown = Shown { number, generation, memory, slot, size: (width, height), visible: (visible_width, visible_height), luma: luma[0] };
                    return (decoder, Ok(shown));
                }
                FromMedia::CodecFlushed { decoder, .. } | FromMedia::CodecError { decoder, .. } | FromMedia::CodecReleased { decoder } => {
                    return (decoder, Err(m));
                }
                other => panic!("{other:?}"),
            }
        }
    }

    /// Los fotogramas de `decoder`, copiados y liberados uno a uno, hasta otra cosa.
    fn until_other(&mut self, decoder: u32) -> (Vec<Shown>, FromMedia) {
        let mut out = Vec::new();
        loop {
            let (of, m) = self.next();
            assert_eq!(of, decoder);
            match m {
                Ok(f) => {
                    self.free(decoder, &f);
                    out.push(f);
                }
                Err(other) => return (out, other),
            }
        }
    }

    fn flushed(&mut self, decoder: u32) -> Vec<Shown> {
        let (frames, end) = self.until_other(decoder);
        assert!(matches!(end, FromMedia::CodecFlushed { .. }), "{end:?} tras {frames:?}");
        frames
    }

    fn error(&mut self, decoder: u32) -> u8 {
        match self.until_other(decoder).1 {
            FromMedia::CodecError { kind, .. } => kind,
            other => panic!("{other:?}"),
        }
    }
}

fn seen(frames: &[Shown]) -> Vec<(u32, u8)> {
    frames.iter().map(|f| (f.number, f.luma)).collect()
}

/// En el orden de presentacion y cada uno con el numero de su trozo, con una piramide de B y sin
/// que el flujo diga cuanto puede reordenar. El tamano es el del flujo aunque no se anunciara.
#[test]
fn pictures_come_in_presentation_order_with_the_number_of_their_chunk() {
    let mut b = Browser::new(IDLE);
    b.open(1, (0, 0), Vec::new());
    b.send(1, 100, &chunks(4, 4, &[0, 4, 2, 1, 3, 8, 6, 5, 7]));
    let frames = b.flushed(1);
    // El trozo de la imagen que se presenta en cada puesto.
    let want: Vec<(u32, u8)> = [0, 3, 2, 4, 1, 7, 6, 8, 5].iter().enumerate().map(|(at, &i)| (100 + i, tone(at as u32))).collect();
    assert_eq!(seen(&frames), want);
    assert!(frames.iter().all(|f| (f.size, f.visible) == ((64, 64), (64, 64))), "{frames:?}");
    assert_eq!(b.taken, (100..109).map(|n| (1, n)).collect::<Vec<_>>());
    assert_eq!(b.needs[0], (1, MIN_CODEC_SLOTS, 64, 64), "empieza con los menos");
}

/// Con `avcC` (longitudes delante de cada NAL y los conjuntos aparte), con un tamano anunciado que
/// no es el del flujo, y otra vez despues de vaciar.
#[test]
fn avcc_decodes_and_decodes_again_after_a_flush() {
    let mut b = Browser::new(IDLE);
    b.open(1, (321, 241), avcc(4, 4));
    let part: Vec<(bool, Vec<u8>)> = pictures(4, 4, &[0, 1, 2]).iter().enumerate().map(|(i, x)| (i == 0, with_length(x))).collect();
    b.send(1, 0, &part);
    assert_eq!(seen(&b.flushed(1)), [(0, tone(0)), (1, tone(1)), (2, tone(2))]);
    b.send(1, 7, &part);
    assert_eq!(seen(&b.flushed(1)), [(7, tone(0)), (8, tone(1)), (9, tone(2))]);
}

/// Quien no libera huecos se para a si mismo: no escribe en uno ocupado, pide mas una sola vez y
/// los demas decodificadores siguen; al liberar uno, sale el siguiente en ese hueco.
#[test]
fn a_decoder_without_free_slots_only_stops_itself() {
    let mut b = Browser::new(IDLE);
    b.open(1, (0, 0), Vec::new());
    let order: Vec<u32> = (0..12).collect();
    b.send(1, 0, &chunks(4, 4, &order));
    // Dos en la primera memoria y cuatro en la segunda.
    let held: Vec<Shown> = (0..6).map(|_| b.next().1.expect("un fotograma")).collect();
    let places: Vec<(u32, u32)> = held.iter().map(|f| (f.memory, f.slot)).collect();
    assert_eq!(places, [(1, 0), (1, 1), (2, 0), (2, 1), (2, 2), (2, 3)]);
    // Otro, con este parado, hace todo lo suyo.
    b.open(2, (0, 0), Vec::new());
    b.send(2, 0, &chunks(4, 4, &[0, 1, 2, 3, 4]));
    assert_eq!(b.flushed(2).len(), 5);
    assert_eq!(b.needs.iter().filter(|n| n.0 == 1).map(|n| n.1).collect::<Vec<_>>(), [MIN_CODEC_SLOTS, MAX_CODEC_SLOTS]);
    // Uno de la primera memoria ya no cuenta; uno de la segunda deja sitio para uno.
    b.free(1, &held[0]);
    b.free(1, &held[4]);
    let next = b.next().1.expect("el septimo");
    assert_eq!((next.memory, next.slot, next.number), (2, 2, 6));
    for f in [&held[2], &held[3], &held[5], &next] {
        b.free(1, f);
    }
    assert_eq!(b.flushed(1).iter().map(|f| f.number).collect::<Vec<_>>(), (7..12).collect::<Vec<_>>());
}

/// Con baja latencia, un flujo que no reordena da cada imagen sin esperar a las siguientes ni a
/// que se vacie (sin ella, Media Foundation retiene una quincena).
#[test]
fn a_stream_that_does_not_reorder_gives_each_picture_at_once() {
    let mut b = Browser::new(IDLE);
    b.open(1, (0, 0), Vec::new());
    let (s, p) = (sps_of(4, 4, 2), pps());
    for i in 0..3 {
        let x = slice(i == 0, i, None, 16, tone(i));
        let data = if i == 0 { annexb(&[&s, &p, &x]) } else { annexb(&[&x]) };
        b.chunk(1, i, i == 0, &data);
        let f = b.next().1.expect("sale sin vaciar");
        assert_eq!((f.number, f.luma), (i, tone(i)));
        b.free(1, &f);
    }
}

/// Una memoria que no se pidio (o que llega tarde) no se usa.
#[test]
fn memory_nobody_asked_for_is_not_used() {
    let mut b = Browser::new(IDLE);
    b.open(1, (0, 0), Vec::new());
    let stray = Arc::new(Shm(SharedMemory::create(2 * codec_slot_len(64, 64)).unwrap()));
    b.codecs.memory(1, 99, stray, MIN_CODEC_SLOTS, (64, 64));
    b.send(1, 0, &chunks(4, 4, &[0]));
    // La prueba falla si el fotograma dice estar en una memoria que no le dieron.
    assert_eq!(seen(&b.flushed(1)), [(0, tone(0))]);
    assert_eq!(b.needs.len(), 1);
}

/// `reset` tira lo pendiente, tambien con los huecos llenos; lo que sale despues lleva su
/// generacion.
#[test]
fn reset_drops_what_was_pending() {
    let mut b = Browser::new(IDLE);
    b.open(1, (0, 0), Vec::new());
    let order: Vec<u32> = (0..12).collect();
    b.send(1, 0, &chunks(4, 4, &order));
    let held: Vec<Shown> = (0..6).map(|_| b.next().1.expect("un fotograma")).collect();
    b.codecs.message(ToMedia::CodecReset { decoder: 1, generation: 1 });
    for f in &held {
        b.free(1, f);
    }
    b.send(1, 50, &chunks(4, 4, &[0]));
    let frames = b.flushed(1);
    assert_eq!(seen(&frames), [(50, tone(0))]);
    assert_eq!(frames[0].generation, 1);
}

/// Una imagen mayor pide memoria nueva; una menor cabe en la que hay.
#[test]
fn only_a_bigger_picture_asks_for_new_memory() {
    let mut b = Browser::new(IDLE);
    b.open(1, (0, 0), Vec::new());
    let mut all = chunks(4, 4, &[0]);
    all.extend(chunks(8, 6, &[0]));
    all.extend(chunks(4, 4, &[0]));
    b.send(1, 0, &all);
    let frames = b.flushed(1);
    assert_eq!(seen(&frames), [(0, tone(0)), (1, tone(0)), (2, tone(0))]);
    assert_eq!(frames.iter().map(|f| f.size).collect::<Vec<_>>(), [(64, 64), (128, 96), (64, 64)]);
    let sizes: Vec<(u32, u32)> = b.needs.iter().filter(|n| n.1 == MIN_CODEC_SLOTS).map(|n| (n.2, n.3)).collect();
    assert_eq!(sizes, [(64, 64), (128, 96)]);
}

/// Sin trozos un rato y con todo copiado, suelta los huecos; el siguiente los vuelve a pedir.
#[test]
fn an_idle_decoder_releases_its_slots() {
    let mut b = Browser::new(Duration::from_millis(20));
    b.open(1, (0, 0), Vec::new());
    for round in 0..2 {
        b.send(1, round, &chunks(4, 4, &[0]));
        // Se espera a las dos cosas: con el equipo cargado, el aviso de soltar puede adelantarse.
        let (mut frames, mut released, mut flushed) = (0, false, false);
        while !(released && flushed) {
            let (got, m) = b.until_other(1);
            frames += got.len();
            released |= matches!(m, FromMedia::CodecReleased { .. }) && frames == 1;
            flushed |= matches!(m, FromMedia::CodecFlushed { .. });
        }
        assert_eq!(b.needs.len() as u32, round + 1);
    }
}

/// Lo que no se entiende cierra ese decodificador con su motivo.
#[test]
fn bad_input_ends_the_decoder_with_its_reason() {
    let mut b = Browser::new(IDLE);
    // `avcC` recortado, de otra version o sin conjuntos.
    let configs = [avcc(4, 4)[..9].to_vec(), vec![0, 77, 0, 30, 0xff, 0xe1, 0], vec![1, 77, 0, 30, 0xff, 0xe0, 0]];
    for (i, config) in configs.into_iter().enumerate() {
        b.open(i as u32, (0, 0), config);
        assert_eq!(b.error(i as u32), UNSUPPORTED, "{i}");
    }
    // Longitudes que no cuadran.
    b.open(10, (0, 0), avcc(4, 4));
    b.chunk(10, 0, true, &[0, 0, 4, 0, 0x65]);
    assert_eq!(b.error(10), BROKEN);
    // Un trozo vacio.
    b.open(11, (0, 0), Vec::new());
    b.chunk(11, 0, true, &[]);
    assert_eq!(b.error(11), BROKEN);
    // Una parte fuera de sitio.
    b.open(12, (0, 0), Vec::new());
    b.codecs.message(ToMedia::CodecChunk { decoder: 12, number: 0, offset: 1, total: 3, key: true, data: Bytes(vec![1]) });
    assert_eq!(b.error(12), BROKEN);
    // Tras el error, lo que siga llegando se ignora y los demas van bien.
    b.chunk(12, 1, true, &[1]);
    b.open(13, (0, 0), Vec::new());
    b.send(13, 0, &chunks(4, 4, &[0]));
    assert_eq!(b.flushed(13).len(), 1);
}

/// Un SPS que anuncia un tamano enorme no consigue memoria.
#[test]
fn a_huge_picture_gets_no_memory() {
    let mut b = Browser::new(IDLE);
    b.open(1, (0, 0), Vec::new());
    let data = annexb(&[&sps(1000, 1000), &pps(), &slice(true, 0, Some(0), 4, 90)]);
    b.send(1, 0, &[(true, data)]);
    let (frames, end) = b.until_other(1);
    assert!(frames.is_empty() && b.needs.is_empty(), "{frames:?} {:?}", b.needs);
    assert!(matches!(end, FromMedia::CodecFlushed { .. } | FromMedia::CodecError { .. }), "{end:?}");
}

/// El tope de decodificadores por proceso.
#[test]
fn too_many_decoders_are_refused() {
    let mut b = Browser::new(IDLE);
    for id in 0..=MAX_CODECS as u32 {
        b.open(id, (64, 64), Vec::new());
    }
    let (of, m) = b.next();
    assert_eq!((of, m), (MAX_CODECS as u32, Err(FromMedia::CodecError { decoder: MAX_CODECS as u32, kind: RESOURCES })));
}

/// El vigilante avisa de un paso que no avanza, una vez; esperar trozos o huecos no es atascarse.
#[test]
fn a_stuck_step_is_reported_once() {
    let (mine, theirs) = Channel::pair().unwrap();
    let watch = Watch::default();
    let (stuck, waiting, busy) = (Arc::new(AtomicU32::new(3)), Arc::new(AtomicU32::new(0)), Arc::new(AtomicU32::new(1)));
    for (decoder, pulse) in [(1, &stuck), (2, &waiting), (3, &busy)] {
        watch.0.lock().unwrap().push(Watched { decoder, pulse: Arc::downgrade(pulse), step: 0, seconds: 0 });
    }
    for second in 0..3 * STUCK_SECONDS {
        busy.store(second + 1, Ordering::Relaxed);
        watch.tick(&mine);
    }
    drop(mine);
    let told: Vec<FromMedia> = std::iter::from_fn(|| theirs.recv().ok()).map(|b| FromMedia::decode(&b).unwrap()).collect();
    assert_eq!(told, [FromMedia::CodecError { decoder: 1, kind: RESOURCES }]);
}

/// Vacia `decoder` y espera su respuesta, copiando lo que de: `false` si ya habia fallado.
fn drained(b: &mut Browser, decoder: u32, failed: &mut HashSet<u32>, frames: &mut u32) -> bool {
    if failed.contains(&decoder) || !b.codecs.map.contains_key(&decoder) {
        return false;
    }
    b.codecs.message(ToMedia::CodecFlush { decoder });
    loop {
        match b.next() {
            (of, Ok(f)) => {
                *frames += 1;
                b.free(of, &f);
            }
            (of, Err(FromMedia::CodecError { .. })) => {
                failed.insert(of);
                if of == decoder {
                    return false;
                }
            }
            (of, Err(FromMedia::CodecFlushed { .. })) if of == decoder => return true,
            _ => {}
        }
    }
}

/// Mensajes al azar (deterministas) y flujos estropeados contra decodificadores de verdad: ningun
/// hilo se cae ni se queda sin contestar. Cada uno que sigue abierto acaba un vaciado o dice su
/// error.
#[test]
fn mutated_messages_and_streams_leave_every_decoder_answering() {
    let mut seed = 0x9E37_79B9_7F4A_7C15u64;
    let mut next = move || {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        (seed >> 16) as u32
    };
    let mut b = Browser::new(IDLE);
    // Los mismos trozos en sus dos formas.
    let good = chunks(4, 4, &[0, 2, 1, 3]);
    let prefixed: Vec<(bool, Vec<u8>)> = pictures(4, 4, &[0, 2, 1, 3]).iter().enumerate().map(|(i, x)| (i == 0, with_length(x))).collect();
    let (mut failed, mut frames, mut opened) = (HashSet::new(), 0, 0);
    let mut with_avcc = HashSet::new();
    for round in 0..3000 {
        let id = opened - (next() % 3).min(opened);
        // Uno que fallo o se cerro se cambia por otro.
        let choice = if failed.contains(&id) || !b.codecs.map.contains_key(&id) { 0 } else { 1 + next() % 40 };
        let form = if with_avcc.contains(&id) { &prefixed } else { &good };
        match choice {
            0 => {
                opened += 1;
                let mut config = Vec::new();
                if next() % 4 == 0 {
                    config = avcc(4, 4);
                    with_avcc.insert(opened);
                    if next() % 4 == 0 {
                        let at = next() as usize % config.len();
                        config[at] = next() as u8;
                    }
                }
                let first = if config.is_empty() { &good[0].1 } else { &prefixed[0].1 };
                b.open(opened, (next() % 3 * 64, next() % 3 * 64), config);
                b.chunk(opened, 0, true, first);
            }
            1..=28 => {
                let (key, mut data) = form[next() as usize % form.len()].clone();
                if next() % 3 == 0 {
                    // Sobre todo en las cabeceras, que es donde estan los tamanos.
                    let span = if next() % 4 == 0 { data.len() } else { data.len().min(40) };
                    let at = next() as usize % span;
                    match next() % 4 {
                        0 => data.truncate(at + 1),
                        _ => data[at] ^= 1 << (next() % 8),
                    }
                }
                b.chunk(id, round, key, &data);
            }
            29 => {
                let (offset, total) = (next() % 3, next() % 4);
                b.codecs.message(ToMedia::CodecChunk { decoder: id, number: next() % 3, offset, total, key: true, data: Bytes(vec![0, 0, 1]) });
            }
            30..=32 => b.codecs.message(ToMedia::CodecFree { decoder: id, memory: next() % 3, slot: next() % MAX_CODEC_SLOTS }),
            33 => b.codecs.message(ToMedia::CodecReset { decoder: id, generation: next() % 3 }),
            34 => b.codecs.message(ToMedia::CodecClose { decoder: id }),
            _ => {
                // Tras vaciar, como pide WebCodecs, sigue un trozo clave.
                if drained(&mut b, id, &mut failed, &mut frames) {
                    b.chunk(id, round, true, &form[0].1);
                }
            }
        }
    }
    let live: Vec<u32> = b.codecs.map.keys().copied().collect();
    for id in live {
        drained(&mut b, id, &mut failed, &mut frames);
    }
    assert!(frames > 100 && failed.len() > 20, "fotogramas {frames}, fallidos {}, abiertos {opened}", failed.len());
}
