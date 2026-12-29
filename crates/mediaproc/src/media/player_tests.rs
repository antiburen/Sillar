use super::*;
use sillar_sys::ipc::{SharedAccess, SharedHandle};

/// Dice que la prueba (o parte de ella) se omite. Por `stderr` directo: lo de `println!` y
/// `eprintln!` lo retiene el arnes y una omitida pasaria por verde. `cargo x probar` las lista.
fn omitida(motivo: impl std::fmt::Display) {
    let prueba = std::thread::current().name().unwrap_or("?").to_string();
    let _ = std::io::Write::write_all(&mut std::io::stderr(), format!("OMITIDA {prueba}: {motivo}\n").as_bytes());
}

#[test]
fn a_frame_of_another_size_waits_for_its_own_memory() {
    // Ultimos fotogramas de la calidad baja y primeros de la alta, todos ya vencidos.
    let (low, high) = ((320, 180), (640, 360));
    let mut q: VecDeque<(i64, (u32, u32))> = [(10, low), (20, low), (30, high), (40, high)].into();
    type F = (i64, (u32, u32));
    let key: fn(&F) -> F = |f| *f;
    let control = Control(sillar_media::shared::LocalBytes::new(sillar_media::shared::CONTROL_LEN));
    let take_due = |q: &mut VecDeque<F>, clock, preview, key: fn(&F) -> F, size| take_due(&control, q, preview, clock, key, size, drop);
    assert_eq!(take_due(&mut q, 100, false, key, low), Some((20, low)), "el ultimo del tamano de la memoria");
    assert_eq!(q.front(), Some(&(30, high)), "el de otro tamano no se publica en ella");
    assert_eq!(take_due(&mut q, 100, false, key, low), None);
    assert_eq!(take_due(&mut q, 100, false, key, high), Some((40, high)), "con su memoria, sale");
    // Con vista previa sale el primero aunque no le toque, si es del tamano.
    let mut q: VecDeque<(i64, (u32, u32))> = [(50, high), (60, high)].into();
    assert_eq!(take_due(&mut q, 0, true, key, high), Some((50, high)));
    assert_eq!(take_due(&mut q, 0, true, key, low), None);
}

/// Un decodificador que se queda atras para el reloj solo si ya iba al dia, y este no sigue
/// hasta que vuelven a estar preparados los siguientes.
#[test]
fn the_clock_waits_only_for_a_decoder_that_was_keeping_up() {
    let s = TICKS_PER_SECOND;
    assert_eq!(Lag::Catching.next(0, 2 * s, true), Lag::Catching, "al volver a verse se alcanza sin parar");
    assert_eq!(Lag::Catching.next(2 * s, 2 * s, false), Lag::Synced);
    assert_eq!(Lag::Synced.next(2 * s - LATE, 2 * s, false), Lag::Synced, "poco atrasado: se tiran fotogramas");
    assert_eq!(Lag::Synced.next(s, 2 * s, false), Lag::Waiting);
    assert_eq!(Lag::Waiting.next(2 * s + 1, 2 * s, false), Lag::Waiting, "aun sin los siguientes");
    assert_eq!(Lag::Waiting.next(s, 2 * s, true), Lag::Waiting);
    assert_eq!(Lag::Waiting.next(2 * s + 1, 2 * s, true), Lag::Synced);
}

/// Con la GPU sin devolver fotogramas, el reproductor dice que el reloj espere; al
/// devolverlos, que siga, y con el reloj parado se ve el fotograma de ese instante.
#[test]
fn a_decoder_that_falls_behind_stops_the_clock_until_it_catches_up() {
    let f = Fake::start(clip_of("atrasado", 0, 90), 0, true);
    let until = Instant::now() + Duration::from_secs(120);
    let wait = |f: &Fake, what: &str, done: &dyn Fn(&Fake) -> bool| {
        while !done(f) {
            assert!(Instant::now() < until, "{what}: se ve {}", f.gpu.lock().unwrap().shown);
            std::thread::sleep(Duration::from_millis(1));
        }
    };
    let waiting = |f: &Fake| f.control.media_flags() & MEDIA_STARVING != 0;
    let shown = |f: &Fake| f.gpu.lock().unwrap().shown;
    f.control.set_clock(TICKS_PER_SECOND / 5, true);
    wait(&f, "al dia", &|f| shown(f) >= TICKS_PER_SECOND / 10);
    assert!(!waiting(&f));
    f.gpu.lock().unwrap().hold_frames = true;
    f.control.set_clock(TICKS_PER_SECOND * 3 / 2, true);
    wait(&f, "el reloj no espera al decodificador", &waiting);
    // Se para ahi (el navegador, con el aviso) y el decodificador vuelve.
    let at = f.control.clock();
    f.control.set_clock(at, false);
    {
        let mut g = f.gpu.lock().unwrap();
        g.hold_frames = false;
        for frame in std::mem::take(&mut g.frames) {
            f.shared.frame(frame);
        }
    }
    wait(&f, "no se recupera", &|f| !waiting(f) && shown(f) >= at - TICKS_PER_SECOND / 10);
    assert!(shown(&f) <= at, "parado, el fotograma de ese instante: {} y {at}", shown(&f));
}

fn refused() -> io::Error {
    io::Error::new(io::ErrorKind::Unsupported, "sin proceso de GPU con HEVC")
}

/// El video se abre antes de que haya proceso de GPU con HEVC (o antes de que una ventana
/// componga por GPU): el navegador rechaza el intento y avisa despues; con el aviso se reintenta.
#[test]
fn hevc_opened_before_the_gpu_retries_on_the_notice() {
    let shared = remote::Shared::default();
    let mut tries = 0;
    let r = open_hevc(
        Instant::now() + Duration::from_secs(600),
        || {
            tries += 1;
            if tries == 1 {
                // El navegador lo rechaza y, al tener GPU, avisa (tras el rechazo).
                shared.ready();
                return Err(refused());
            }
            Ok(tries)
        },
        |left| shared.wait_ready(left),
    );
    assert_eq!(r.ok(), Some(2), "abre al segundo intento, tras el aviso");
}

/// El aviso llego antes de que el proceso de medios supiera del video (y se perdio, o se
/// borro al empezar el intento): no hace falta, el intento sale bien sin esperar nada.
#[test]
fn hevc_notice_lost_before_open_does_not_block() {
    let shared = remote::Shared::default();
    shared.ready();
    assert!(shared.take_ready(), "el aviso temprano se consume (como al abrir)");
    let mut waits = 0;
    let r = open_hevc(
        Instant::now() + Duration::from_secs(600),
        || Ok(()),
        |left| {
            waits += 1;
            shared.wait_ready(left)
        },
    );
    assert!(r.is_ok());
    assert_eq!(waits, 0, "con GPU disponible no se espera ningun aviso");
}

/// Sin aviso dentro del plazo, el video falla como no admitido; y otros errores (proceso de
/// GPU perdido) no se reintentan.
#[test]
fn hevc_without_notice_fails_and_other_errors_end() {
    let shared = remote::Shared::default();
    let r: io::Result<()> = open_hevc(Instant::now() + Duration::from_millis(1), || Err(refused()), |left| shared.wait_ready(left));
    assert_eq!(r.err().map(|e| e.kind()), Some(io::ErrorKind::Unsupported));
    let mut tries = 0;
    let r: io::Result<()> = open_hevc(
        Instant::now() + Duration::from_secs(600),
        || {
            tries += 1;
            Err(io::Error::new(io::ErrorKind::BrokenPipe, "proceso de GPU perdido"))
        },
        |_| panic!("un error que no es rechazo no espera"),
    );
    assert_eq!(r.err().map(|e| e.kind()), Some(io::ErrorKind::BrokenPipe));
    assert_eq!(tries, 1);
}

#[test]
fn late_frames_are_dropped_and_counted() {
    let take = |q: &[i64], first: Option<i64>, clock: i64| {
        let control = Control(sillar_media::shared::LocalBytes::new(sillar_media::shared::CONTROL_LEN));
        control.frames_dropped(5);
        let mut q: VecDeque<i64> = first.into_iter().chain(q.iter().copied()).collect();
        let mut skipped = Vec::new();
        let due = take_due(&control, &mut q, first.is_some(), clock, |t| (*t, (0, 0)), (0, 0), |t| skipped.push(t));
        (due, control.video_frames().1 - 5, skipped, q.into_iter().collect::<Vec<_>>())
    };
    // A tiempo: uno y sin perdidas; nada aun: ninguno.
    assert_eq!(take(&[10, 20, 30], None, 15), (Some(10), 0, vec![], vec![20, 30]));
    assert_eq!(take(&[10, 20], None, 5), (None, 0, vec![], vec![10, 20]));
    // Con retraso se muestra el ultimo que ya tocaba y los anteriores se pierden.
    assert_eq!(take(&[10, 20, 30, 40], None, 35), (Some(30), 2, vec![10, 20], vec![40]));
    // La imagen previa se suelta sin contar como perdida.
    assert_eq!(take(&[10, 20], Some(0), 15), (Some(10), 0, vec![0], vec![20]));
    assert_eq!(take(&[10, 20], Some(0), 25), (Some(20), 1, vec![0, 10], vec![]));
    assert_eq!(take(&[10], Some(0), 5), (Some(0), 0, vec![], vec![10]));
}

/// El estado sube antes de `seeked`, y un salto acaba siempre con 4 (Chrome da `seeked` con
/// `readyState` 4); sin salto y sin llenar, 2; lo que no sube no se repite.
#[test]
fn readiness_reports_the_state_before_seeked() {
    let (mut state, mut seeking) = (1, Some(7));
    let got = readiness(3, &mut state, false, &mut seeking, 90);
    assert_eq!(got, [FromMedia::Ready { player: 3, state: 4 }, FromMedia::Seeked { player: 3, seq: 7, ticks: 90 }]);
    assert_eq!((state, seeking), (4, None));
    assert_eq!(readiness(3, &mut state, true, &mut seeking, 90), []);
    let mut state = 1;
    assert_eq!(readiness(3, &mut state, false, &mut None, 0), [FromMedia::Ready { player: 3, state: 2 }]);
    assert_eq!(readiness(3, &mut state, false, &mut None, 0), []);
    assert_eq!(readiness(3, &mut state, true, &mut None, 0), [FromMedia::Ready { player: 3, state: 4 }]);
    // Ya en 4 (un salto que no bajo el estado del proceso): solo `seeked`.
    assert_eq!(readiness(3, &mut state, false, &mut Some(8), 5), [FromMedia::Seeked { player: 3, seq: 8, ticks: 5 }]);
}

/// Duracion de un fotograma de [`clip`], que tiene 30.
const FRAME: i64 = TICKS_PER_SECOND / 30;

/// Un MP4 H.264 de un segundo, sin sonido.
/// Un segundo de imagen (30 fotogramas) y `sound` segundos de audio AAC (0, sin audio).
fn clip(name: &str, sound: u32) -> Vec<u8> {
    clip_of(name, sound, 30)
}

/// Si el reloj ya se ha ido antes de la primera imagen (con MSE corre desde que se anade), al
/// ponerla se para a esperar a las siguientes.
#[test]
fn a_decoder_behind_from_the_start_stops_the_clock() {
    let f = Fake::start_held(clip_of("tarde", 0, 90), TICKS_PER_SECOND * 2);
    let until = Instant::now() + Duration::from_secs(120);
    while f.gpu.lock().unwrap().frames.is_empty() {
        assert!(Instant::now() < until, "la GPU no recibe nada");
        std::thread::sleep(Duration::from_millis(1));
    }
    let first = f.gpu.lock().unwrap().frames.remove(0);
    f.shared.frame(first);
    while f.control.media_flags() & MEDIA_STARVING == 0 {
        assert!(Instant::now() < until, "el reloj no espera al decodificador");
        std::thread::sleep(Duration::from_millis(1));
    }
}

/// [`clip`] con `frames` fotogramas.
fn clip_of(name: &str, sound: u32, frames: u32) -> Vec<u8> {
    let dir = std::env::temp_dir().join(format!("sillar-mediaproc-{}-{name}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("clip.mp4");
    let mut w = sillar_sys::media::MediaWriter::create(&path).unwrap();
    let v = w.add_h264(320, 180, 30, 500_000).unwrap();
    let a = (sound > 0).then(|| w.add_aac(48_000, 2).unwrap());
    for f in 0..frames {
        let mut picture = vec![128u8; 320 * 180 * 3 / 2];
        picture[..320 * 180].fill(60 + (f % 30) as u8 * 5);
        w.write(v, &picture, i64::from(f) * FRAME, FRAME).unwrap();
    }
    for tenth in 0..sound * 10 {
        let silence = vec![0u8; 4800 * 4];
        w.write(a.unwrap(), &silence, i64::from(tenth) * TICKS_PER_SECOND / 10, TICKS_PER_SECOND / 10).unwrap();
    }
    w.finish().unwrap();
    let data = std::fs::read(&path).unwrap();
    let _ = std::fs::remove_dir_all(&dir);
    data
}

/// Un MP4 progresivo con un segundo de FLAC estereo a 48 kHz (tramas de 4096 muestras con
/// subtramas constantes): Windows lo demultiplexa y lo decodifica el propio.
fn flac_mp4() -> Vec<u8> {
    use sillar_codecs::flac;
    let bx = |kind: &[u8], body: &[u8]| [&((body.len() + 8) as u32).to_be_bytes(), kind, body].concat();
    let full = |kind: &[u8], flags: u32, rest: &[u8]| bx(kind, &[&flags.to_be_bytes(), rest].concat());
    let be = |v: &[u32]| v.iter().flat_map(|x| x.to_be_bytes()).collect::<Vec<u8>>();
    let frames: Vec<Vec<u8>> = (0..12u8)
        .map(|n| {
            let mut f = vec![0xFF, 0xF8, 0xCA, 0x18, n];
            f.push(flac::crc8(&f));
            f.extend_from_slice(&[0, 0x10, 0, 0, 0xF0, 0]);
            let crc = flac::crc16(&f);
            f.extend_from_slice(&crc.to_be_bytes());
            f
        })
        .collect();
    let mut info = [0u8; 34];
    info[..4].copy_from_slice(&[0x10, 0, 0x10, 0]);
    info[10..14].copy_from_slice(&[0x0B, 0xB8, 0x02, 0xF0]);
    let dfla = full(b"dfLa", 0, &[&[0x80, 0, 0, 34][..], &info].concat());
    let entry = bx(b"fLaC", &[&[0; 6][..], &[0, 1], &[0; 8], &[0, 2, 0, 16, 0, 0, 0, 0], &be(&[48_000 << 16]), &dfla].concat());
    let (n, total) = (frames.len() as u32, frames.len() as u32 * 4096);
    let matrix = be(&[0x10000, 0, 0, 0, 0x10000, 0, 0, 0, 0x4000_0000]);
    let ftyp = bx(b"ftyp", b"isom\0\0\x02\0isommp41");
    let moov = |data_at: u32| {
        let mvhd = full(b"mvhd", 0, &[&be(&[0, 0, 48_000, total, 0x10000])[..], &[1, 0], &[0; 10], &matrix, &[0; 24], &be(&[2])].concat());
        let tkhd = full(b"tkhd", 3, &[&be(&[0, 0, 1, 0, total])[..], &[0; 12], &[1, 0, 0, 0], &matrix, &[0; 8]].concat());
        let mdhd = full(b"mdhd", 0, &[&be(&[0, 0, 48_000, total])[..], &[0x55, 0xC4, 0, 0]].concat());
        let hdlr = full(b"hdlr", 0, &[&[0; 4][..], b"soun", &[0; 13]].concat());
        let dinf = bx(b"dinf", &full(b"dref", 0, &[be(&[1]), full(b"url ", 1, &[])].concat()));
        let sizes: Vec<u32> = frames.iter().map(|f| f.len() as u32).collect();
        let stbl = bx(
            b"stbl",
            &[
                full(b"stsd", 0, &[be(&[1]), entry.clone()].concat()),
                full(b"stts", 0, &be(&[1, n, 4096])),
                full(b"stsc", 0, &be(&[1, 1, n, 1])),
                full(b"stsz", 0, &[be(&[0, n]), be(&sizes)].concat()),
                full(b"stco", 0, &be(&[1, data_at])),
            ]
            .concat(),
        );
        let minf = bx(b"minf", &[full(b"smhd", 0, &[0; 4]), dinf, stbl].concat());
        bx(b"moov", &[mvhd, bx(b"trak", &[tkhd, bx(b"mdia", &[mdhd, hdlr, minf].concat())].concat())].concat())
    };
    let data_at = (ftyp.len() + moov(0).len() + 8) as u32;
    [ftyp.clone(), moov(data_at), bx(b"mdat", &frames.concat())].concat()
}

#[test]
fn flac_inside_mp4_plays_with_our_decoder() {
    let mut f = Fake::open_clip(flac_mp4(), 0);
    f.control.set_clock(0, true);
    f.listen(TICKS_PER_SECOND * 9 / 10);
    assert_eq!((f.ears.rate, f.ears.segments), (48_000, 1));
}

/// Como [`clip`] pero de `seconds` segundos y con sonido (en silencio). Los dos duran lo
/// mismo: el escritor del sistema se atasca decenas de segundos si no.
fn av_clip(name: &str, seconds: u32) -> Vec<u8> {
    write_clip(name, seconds, false).expect("H.264 y AAC")
}

/// Con `hevc`, el video en HEVC a 640x360, o `None` si no hay codificador.
fn write_clip(name: &str, seconds: u32, hevc: bool) -> Option<Vec<u8>> {
    let dir = std::env::temp_dir().join(format!("sillar-mediaproc-{}-{name}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("clip.mp4");
    use sillar_sys::media::MediaWriter;
    let (w, h) = if hevc { (640, 360) } else { (320, 180) };
    let opened = if hevc { MediaWriter::create_with_hardware(&path) } else { MediaWriter::create(&path) };
    let mut out = opened.ok()?;
    let v = if hevc { out.add_hevc(w as u32, h as u32, 30, 800_000) } else { out.add_h264(w as u32, h as u32, 30, 500_000) }.ok()?;
    let a = out.add_aac(48_000, 2).ok()?;
    let chunk = vec![0u8; 1600 * 4];
    for f in 0..seconds * 30 {
        let mut picture = vec![128u8; w * h * 3 / 2];
        picture[..w * h].fill(60 + (f % 30) as u8 * 5);
        out.write(v, &picture, i64::from(f) * FRAME, FRAME).ok()?;
        out.write(a, &chunk, i64::from(f) * FRAME, FRAME).ok()?;
    }
    let data = out.finish().ok().and_then(|()| std::fs::read(&path).ok());
    let _ = std::fs::remove_dir_all(&dir);
    data
}

/// Lo que la prueba decide que hace el proceso de GPU de mentira y lo que ha visto.
#[derive(Default)]
struct FakeGpu {
    /// Ocupado: los fotogramas (o la respuesta de abrir o de vaciar) se guardan aqui hasta
    /// que la prueba los suelta.
    hold_frames: bool,
    hold_open: bool,
    hold_drain: bool,
    /// Sin proceso de GPU: se decodifica por software.
    absent: bool,
    frames: Vec<remote::GpuFrame>,
    drain: Option<u32>,
    opens: u32,
    packets: u32,
    times: std::collections::HashMap<u32, i64>,
    /// Instante del ultimo fotograma que el reproductor mando mostrar, y el de todos.
    shown: i64,
    history: Vec<i64>,
}

/// El navegador escuchando: recoge el anillo y lleva el reloj con lo que ha sonado.
struct Ears {
    ring: sillar_media::shared::RingReader<Shm>,
    /// Tramas recogidas en total y tramos de audio vistos.
    heard: u64,
    segments: u32,
    start: i64,
    rate: u32,
}

/// Un reproductor entero con el navegador y el proceso de GPU de mentira: la GPU devuelve en
/// el acto cada muestra, salvo que la prueba la tenga ocupada.
struct Fake {
    gpu: Arc<std::sync::Mutex<FakeGpu>>,
    ears: Ears,
    /// Imagen por software: su memoria y el instante del ultimo fotograma leido.
    video: Option<sillar_media::shared::FrameReader<Shm>>,
    soft_shown: i64,
    /// El reproductor ya dijo que el video acabo.
    ended: bool,
    /// El ultimo salto que dijo haber hecho.
    seeked: u32,
    control: Arc<Control<Arc<Shm>>>,
    cache: Arc<Cache>,
    shared: Arc<remote::Shared>,
    tx: wait::Sender<Cmd>,
    /// Lo que el reproductor cuenta al navegador, salvo lo de la GPU.
    told: mpsc::Receiver<FromMedia>,
    player: Option<std::thread::JoinHandle<()>>,
}

impl Fake {
    /// Parado en `clock`.
    fn open(name: &str, clock: i64) -> Fake {
        Fake::open_clip(clip(name, 0), clock)
    }

    fn open_clip(data: Vec<u8>, clock: i64) -> Fake {
        Fake::start(data, clock, false)
    }

    fn start(data: Vec<u8>, clock: i64, running: bool) -> Fake {
        Fake::start_with(data, None, clock, running)
    }

    /// Con el reloj en marcha y la GPU sin devolver ningun fotograma hasta que se le diga.
    fn start_held(data: Vec<u8>, clock: i64) -> Fake {
        Fake::start_gpu(data, None, clock, true, FakeGpu { hold_frames: true, ..FakeGpu::default() })
    }

    fn start_with(data: Vec<u8>, mse: Option<Arc<Store>>, clock: i64, running: bool) -> Fake {
        Fake::start_gpu(data, mse, clock, running, FakeGpu::default())
    }

    fn start_gpu(data: Vec<u8>, mse: Option<Arc<Store>>, clock: i64, running: bool, fake: FakeGpu) -> Fake {
        let (mine, browser) = Channel::pair().unwrap();
        let mine = Arc::new(mine);
        let shm = |len| Shm(sillar_sys::ipc::SharedMemory::create(len).unwrap());
        let control = Arc::new(Control(Arc::new(shm(sillar_media::shared::CONTROL_LEN))));
        control.set_clock(clock, running);
        let cache = Arc::new(Cache::new(1, Some(data.len() as u64), true, mine.clone(), control.clone()));
        cache.push(0, 0, &data);
        cache.end(0, data.len() as u64, false);
        let shared = Arc::new(remote::Shared::default());
        shared.ready();
        let (tx, rx) = wait::channel();
        let (tell, told) = mpsc::channel();
        let gpu = shared.clone();
        let absent = fake.absent;
        let fake = Arc::new(std::sync::Mutex::new(fake));
        let state = fake.clone();
        std::thread::spawn(move || {
            let mut frame = 0;
            while let Ok(b) = browser.recv() {
                let mut s = state.lock().unwrap();
                match FromMedia::decode(&b) {
                    Ok(FromMedia::GpuOpen { .. }) => {
                        s.opens += 1;
                        if !s.hold_open {
                            gpu.opened(true);
                        }
                    }
                    Ok(FromMedia::GpuPacket { generation, time, duration, .. }) => {
                        frame += 1;
                        s.packets += 1;
                        s.times.insert(frame, time);
                        let f = remote::GpuFrame { generation, frame, time, duration, width: 320, height: 180 };
                        if s.hold_frames {
                            s.frames.push(f);
                        } else {
                            gpu.frame(f);
                        }
                    }
                    Ok(FromMedia::GpuDrain { generation, .. }) => {
                        if s.hold_drain {
                            s.drain = Some(generation);
                        } else {
                            gpu.drained(generation);
                        }
                    }
                    Ok(FromMedia::GpuShow { frame, .. }) => {
                        s.shown = s.times.get(&frame).copied().unwrap_or(s.shown);
                        let t = s.shown;
                        s.history.push(t);
                    }
                    Ok(FromMedia::GpuRelease { .. }) => {}
                    Ok(m) => {
                        if tell.send(m).is_err() {
                            return;
                        }
                    }
                    Err(_) => return,
                }
            }
        });
        let ring_len = sillar_media::shared::ring_len(1 << 12);
        let (ring_mine, ring_theirs) = pair(ring_len);
        let ears = Ears { ring: sillar_media::shared::RingReader::new(ring_mine).unwrap(), heard: 0, segments: 0, start: 0, rate: 0 };
        let o = Opened {
            player: 1,
            container: Container::Mp4,
            mse,
            cache: cache.clone(),
            control: control.clone(),
            audio: ring_theirs,
            chan: mine,
            rx,
            pulse: Arc::default(),
            gpu: (!absent).then(|| shared.clone()),
        };
        let player = Some(std::thread::spawn(move || run(o)));
        Fake { gpu: fake, ears, video: None, soft_shown: -1, ended: false, seeked: 0, control, cache, shared, tx, told, player }
    }

    /// Recoge audio y avanza el reloj hasta haber oido `ticks` en total. El tope de espera
    /// solo corta un audio parado.
    fn listen(&mut self, ticks: i64) {
        let until = Instant::now() + Duration::from_secs(60);
        let mut out = Vec::new();
        loop {
            let e = &mut self.ears;
            let (s, new) = e.ring.segment();
            if new {
                e.segments += 1;
                (e.start, e.rate) = (s.start, s.rate);
            }
            if e.rate != 0 {
                if (e.heard as i64) * TICKS_PER_SECOND / i64::from(e.rate) >= ticks {
                    return;
                }
                out.clear();
                // Poco a poco: el reloj avanza como sonando, no de golpe.
                let n = e.ring.read(&mut out, 480);
                if n > 0 {
                    e.heard += n as u64;
                    self.control.set_clock(e.start + e.ring.position() as i64 * TICKS_PER_SECOND / i64::from(e.rate), true);
                }
            }
            assert!(Instant::now() < until, "sin audio: {} tramas oidas, {} tramos", self.ears.heard, self.ears.segments);
            self.pictures();
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    /// Atiende la imagen por software, si la hay.
    fn pictures(&mut self) {
        while let Ok(m) = self.told.try_recv() {
            match m {
                FromMedia::VideoConfig { width, height, .. } => {
                    let layout = FrameLayout::new(width, height).unwrap();
                    let (mine, theirs) = pair(layout.total_len());
                    self.video = sillar_media::shared::FrameReader::new(mine, layout);
                    self.tx.send(Cmd::Frames(theirs, width, height)).unwrap();
                }
                FromMedia::Frame { .. } => {
                    if let Some((_, info)) = self.video.as_mut().and_then(|r| r.begin()) {
                        self.soft_shown = info.time;
                    }
                }
                FromMedia::Error { message, .. } => panic!("{message}"),
                FromMedia::Ended { .. } => self.ended = true,
                FromMedia::Seeked { seq, .. } => self.seeked = seq,
                _ => {}
            }
        }
    }

    /// Hace de navegador de un video sin sonido hasta que el reloj llega a `target` o el video
    /// acaba: el reloj avanza un fotograma cada vuelta, no pasa del tope publicado y se para
    /// mientras se le pida esperar. Con los datos anadidos tiene que llegar; el tope de espera
    /// solo corta un video parado para siempre.
    fn play_until(&mut self, target: i64, what: &str) {
        self.play_within(target, what, i64::MAX);
    }

    /// Lo mismo, sin que el reloj se adelante mas de `lead` a lo que se ve en la GPU: en un equipo
    /// lento correria hasta el final sin que diese tiempo a ensenar los ultimos.
    fn play_within(&mut self, target: i64, what: &str, lead: i64) {
        let until = Instant::now() + Duration::from_secs(120);
        while !self.ended && self.control.clock() < target {
            self.pictures();
            let wait = self.control.media_flags() & MEDIA_STARVING != 0;
            let mut clock = self.control.clock();
            let ahead = clock.saturating_sub(self.gpu.lock().unwrap().shown) > lead;
            if !wait && !ahead {
                let next = (clock + FRAME).min(target);
                clock = self.control.video_limit().map_or(next, |l| next.min(l.max(clock)));
            }
            self.control.set_clock(clock, !wait);
            assert!(
                Instant::now() < until,
                "{what}: parado en {} ms de {} (esperando: {wait}), se ve {} y {}",
                clock / 10_000,
                target / 10_000,
                self.gpu.lock().unwrap().shown / 10_000,
                self.soft_shown / 10_000
            );
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    /// Hasta que la primera imagen esta puesta, con el reloj parado.
    fn first_picture(&mut self) {
        let until = Instant::now() + Duration::from_secs(120);
        while self.soft_shown < 0 && self.gpu.lock().unwrap().opens == 0 || self.control.video_frames().0 == 0 {
            self.pictures();
            assert!(Instant::now() < until, "sin primera imagen");
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    /// Entrega lo que la GPU de mentira tenia retenido.
    fn release(&self) {
        let (frames, drain) = {
            let mut g = self.gpu.lock().unwrap();
            (std::mem::take(&mut g.frames), g.drain.take())
        };
        for frame in frames {
            self.shared.frame(frame);
        }
        if let Some(generation) = drain {
            self.shared.drained(generation);
        }
    }

    /// Sigue oyendo hasta que la imagen (por la GPU o por software) alcanza `at`.
    fn catch_up(&mut self, at: i64) {
        let mut heard = self.ears.heard as i64 * TICKS_PER_SECOND / i64::from(self.ears.rate);
        while self.gpu.lock().unwrap().shown.max(self.soft_shown) < at {
            heard += TICKS_PER_SECOND / 20;
            assert!(heard < 20 * TICKS_PER_SECOND, "la imagen no alcanza {at}: {} y {}", self.gpu.lock().unwrap().shown, self.soft_shown);
            self.listen(heard);
        }
    }

    /// Espera a que se hayan recogido `n` fotogramas (el tope solo corta un cuelgue).
    fn wait_decoded(&self, n: u32) {
        let until = Instant::now() + Duration::from_secs(120);
        while self.control.video_frames().0 < n {
            assert!(Instant::now() < until, "decodificados {} de {n}", self.control.video_frames().0);
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    /// La imagen que el reproductor publica en memoria compartida: el instante de su fotograma.
    /// Le da la memoria cuando la pida; un error suyo hace fallar la prueba.
    fn software_picture(&self) -> i64 {
        let layout = FrameLayout::new(320, 180).unwrap();
        let mut reader = None;
        loop {
            match self.told.recv_timeout(Duration::from_secs(120)).expect("sin imagen por software") {
                FromMedia::VideoConfig { width, height, .. } => {
                    assert_eq!((width, height), (320, 180));
                    let mine = sillar_sys::ipc::SharedMemory::create(layout.total_len()).unwrap();
                    let theirs = mine.share_with(sillar_sys::ipc::Peer::this_process(), SharedAccess::ReadWrite).unwrap();
                    let theirs = sillar_sys::ipc::SharedMemory::open_received(SharedHandle(theirs.0), layout.total_len(), SharedAccess::ReadWrite).unwrap();
                    reader = sillar_media::shared::FrameReader::new(Shm(mine), layout);
                    self.tx.send(Cmd::Frames(Shm(theirs), width, height)).unwrap();
                }
                FromMedia::Frame { .. } => return reader.as_mut().and_then(|r| r.begin()).expect("publicado").1.time,
                FromMedia::Error { message, .. } => panic!("{message}"),
                _ => {}
            }
        }
    }
}

/// Media Source con H.264 de verdad y sin sonido, ya terminado: un tramo por cada `(ancho,
/// alto, fotogramas)`, uno detras de otro y cada uno con su segmento de inicializacion (como
/// al cambiar de calidad).
fn switching_store(name: &str, parts: &[(u32, u32, u32)]) -> Arc<Store> {
    let store = Arc::new(Store::default());
    append_parts(&store, name, parts, 0);
    store.apply(sillar_protocol::MseOp::End { ended: true }).unwrap();
    store
}

/// Anade a `store` los tramos de [`switching_store`], desde `from`.
fn append_parts(store: &Store, name: &str, parts: &[(u32, u32, u32)], from: i64) {
    append_parts_with(store, name, parts, from, Shape::AsWritten);
}

/// Un tramo VP9 desde el principio, con un solo fotograma clave. Las muestras no llevan imagen: la
/// GPU de mentira no la mira.
fn append_vp9_part(store: &Store, (w, h, count): (u32, u32, u32)) {
    use sillar_protocol::{Bytes, MseFrame, MseOp, MseTrack};
    let track = MseTrack { id: 1, video: true, codec: sillar_protocol::MSE_CODEC_VP9, a: w, b: h, config: Bytes(Vec::new()), par_h: 1, par_v: 1 };
    store.apply(MseOp::Tracks { tracks: vec![track] }).unwrap();
    let frames = (0..i64::from(count)).map(|f| MseFrame { pts: f * FRAME, dts: f * FRAME, duration: FRAME, size: 1, key: f == 0, discard: 0 }).collect();
    store.apply(MseOp::Data { track: 1, data: Bytes(vec![0; count as usize]) }).unwrap();
    store.apply(MseOp::Frames { track: 1, frames }).unwrap();
}

/// Como van las muestras que se anaden. Las escritas empiezan por un delimitador de unidad de
/// acceso y no llevan conjuntos de parametros dentro.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Shape {
    AsWritten,
    /// Los claves con los suyos delante del delimitador: Media Foundation les da tiempo 0.
    SetsBefore,
    /// Los claves con los suyos detras del delimitador.
    SetsAfter,
    NoDelimiter,
}

/// El MP4 por fragmentos del escritor del sistema (posiciones desde el principio del archivo y sin
/// `tfdt`) como lo pide MSE: posiciones desde su `moof` y `tfdt`.
fn mse_form(d: &[u8]) -> Vec<u8> {
    fn boxes(d: &[u8]) -> impl Iterator<Item = &[u8]> {
        let mut at = 0;
        std::iter::from_fn(move || {
            let size = (u32::from_be_bytes(d.get(at..at + 4)?.try_into().unwrap()) as usize).clamp(8, d.len() - at);
            at += size;
            Some(&d[at - size..at])
        })
    }
    fn inner<'a>(d: &'a [u8], kind: &[u8]) -> &'a [u8] {
        boxes(&d[8..]).find(|b| &b[4..8] == kind).expect("caja")
    }
    let boxed = |kind: &[u8], body: &[u8]| [&(body.len() as u32 + 8).to_be_bytes()[..], kind, body].concat();
    let word = |d: &[u8], at: usize| u32::from_be_bytes(d[at..at + 4].try_into().unwrap());
    let (mut out, mut time) = (Vec::new(), 0u64);
    for b in boxes(d) {
        if &b[4..8] != b"moof" {
            out.extend_from_slice(b);
            continue;
        }
        let traf = inner(b, b"traf");
        let (tfhd, mut trun) = (inner(traf, b"tfhd"), inner(traf, b"trun").to_vec());
        let flags = word(tfhd, 8) & 0xFF_FFFF;
        assert_eq!((flags & 1, word(&trun, 8) & 0xFF_FFFF), (1, 0x0f01));
        let tfhd = boxed(b"tfhd", &[&(0x02_0000 | (flags & !1)).to_be_bytes()[..], &tfhd[12..16], &tfhd[24..]].concat());
        let tfdt = boxed(b"tfdt", &[&0x0100_0000u32.to_be_bytes()[..], &time.to_be_bytes()].concat());
        time += (0..word(&trun, 12) as usize).map(|i| u64::from(word(&trun, 20 + i * 16))).sum::<u64>();
        let mfhd = inner(b, b"mfhd");
        let len = 8 + mfhd.len() + 8 + tfhd.len() + tfdt.len() + trun.len();
        trun[16..20].copy_from_slice(&(len as u32 + 8).to_be_bytes());
        out.extend(boxed(b"moof", &[mfhd, &boxed(b"traf", &[tfhd, tfdt, trun].concat())].concat()));
    }
    out
}

fn append_parts_with(store: &Store, name: &str, parts: &[(u32, u32, u32)], mut from: i64, shape: Shape) {
    use sillar_media::fmp4::{Codec, Item, Parser};
    use sillar_protocol::{MseFrame, MseOp, MseTrack};
    for (n, &(w, h, count)) in parts.iter().enumerate() {
        let dir = std::env::temp_dir().join(format!("sillar-mediaproc-{}-{name}-{n}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("clip.mp4");
        let mut out = sillar_sys::media::MediaWriter::create_fragmented(&path).unwrap();
        let v = out.add_h264(w, h, 30, 500_000).unwrap();
        let (w, h) = (w as usize, h as usize);
        for f in 0..count {
            let mut picture = vec![128u8; w * h * 3 / 2];
            picture[..w * h].fill(60 + (f % 30) as u8 * 5);
            out.write(v, &picture, i64::from(f) * FRAME, FRAME).unwrap();
        }
        out.finish().unwrap();
        let mut parser = Parser::default();
        parser.push(&mse_form(&std::fs::read(&path).unwrap()));
        let _ = std::fs::remove_dir_all(&dir);
        let mut init = None;
        while let Some(item) = parser.next(init.as_ref()).unwrap() {
            match item {
                Item::Init(i) => {
                    let Codec::Avc { config, width, height, par } = &i.tracks[0].codec else { panic!("{:?}", i.tracks[0].codec) };
                    let track = MseTrack {
                        id: 1,
                        video: true,
                        codec: sillar_protocol::MSE_CODEC_H264,
                        a: *width,
                        b: *height,
                        config: sillar_protocol::Bytes(config.clone()),
                        par_h: par.0,
                        par_v: par.1,
                    };
                    store.apply(MseOp::Tracks { tracks: vec![track] }).unwrap();
                    init = Some(i);
                }
                Item::Media { frames, data } => {
                    let scale = i64::from(init.as_ref().unwrap().tracks[0].timescale);
                    let ticks = |t: i64| t * TICKS_PER_SECOND / scale;
                    let mut bytes = Vec::new();
                    let list = frames
                        .iter()
                        .map(|f| {
                            let at = bytes.len();
                            let sample = &data[f.offset..f.offset + f.size];
                            let delimiter = 4 + u32::from_be_bytes(sample[..4].try_into().unwrap()) as usize;
                            assert_eq!(sample[4] & 0x1f, 9, "el codificador empieza por un delimitador");
                            let Codec::Avc { config, .. } = &init.as_ref().unwrap().tracks[0].codec else { panic!() };
                            let sets: Vec<u8> = sillar_media::fmp4::avc_parameter_sets(config)
                                .unwrap()
                                .1
                                .iter()
                                .filter(|_| f.key)
                                .flat_map(|s| [&(s.len() as u32).to_be_bytes()[..], s].concat())
                                .collect();
                            match shape {
                                Shape::AsWritten => bytes.extend_from_slice(sample),
                                Shape::SetsBefore => bytes.extend([&sets[..], sample].concat()),
                                Shape::SetsAfter => bytes.extend([&sample[..delimiter], &sets[..], &sample[delimiter..]].concat()),
                                Shape::NoDelimiter => bytes.extend_from_slice(&sample[delimiter..]),
                            }
                            let (pts, dts) = (from + ticks(f.pts), from + ticks(f.dts));
                            MseFrame { pts, dts, duration: ticks(f.duration), size: (bytes.len() - at) as u32, key: f.key, discard: 0 }
                        })
                        .collect();
                    store.apply(MseOp::Data { track: 1, data: sillar_protocol::Bytes(bytes) }).unwrap();
                    store.apply(MseOp::Frames { track: 1, frames: list }).unwrap();
                }
            }
        }
        from += i64::from(count) * FRAME;
    }
}

/// Media Foundation da con su tiempo el primer fotograma de cada decodificador y el primero
/// tras un salto (los conjuntos de parametros van detras del delimitador de unidad de acceso).
#[test]
fn the_first_picture_of_a_decoder_and_of_a_seek_has_its_time() {
    use sillar_sys_gpu::{Device, Driver, VideoDecoderGpu};
    const FROM: i64 = FRAME * 30;
    // Sin tarjeta grafica Windows da una por programa, que no descodifica video.
    let device = Device::create(Driver::Hardware, true).ok().filter(|d| !d.adapter().is_ok_and(|a| a.software));
    let devices: Vec<Option<&Device>> = std::iter::once(None).chain(device.as_ref().map(Some)).collect();
    for (shape, device) in [Shape::AsWritten, Shape::SetsAfter, Shape::NoDelimiter].into_iter().flat_map(|s| devices.iter().map(move |d| (s, *d))) {
        let store = Arc::new(Store::default());
        append_parts_with(&store, &format!("primer-tiempo-{shape:?}-{}", device.is_some()), &[(320, 180, 20), (640, 360, 20)], FROM, shape);
        store.apply(sillar_protocol::MseOp::End { ended: true }).unwrap();
        let open = || {
            let (_, w, h, header) = store.video_config(1).unwrap();
            match device {
                Some(d) => VideoDecoder::h264_gpu(w, h, &header, d, true).unwrap(),
                None => VideoDecoder::h264(w, h, &header, true).unwrap(),
            }
        };
        let pull = |d: &mut VideoDecoder, out: &mut Option<i64>| {
            while let Some(f) = d.pull().unwrap() {
                out.get_or_insert(f.time);
            }
        };
        let mut decoder: Option<VideoDecoder> = None;
        // El primer fotograma que sale de cada tramo, con el tiempo de su primera muestra: desde
        // el principio (dos calidades), y tras saltar a mitad de la segunda (el mismo
        // decodificador, vaciado) y de la primera (otro).
        for (at, parts) in [(FROM, 2), (FROM + FRAME * 30, 1), (FROM + FRAME * 5, 2)] {
            store.seek(at);
            if let Some(d) = &mut decoder {
                d.flush();
            }
            let (mut sent, mut got, mut seen) = (None, None, Vec::new());
            loop {
                match store.try_read(1).unwrap() {
                    Demuxed::Packet(p) => {
                        let d = decoder.get_or_insert_with(open);
                        sent.get_or_insert(p.time);
                        while !d.push(&p).unwrap() {
                            pull(d, &mut got);
                        }
                        pull(d, &mut got);
                    }
                    other => {
                        if let (Some(sent), Some(d)) = (sent.take(), &mut decoder) {
                            d.drain();
                            pull(d, &mut got);
                            seen.push((sent, got.take()));
                        }
                        if !matches!(other, Demuxed::FormatChanged(_)) {
                            break;
                        }
                        decoder = None;
                    }
                }
            }
            assert_eq!(seen.len(), parts, "{seen:?}");
            for (sent, got) in seen {
                assert!(got.is_some_and(|g| (g - sent).abs() < FRAME / 2), "{shape:?}, GPU {}: entra {sent}, sale {got:?}", device.is_some());
            }
        }
    }
}

/// El paron visto en el navegador sin GPU: la cola llena con los tres ultimos fotogramas de una
/// calidad y el primero de la siguiente, con tiempo 0 (Media Foundation se lo da a una muestra
/// con conjuntos de parametros delante de su delimitador). Tomando el ultimo en llegar como
/// hasta donde hay imagen, el reloj esperaba para siempre.
#[test]
fn a_frame_without_its_time_at_the_end_of_a_full_queue_does_not_stop_the_clock() {
    let store = Arc::new(Store::default());
    append_parts_with(&store, "sin-tiempo", &[(320, 180, 60), (640, 360, 60)], 0, Shape::SetsBefore);
    store.apply(sillar_protocol::MseOp::End { ended: true }).unwrap();
    let fake = FakeGpu { absent: true, ..FakeGpu::default() };
    let mut f = Fake::start_gpu(Vec::new(), Some(store), 0, false, fake);
    f.first_picture();
    // Justo antes de los tres ultimos fotogramas de la primera calidad.
    f.control.set_clock(FRAME * 57 - FRAME / 4, false);
    // Con el reloj quieto hasta que entra el primero de la segunda calidad y el reproductor
    // ha dicho (una vuelta mas) si hay que esperarle.
    f.wait_decoded(61);
    let turns = f.control.stats()[0];
    while f.control.stats()[0].wrapping_sub(turns) < 3 {
        std::thread::sleep(Duration::from_millis(5));
    }
    f.play_until(FRAME * 120, "sin tiempo");
}

/// Cambio de calidad en la GPU con el reloj parado esperando al decodificador y uno o dos
/// fotogramas de la calidad anterior aun por mostrar: el cambio espera a que se muestren, asi
/// que el reloj no puede esperar al cambio.
#[test]
fn a_gpu_quality_switch_with_pictures_to_show_does_not_stop_the_clock() {
    for old in [32, 33] {
        let store = switching_store(&format!("cambio-gpu-{old}"), &[(320, 180, old), (640, 360, 30)]);
        let fake = FakeGpu { hold_frames: true, ..FakeGpu::default() };
        let mut f = Fake::start_gpu(Vec::new(), Some(store), FRAME * 30, false, fake);
        // La GPU entrega la primera imagen y se atrasa: el reloj, ya en el segundo 1, la espera.
        let until = Instant::now() + Duration::from_secs(120);
        while f.gpu.lock().unwrap().frames.is_empty() {
            assert!(Instant::now() < until, "la GPU no recibe nada");
            std::thread::sleep(Duration::from_millis(1));
        }
        let first = f.gpu.lock().unwrap().frames.remove(0);
        f.shared.frame(first);
        while f.control.media_flags() & MEDIA_STARVING == 0 {
            assert!(Instant::now() < until, "el reloj no espera al decodificador");
            std::thread::sleep(Duration::from_millis(1));
        }
        f.gpu.lock().unwrap().hold_frames = false;
        f.release();
        // Hasta el final: el reloj no se queda parado en el cambio.
        f.play_until(i64::MAX, "cambio en la GPU");
        assert!(f.gpu.lock().unwrap().shown >= FRAME * i64::from(old), "se ve la segunda calidad");
    }
}

/// Cambiar de calidad quitando lo que se ve y volviendo a anadirlo desde el principio (como al
/// elegirla a mano en algunos sitios) no hace ir la imagen hacia atras: lo anterior a lo ya visto
/// se decodifica, si hace falta, sin ensenarlo.
#[test]
fn replacing_what_is_being_watched_never_shows_older_pictures() {
    const SEEN: i64 = FRAME * 45;
    let store = Arc::new(Store::default());
    // En Linux no hay codificador del sistema ni H.264: lo mismo en VP9, que va a la GPU igual.
    let append = |name: &str, part| match cfg!(target_os = "linux") {
        true => append_vp9_part(&store, part),
        false => append_parts(&store, name, &[part], 0),
    };
    append("rehacer-a", (320, 180, 90));
    let mut f = Fake::start_gpu(Vec::new(), Some(store.clone()), 0, true, FakeGpu::default());
    f.play_until(SEEN, "antes del cambio");
    store.apply(sillar_protocol::MseOp::Remove { track: 1, start: 0, end: FRAME * 1000 }).unwrap();
    append("rehacer-b", (640, 360, 90));
    store.apply(sillar_protocol::MseOp::End { ended: true }).unwrap();
    f.play_within(i64::MAX, "tras el cambio", FRAME * 5);
    let g = f.gpu.lock().unwrap();
    assert_eq!(g.opens, 2, "otro decodificador");
    assert!(g.history.is_sorted(), "hacia atras: {:?}", g.history.iter().map(|t| t / FRAME).collect::<Vec<_>>());
    assert!(g.shown > SEEN + FRAME * 30, "se ve lo nuevo: {}", g.shown / FRAME);
}

/// Lo que hay de imagen lo dice el fotograma preparado mas adelantado, no el ultimo en llegar.
#[test]
fn the_picture_reaches_as_far_as_the_furthest_frame() {
    let queued = [(57, 1), (58, 1), (59, 1), (0, 1)];
    assert_eq!(decoded_to(57, queued.into_iter()), 60);
    assert_eq!(decoded_to(61, queued.into_iter()), 61);
    assert_eq!(decoded_to(5, std::iter::empty()), 5);
}

/// Secuencias al azar (anadir otra calidad, atrasar el decodificador, saltar, ocultar, ocupar
/// la GPU y el vaciado) con GPU y sin ella: tras cada paso, con datos por delante el reloj
/// acaba avanzando, y al final el video acaba.
#[test]
fn whatever_happens_the_clock_goes_on_while_there_is_data() {
    const PARTS: [(u32, u32, u32); 6] = [(320, 180, 34), (640, 360, 20), (320, 180, 8), (640, 360, 33), (320, 180, 5), (640, 360, 40)];
    for seed in 1..=12u64 {
        let absent = seed % 2 == 0;
        let mut state = seed.wrapping_mul(0x9E37_79B9_7F4A_7C15);
        let mut roll = |n: u64| {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            state % n
        };
        let name = format!("azar-{seed}");
        let store = Arc::new(Store::default());
        append_parts(&store, &name, &PARTS[..1], 0);
        let fake = FakeGpu { absent, ..FakeGpu::default() };
        let mut f = Fake::start_gpu(Vec::new(), Some(store.clone()), 0, false, fake);
        f.first_picture();
        let (mut added, mut end, mut seeks) = (1, FRAME * i64::from(PARTS[0].2), 0);
        // Donde empieza cada calidad anadida.
        let mut joins = vec![end];
        let mut done = Vec::new();
        for step in 0..24 {
            let what = roll(6);
            done.push(what);
            match what {
                0 if added < PARTS.len() => {
                    append_parts(&store, &format!("{name}-{added}"), &PARTS[added..=added], end);
                    end += FRAME * i64::from(PARTS[added].2);
                    joins.push(end);
                    added += 1;
                    if added == PARTS.len() {
                        store.apply(sillar_protocol::MseOp::End { ended: true }).unwrap();
                    }
                }
                // El reloj se va por delante del decodificador, a menudo hasta justo antes de
                // un cambio de calidad.
                1 | 2 => {
                    let join = joins[roll(joins.len() as u64) as usize];
                    let to = (join - FRAME * roll(8) as i64 - FRAME / 4).min(end);
                    if to > f.control.clock() {
                        f.control.set_clock(to, false);
                    }
                }
                3 => {
                    let to = FRAME * roll((end / FRAME) as u64) as i64;
                    {
                        let mut g = f.gpu.lock().unwrap();
                        (g.hold_frames, g.hold_drain) = (false, false);
                    }
                    f.release();
                    seeks += 1;
                    f.ended = false;
                    f.control.set_clock(to, false);
                    f.tx.send(Cmd::Seek(to, seeks)).unwrap();
                    let until = Instant::now() + Duration::from_secs(120);
                    while f.seeked != seeks {
                        f.pictures();
                        assert!(Instant::now() < until, "semilla {seed}, paso {step} {done:?}: el salto no acaba");
                        std::thread::sleep(Duration::from_millis(1));
                    }
                }
                4 => {
                    f.tx.send(Cmd::Visible(false)).unwrap();
                    std::thread::sleep(Duration::from_millis(roll(20)));
                    f.tx.send(Cmd::Visible(true)).unwrap();
                }
                _ => {
                    let mut g = f.gpu.lock().unwrap();
                    g.hold_frames = roll(2) == 0;
                    g.hold_drain = roll(2) == 0;
                    drop(g);
                    for _ in 0..roll(40) {
                        f.pictures();
                        let wait = f.control.media_flags() & MEDIA_STARVING != 0;
                        let clock = f.control.clock();
                        f.control.set_clock(if wait { clock } else { (clock + FRAME).min(end).max(clock) }, !wait);
                        std::thread::sleep(Duration::from_millis(1));
                    }
                }
            }
            {
                let mut g = f.gpu.lock().unwrap();
                (g.hold_frames, g.hold_drain) = (false, false);
            }
            f.release();
            let target = (f.control.clock() + FRAME * 6).min(end);
            f.play_until(target, &format!("semilla {seed}, paso {step} {done:?}"));
        }
        if added < PARTS.len() {
            append_parts(&store, &format!("{name}-resto"), &PARTS[added..], end);
            store.apply(sillar_protocol::MseOp::End { ended: true }).unwrap();
        }
        f.play_until(i64::MAX, &format!("semilla {seed}, al final {done:?}"));
    }
}

/// Memoria compartida vista desde los dos lados.
fn pair(len: usize) -> (Shm, Shm) {
    let mine = sillar_sys::ipc::SharedMemory::create(len).unwrap();
    let theirs = mine.share_with(sillar_sys::ipc::Peer::this_process(), SharedAccess::ReadWrite).unwrap();
    let theirs = sillar_sys::ipc::SharedMemory::open_received(SharedHandle(theirs.0), len, SharedAccess::ReadWrite).unwrap();
    (Shm(mine), Shm(theirs))
}

/// Un video de `seconds` s con sonido sonando desde el principio por la GPU.
fn playing(name: &str, seconds: u32) -> Fake {
    let mut f = Fake::start(av_clip(name, seconds), 0, true);
    f.listen(TICKS_PER_SECOND);
    assert!(f.gpu.lock().unwrap().packets > 0, "por la GPU");
    f
}

/// La GPU ocupada deja de devolver fotogramas: el sonido sigue sin cortarse (antes se paraba
/// al vaciarse el anillo, porque no se leia nada mas mientras la GPU no admitiera video), y la
/// imagen lo alcanza despues descartando lo atrasado.
#[test]
fn audio_goes_on_while_the_gpu_is_busy() {
    let mut f = playing("ocupada", 6);
    f.gpu.lock().unwrap().hold_frames = true;
    f.listen(TICKS_PER_SECOND * 7 / 2);
    assert_eq!(f.ears.segments, 1, "sin cortes: un solo tramo");
    let held = {
        let mut s = f.gpu.lock().unwrap();
        s.hold_frames = false;
        std::mem::take(&mut s.frames)
    };
    for frame in held {
        f.shared.frame(frame);
    }
    f.catch_up(TICKS_PER_SECOND * 7 / 2);
    assert_eq!(f.ears.segments, 1);
}

/// El proceso de GPU muere sonando: el video sigue por software sin que el audio vuelva a
/// empezar (antes se saltaba todo y sonaba un corte).
#[test]
fn audio_goes_on_when_the_gpu_is_lost() {
    let mut f = playing("perdida", 6);
    f.shared.lost();
    f.listen(TICKS_PER_SECOND * 3);
    f.catch_up(TICKS_PER_SECOND * 3);
    assert_eq!(f.ears.segments, 1, "sin cortes: un solo tramo");
}

/// El proceso de GPU relanzado tarda en abrir el decodificador: mientras, el video sigue por
/// software y el sonido no se para (antes se esperaba la respuesta dentro del reproductor).
#[test]
fn audio_goes_on_while_the_relaunched_gpu_opens() {
    // Con un fotograma clave cada 3 s.
    let mut f = playing("relanzada", 6);
    f.shared.lost();
    f.listen(TICKS_PER_SECOND * 3 / 2);
    f.gpu.lock().unwrap().hold_open = true;
    f.shared.ready();
    // En el fotograma clave de los 3 s se pide abrir y ahi espera la imagen, con el sonido
    // siguiendo.
    f.listen(TICKS_PER_SECOND * 4);
    let before = {
        let mut s = f.gpu.lock().unwrap();
        assert_eq!(s.opens, 2, "se volvio a pedir la GPU");
        s.hold_open = false;
        s.packets
    };
    f.shared.opened(true);
    f.listen(TICKS_PER_SECOND * 9 / 2);
    f.catch_up(TICKS_PER_SECOND * 9 / 2);
    assert!(f.gpu.lock().unwrap().packets > before, "de vuelta en la GPU");
    assert_eq!(f.ears.segments, 1, "sin cortes: un solo tramo");
}

/// Media Source con `video` s de HEVC (solo lo decodifica la GPU, que aqui es de mentira) y
/// `sound` s de Opus en silencio, ya terminado.
fn mse_store(video: i64, sound: i64) -> Arc<Store> {
    use sillar_protocol::{MseFrame, MseOp, MseTrack};
    let mut hvcc = vec![1, 1, 0x60, 0, 0, 0, 0x90, 0, 0, 0, 0, 0, 93, 0xF0, 0, 0xFC, 0xFD, 0xF8, 0xF8, 0, 0, 0x0F, 3];
    for kind in [32u8, 33, 34] {
        hvcc.extend_from_slice(&[0x80 | kind, 0, 1, 0, 3, kind << 1, 1, 7]);
    }
    let picture_track =
        MseTrack { id: 1, video: true, codec: sillar_protocol::MSE_CODEC_HEVC, a: 640, b: 360, config: sillar_protocol::Bytes(hvcc), par_h: 1, par_v: 1 };
    let mut head = b"OpusHead".to_vec();
    head.extend_from_slice(&[1, 2, 0, 0, 0x80, 0xBB, 0, 0, 0, 0, 0]);
    let audio =
        MseTrack { id: 2, video: false, codec: sillar_protocol::MSE_CODEC_OPUS, a: 48_000, b: 2, config: sillar_protocol::Bytes(head), par_h: 1, par_v: 1 };
    let store = Arc::new(Store::default());
    store.apply(MseOp::Tracks { tracks: vec![picture_track, audio] }).unwrap();
    let add = |track, sample: &dyn Fn(i64) -> (Vec<u8>, bool), count: i64, duration: i64| {
        let mut data = Vec::new();
        let frames = (0..count)
            .map(|i| {
                let (bytes, key) = sample(i);
                data.extend_from_slice(&bytes);
                MseFrame { pts: i * duration, dts: i * duration, duration, size: bytes.len() as u32, key, discard: 0 }
            })
            .collect();
        store.apply(MseOp::Data { track, data: sillar_protocol::Bytes(data) }).unwrap();
        store.apply(MseOp::Frames { track, frames }).unwrap();
    };
    let picture = |i: i64| {
        let key = i % 60 == 0;
        (vec![0, 0, 0, 4, if key { 19 << 1 } else { 1 << 1 }, 1, 0xAF, 0x01], key)
    };
    add(1, &picture, video * 30, FRAME);
    add(2, &|_| (vec![0xFC], true), sound * 50, TICKS_PER_SECOND / 50);
    store.apply(MseOp::End { ended: true }).unwrap();
    store
}

/// Lo mismo con Media Source Extensions, donde cada pista se lee por su lado.
#[test]
fn audio_goes_on_while_the_gpu_is_busy_with_media_source() {
    let mut f = Fake::start_with(Vec::new(), Some(mse_store(6, 6)), 0, true);
    f.listen(TICKS_PER_SECOND);
    f.gpu.lock().unwrap().hold_frames = true;
    f.listen(TICKS_PER_SECOND * 7 / 2);
    assert_eq!(f.ears.segments, 1, "sin cortes: un solo tramo");
    let held = {
        let mut s = f.gpu.lock().unwrap();
        s.hold_frames = false;
        std::mem::take(&mut s.frames)
    };
    let dropped = f.control.video_frames().1;
    for frame in held {
        f.shared.frame(frame);
    }
    f.catch_up(TICKS_PER_SECOND * 7 / 2);
    // Lo que volvio tarde no se muestra: cuenta como perdido.
    assert!(f.control.video_frames().1 >= dropped + 10, "{} -> {}", dropped, f.control.video_frames().1);
}

/// Sin verse (otra pestana, o un video fuera del documento) la imagen no se lee mientras hay
/// sonido. Con la imagen mas larga que el sonido nadie llegaba a su final y no habia `ended`:
/// una lista de reproduccion en segundo plano se quedaba en el primer video.
#[test]
fn a_hidden_video_longer_than_its_audio_still_ends() {
    let mut f = Fake::start_with(Vec::new(), Some(mse_store(3, 2)), 0, true);
    f.tx.send(Cmd::Visible(false)).unwrap();
    f.listen(TICKS_PER_SECOND * 3 / 2);
    let until = Instant::now() + Duration::from_secs(60);
    let mut out = Vec::new();
    while !f.ended {
        f.pictures();
        out.clear();
        f.ears.ring.read(&mut out, 480);
        let clock = f.control.clock();
        f.control.set_clock((clock + FRAME / 2).min(TICKS_PER_SECOND * 7 / 2), true);
        assert!(Instant::now() < until, "sin final, con el reloj en {} ms", clock / 10_000);
        std::thread::sleep(Duration::from_millis(1));
    }
    // Ni antes de que acabe la imagen.
    assert!(f.control.clock() >= TICKS_PER_SECOND * 3, "final antes de tiempo, en {} ms", f.control.clock() / 10_000);
}

/// Un HEVC no tiene otra via que la GPU: si su proceso muere se le vuelve a pedir (mientras se
/// relanza, el navegador tarda en contestar), con el sonido siguiendo sin cortes. Antes el
/// video terminaba en error.
#[test]
fn a_hevc_video_asks_the_relaunched_gpu_again_and_its_audio_goes_on() {
    let Some(data) = write_clip("hevc-perdida", 6, true) else {
        omitida("sin codificador HEVC");
        return;
    };
    let mut f = Fake::start(data, 0, true);
    f.listen(TICKS_PER_SECOND);
    let before = {
        let mut s = f.gpu.lock().unwrap();
        s.hold_open = true;
        (s.opens, s.packets)
    };
    f.shared.lost();
    f.listen(TICKS_PER_SECOND * 3);
    assert_eq!(f.gpu.lock().unwrap().opens, before.0 + 1, "se vuelve a pedir");
    f.gpu.lock().unwrap().hold_open = false;
    f.shared.opened(true);
    f.listen(TICKS_PER_SECOND * 4);
    f.catch_up(TICKS_PER_SECOND * 4);
    assert!(f.gpu.lock().unwrap().packets > before.1, "decodificado otra vez en la GPU");
    assert_eq!(f.ears.segments, 1, "sin cortes: un solo tramo");
}

/// La GPU tarda en contestar al vaciado del final de la imagen: el sonido que queda sigue.
#[test]
fn audio_goes_on_while_the_gpu_drains() {
    let mut f = Fake::start_with(Vec::new(), Some(mse_store(2, 5)), 0, true);
    f.gpu.lock().unwrap().hold_drain = true;
    f.listen(TICKS_PER_SECOND * 9 / 2);
    let drain = f.gpu.lock().unwrap().drain.take().expect("se pidio vaciar");
    f.shared.drained(drain);
    assert_eq!(f.ears.segments, 1);
}

/// Con el sonido ya mas alla del ultimo fotograma, perder la GPU vuelve atras solo la imagen:
/// se ve ese ultimo, no un hueco.
#[test]
fn a_gpu_lost_past_the_last_picture_while_sounding_shows_it() {
    let end = 30 * FRAME;
    let mut f = Fake::start(clip("sonando-final", 2), 0, true);
    f.listen(TICKS_PER_SECOND * 3 / 2);
    f.shared.lost();
    let until = Instant::now() + Duration::from_secs(60);
    while f.soft_shown < 0 {
        assert!(Instant::now() < until, "sin imagen por software");
        f.pictures();
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(f.soft_shown < end && end - f.soft_shown < FRAME * 3 / 2, "el ultimo fotograma, no {}", f.soft_shown);
    assert_eq!(f.ears.segments, 1);
}

/// Windows no deja saltar al final de un archivo ni mas alla (`MF_E_INVALID_POSITION`): un salto
/// a la duracion (arrastrar la barra hasta el final) dejaba el video en error.
#[test]
fn a_seek_to_the_end_of_a_file_shows_its_last_picture() {
    let end = 120 * FRAME;
    let software = FakeGpu { absent: true, ..FakeGpu::default() };
    let mut f = Fake::start_gpu(clip_of("salto-final", 0, 120), None, 0, false, software);
    for (seq, to) in [(1, end), (2, end + TICKS_PER_SECOND)] {
        f.control.set_clock(to, false);
        f.tx.send(Cmd::Seek(to, seq)).unwrap();
        let until = Instant::now() + Duration::from_secs(120);
        while f.seeked != seq || end - f.soft_shown >= FRAME * 3 / 2 {
            assert!(Instant::now() < until, "salto {seq}: hecho {}, se ve {}", f.seeked, f.soft_shown);
            f.pictures();
            std::thread::sleep(Duration::from_millis(5));
        }
    }
}

/// La GPU se pierde con el reloj ya en el final o mas alla y el archivo sin leer entero (un
/// decodificador que se quedo atras): volver atras pedia saltar alli y el video acababa en error.
#[test]
fn a_gpu_lost_past_the_end_of_a_half_read_file_shows_its_last_picture() {
    let end = 120 * FRAME;
    for to in [end, end + TICKS_PER_SECOND] {
        let f = Fake::open_clip(clip_of("atras-final", 0, 120), 0);
        f.wait_decoded(1);
        f.control.set_clock(to, false);
        f.shared.lost();
        let shown = f.software_picture();
        assert!(shown < end && end - shown < FRAME * 3 / 2, "con el reloj en {to}: se ve {shown}");
    }
}

impl Drop for Fake {
    fn drop(&mut self) {
        self.shared.close();
        self.cache.close();
        if let Some(p) = self.player.take() {
            let _ = p.join();
        }
    }
}

/// Un video parado con la cola llena no manda ni recoge nada mas de la GPU: al perderla tiene
/// que notarlo igual y publicar por software la imagen de su instante. Antes se quedaba con la
/// de antes (o en negro) hasta que se reproducia.
#[test]
fn a_paused_video_that_loses_the_gpu_shows_its_picture_in_software() {
    let at = 15 * FRAME + FRAME / 2;
    let f = Fake::open("parado", at);
    // Los 16 que ya tocan y los que tiene por delante: ahi se queda.
    f.wait_decoded(16 + VIDEO_AHEAD as u32);
    f.shared.lost();
    let shown = f.software_picture();
    assert!(shown <= at && at < shown + FRAME, "la imagen de {at}: {shown}");
}

/// La GPU se pierde con un video parado en su final: el navegador salta a algo antes (el reloj
/// sigue en el final, donde ya no hay fotograma) y el reproductor tiene que pasar a software
/// sin cambiar el destino de ese salto. Volvia al reloj y no publicaba ninguna imagen.
#[test]
fn a_gpu_lost_in_the_middle_of_a_seek_keeps_its_target() {
    let end = 30 * FRAME;
    let f = Fake::open("final", end);
    f.wait_decoded(30);
    // En el orden del navegador: primero `GpuLost` (llega al hilo del canal) y luego el salto.
    f.shared.lost();
    f.tx.send(Cmd::Seek(end - TICKS_PER_SECOND / 20, 0)).unwrap();
    // Con el reloj en el final, lo que se ve es el ultimo fotograma.
    let shown = f.software_picture();
    assert!(shown < end && end - shown < FRAME * 3 / 2, "el ultimo fotograma antes de {end}: {shown}");
}

/// Un video terminado pierde la GPU y el navegador salta a su reloj, que esta detras del ultimo
/// fotograma: con Media Source Extensions no sabe la duracion, y en un archivo con el audio mas
/// largo que la imagen el reloj acaba despues de ella. No quedaba ninguna imagen (negro).
#[test]
fn a_seek_past_the_last_picture_shows_it() {
    let end = 30 * FRAME;
    let f = Fake::open_clip(clip("audio-largo", 2), end);
    f.wait_decoded(30);
    f.shared.lost();
    f.tx.send(Cmd::Seek(end + TICKS_PER_SECOND / 2, 0)).unwrap();
    let shown = f.software_picture();
    assert!(shown < end && end - shown < FRAME * 3 / 2, "el ultimo fotograma, no {shown}");
}
