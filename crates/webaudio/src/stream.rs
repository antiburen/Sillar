//! Los nodos por los que el sonido de un `MediaStream` entra en el grafo y sale de el. El grafo no
//! sabe de donde viene ni adonde va: lee de un [`StreamInput`] y escribe en un [`StreamOutput`].

use crate::graph::{Node, State};
use crate::mix::Bus;
use crate::{ChannelConfig, CountMode, Graph, Interpretation, NodeId, QUANTUM};
use std::collections::VecDeque;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

/// Sonido estereo que llega de fuera.
pub trait StreamInput: Send {
    /// Tramas por segundo de lo que da `read`; 0 si aun no se sabe.
    fn rate(&self) -> u32;
    /// Anade a `out` hasta `max` tramas intercaladas (izquierda, derecha) sin leer y devuelve
    /// cuantas. No espera.
    fn read(&mut self, out: &mut Vec<f32>, max: usize) -> usize;
    /// Quien produce espera a quien lee (el sonido de un elemento): se le pide solo lo que sale en
    /// cada cuanto, y solo si se tira del nodo. Parado, no avanza.
    fn paced(&self) -> bool {
        false
    }
}

/// Adonde va el sonido que sale del grafo.
pub trait StreamOutput: Send {
    /// Lo que ocupa lo que guarda.
    fn bytes(&self) -> usize;
    /// Un cuanto de los dos canales.
    fn write(&mut self, left: &[f32], right: &[f32]);
}

/// Lo que se espera tener antes de empezar a sonar (segundos): quien produce lo hace a rafagas.
const PRIME: f64 = 0.02;
/// Tramas guardadas sin sonar como mucho (unas decimas de segundo); lo mas viejo se tira.
const MAX_QUEUE: usize = 1 << 14;
// Quien produce tiene su propio reloj, y no va igual que el del audio: la cola se guarda entre dos
// margenes leyendo un poco mas deprisa o mas despacio. Lo que se mira es lo minimo que ha quedado
// sin leer en un rato, asi que da igual a rafagas de que tamano llegue.
/// Con menos de esto (segundos) se lee mas despacio; con mas de [`HIGH`], mas deprisa.
const LOW: f64 = 0.005;
const HIGH: f64 = 0.040;
/// El rato (segundos).
const WINDOW: f64 = 0.5;
/// Cuanto se desvia la velocidad como mucho: 0,5 %, menos de 9 centesimas de semitono.
const DRIFT: f64 = 0.005;
/// Cuanto cambia de un cuanto al siguiente: sin escalones que se oigan.
const SLEW: f64 = 0.0001;

/// La velocidad de lectura respecto a la nominal.
struct Clock {
    now: f64,
    wanted: f64,
    /// Lo menos que ha quedado sin leer en este rato, y las tramas de salida que lleva.
    lowest: f64,
    elapsed: usize,
}

impl Default for Clock {
    fn default() -> Clock {
        Clock { now: 1.0, wanted: 1.0, lowest: f64::INFINITY, elapsed: 0 }
    }
}

impl Clock {
    /// Tras un cuanto: `left`, las tramas sin leer; `from` y `rate`, las frecuencias de entrada y de
    /// salida.
    fn after(&mut self, left: f64, from: f64, rate: f64) {
        self.lowest = self.lowest.min(left);
        self.elapsed += QUANTUM;
        if self.elapsed as f64 >= rate * WINDOW {
            self.wanted = if self.lowest > HIGH * from {
                1.0 + DRIFT
            } else if self.lowest < LOW * from {
                1.0 - DRIFT
            } else {
                1.0
            };
            (self.lowest, self.elapsed) = (f64::INFINITY, 0);
        }
        self.now += (self.wanted - self.now).clamp(-SLEW, SLEW);
    }
}

pub(crate) struct Source {
    input: Box<dyn StreamInput>,
    /// Con la pista apagada o acabada no suena.
    audible: Arc<AtomicBool>,
    queue: VecDeque<[f32; 2]>,
    /// Posicion en `queue` de la siguiente trama que sale (con otra frecuencia cae entre dos).
    pos: f64,
    playing: bool,
    clock: Clock,
    scratch: Vec<f32>,
    paced: bool,
    /// Con `paced`: lo que sale del nodo llega a algun sitio (`graph::mark_pulled`).
    pub(crate) pulled: bool,
}

impl Source {
    pub(crate) fn own_bytes(&self) -> usize {
        std::mem::size_of::<Source>() + MAX_QUEUE * 2 * std::mem::size_of::<[f32; 2]>()
    }

    /// Saca un cuanto de la cola al paso `step` (tramas de entrada por cada una de salida). `false`
    /// si la cola se acabo.
    fn play(&mut self, step: f64, out: &mut Bus) -> bool {
        let mut whole = true;
        for i in 0..QUANTUM {
            let k = self.pos as usize;
            let Some(&a) = self.queue.get(k) else {
                whole = false;
                break;
            };
            let b = self.queue.get(k + 1).copied().unwrap_or(a);
            let t = (self.pos - k as f64) as f32;
            for c in 0..2 {
                out.ch_mut(c)[i] = a[c] + (b[c] - a[c]) * t;
            }
            self.pos += step;
        }
        let used = (self.pos as usize).min(self.queue.len());
        self.queue.drain(..used);
        self.pos = if self.queue.is_empty() { 0.0 } else { self.pos - used as f64 };
        whole
    }

    /// Con quien produce esperando no hay reloj que corregir ni nada que juntar antes de empezar: se
    /// pide lo justo para este cuanto, y lo que no llegue (parado, o esperando datos) es silencio.
    fn follow(&mut self, rate: f64, out: &mut Bus) {
        let from = f64::from(self.input.rate());
        if !self.pulled || from <= 0.0 {
            return;
        }
        let step = from / rate;
        // La ultima trama que se mira es la siguiente a la de la ultima muestra que sale.
        let need = ((self.pos + step * (QUANTUM - 1) as f64) as usize + 2).min(MAX_QUEUE);
        if need > self.queue.len() {
            self.scratch.clear();
            self.input.read(&mut self.scratch, need - self.queue.len());
            self.queue.extend(self.scratch.as_chunks::<2>().0.iter());
        }
        self.play(step, out);
    }

    pub(crate) fn process(&mut self, rate: f64, out: &mut Bus) {
        out.silence(2);
        if self.paced {
            return self.follow(rate, out);
        }
        self.scratch.clear();
        self.input.read(&mut self.scratch, MAX_QUEUE);
        if !self.audible.load(Ordering::Relaxed) {
            // Se lee igual: al volver no suena lo atrasado.
            self.queue.clear();
            (self.pos, self.playing) = (0.0, false);
            self.clock = Clock::default();
            return;
        }
        self.queue.extend(self.scratch.as_chunks::<2>().0.iter().take(MAX_QUEUE));
        if self.queue.len() > MAX_QUEUE {
            self.queue.drain(..self.queue.len() - MAX_QUEUE);
        }
        let from = f64::from(self.input.rate());
        if from <= 0.0 {
            return;
        }
        if !self.playing {
            let need = (from * PRIME).max(QUANTUM as f64 * from / rate + 1.0);
            if (self.queue.len() as f64) < need.min(MAX_QUEUE as f64) {
                return;
            }
            self.playing = true;
        }
        let step = from / rate * self.clock.now;
        if !self.play(step, out) {
            self.playing = false;
        }
        if self.playing {
            self.clock.after(self.queue.len() as f64 - self.pos, from, rate);
        } else {
            self.clock = Clock::default();
        }
    }
}

pub(crate) struct Sink {
    output: Box<dyn StreamOutput>,
}

impl Sink {
    pub(crate) fn own_bytes(&self) -> usize {
        std::mem::size_of::<Sink>() + self.output.bytes()
    }

    pub(crate) fn process(&mut self, input: &Bus) {
        let right = usize::from(input.channels() > 1);
        self.output.write(input.ch(0), input.ch(right));
    }
}

impl Graph {
    /// El nodo de un `MediaStreamAudioSourceNode`: sin entradas y una salida estereo.
    pub fn create_stream_source(&mut self, input: Box<dyn StreamInput>, audible: Arc<AtomicBool>) -> Option<NodeId> {
        let paced = input.paced();
        self.paced |= paced;
        let source =
            Source { input, audible, queue: VecDeque::new(), pos: 0.0, playing: false, clock: Clock::default(), scratch: Vec::new(), paced, pulled: false };
        let config = ChannelConfig { count: 2, mode: CountMode::Max, interpretation: Interpretation::Speakers };
        self.add(Node::new(State::StreamSource(Box::new(source)), 0, 1, Vec::new(), config))
    }

    /// El nodo de un `MediaStreamAudioDestinationNode`: una entrada, estereo, y ninguna salida.
    pub fn create_stream_sink(&mut self, output: Box<dyn StreamOutput>) -> Option<NodeId> {
        let config = ChannelConfig { count: 2, mode: CountMode::Explicit, interpretation: Interpretation::Speakers };
        self.add(Node::new(State::StreamSink(Box::new(Sink { output })), 1, 0, Vec::new(), config))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{NodeKind, StreamInput};
    use std::sync::Mutex;

    /// Una rampa (1, 2, 3...) en el canal izquierdo y su opuesta en el derecho, `chunk` tramas por
    /// lectura.
    struct Ramp {
        rate: u32,
        next: f32,
        chunk: usize,
    }

    impl StreamInput for Ramp {
        fn rate(&self) -> u32 {
            self.rate
        }
        fn read(&mut self, out: &mut Vec<f32>, max: usize) -> usize {
            let n = self.chunk.min(max);
            for _ in 0..n {
                self.next += 1.0;
                out.extend_from_slice(&[self.next, -self.next]);
            }
            n
        }
    }

    fn playing(rate: u32, chunk: usize) -> (Graph, Arc<AtomicBool>) {
        let mut g = Graph::new(48_000.0, 2);
        let audible = Arc::new(AtomicBool::new(true));
        let source = g.create_stream_source(Box::new(Ramp { rate, next: 0.0, chunk }), audible.clone()).unwrap();
        assert!(g.connect(source, 0, Graph::DESTINATION, 0));
        (g, audible)
    }

    fn render(g: &mut Graph, quanta: usize) -> [Vec<f32>; 2] {
        let mut all = [Vec::new(), Vec::new()];
        for _ in 0..quanta {
            let out = g.render_quantum();
            all[0].extend_from_slice(&out[0]);
            all[1].extend_from_slice(&out[1]);
        }
        all
    }

    #[test]
    fn a_stream_starts_after_a_short_wait_and_keeps_its_frames_in_order() {
        let (mut g, _) = playing(48_000, QUANTUM);
        let [left, right] = render(&mut g, 20);
        let start = left.iter().position(|&x| x != 0.0).unwrap();
        // 20 ms son 960 tramas: el octavo cuanto es el primero que las tiene.
        assert_eq!(start, 7 * QUANTUM);
        for (i, (l, r)) in left[start..].iter().zip(&right[start..]).enumerate() {
            assert_eq!((*l, *r), (i as f32 + 1.0, -(i as f32 + 1.0)));
        }
    }

    #[test]
    fn another_rate_is_resampled() {
        let (mut g, _) = playing(24_000, QUANTUM);
        let [left, _] = render(&mut g, 40);
        let start = left.iter().position(|&x| x != 0.0).unwrap();
        assert_eq!(&left[start..start + 5], &[1.0, 1.5, 2.0, 2.5, 3.0]);
    }

    #[test]
    fn silent_while_not_audible_and_without_the_late_frames_afterwards() {
        let (mut g, audible) = playing(48_000, QUANTUM);
        render(&mut g, 16);
        audible.store(false, Ordering::Relaxed);
        let [left, _] = render(&mut g, 10);
        assert!(left.iter().all(|&x| x == 0.0));
        audible.store(true, Ordering::Relaxed);
        let [left, _] = render(&mut g, 16);
        // Lo que llego mientras no sonaba (26 cuantos en total) no sale.
        let first = *left.iter().find(|&&x| x != 0.0).unwrap();
        assert!(first > (26 * QUANTUM) as f32, "{first}");
    }

    #[test]
    fn a_producer_that_runs_ahead_does_not_pile_up() {
        let (mut g, _) = playing(48_000, MAX_QUEUE);
        let [left, _] = render(&mut g, 4);
        // Cada cuanto se queda con lo ultimo: lo que suena va como mucho `MAX_QUEUE` por detras.
        let last = left[left.len() - 1];
        assert!(last > (3 * MAX_QUEUE) as f32, "{last}");
    }

    /// Un productor con su propio reloj: entrega de `burst` en `burst` tramas lo que le toca a `skew`
    /// veces el ritmo del audio. `signal` da la trama `n`.
    struct Skewed {
        skew: f64,
        burst: usize,
        owed: f64,
        next: usize,
        signal: fn(usize) -> f32,
    }

    impl StreamInput for Skewed {
        fn rate(&self) -> u32 {
            48_000
        }
        fn read(&mut self, out: &mut Vec<f32>, _: usize) -> usize {
            self.owed += QUANTUM as f64 * self.skew;
            let n = (self.owed / self.burst as f64) as usize * self.burst;
            self.owed -= n as f64;
            for i in self.next..self.next + n {
                out.extend_from_slice(&[(self.signal)(i), (self.signal)(i)]);
            }
            self.next += n;
            n
        }
    }

    fn skewed(skew: f64, burst: usize, signal: fn(usize) -> f32, seconds: usize) -> Vec<f32> {
        let mut g = Graph::new(48_000.0, 2);
        let input = Skewed { skew, burst, owed: 0.0, next: 0, signal };
        let source = g.create_stream_source(Box::new(input), Arc::new(AtomicBool::new(true))).unwrap();
        assert!(g.connect(source, 0, Graph::DESTINATION, 0));
        let [left, _] = render(&mut g, seconds * 48_000 / QUANTUM);
        left
    }

    #[test]
    fn a_producer_with_another_clock_neither_piles_up_nor_leaves_gaps() {
        // Muy por encima de lo que se separan dos relojes de verdad (unas 100 ppm).
        for (skew, burst) in [(1.002, 480), (0.998, 480), (1.0001, 960), (0.9999, 960), (1.0, 960)] {
            // La trama `n` vale `n + 1`: se sabe de cuando es lo que suena.
            let left = skewed(skew, burst, |n| (n + 1) as f32, 60);
            let start = left.iter().position(|&x| x != 0.0).unwrap();
            // Tras acomodarse no vuelve a haber huecos.
            let settled = start + 3 * 48_000;
            assert!(left[settled..].iter().all(|&x| x != 0.0), "{skew} {burst}");
            // Ni se va quedando atras: lo que suena al final entro hace menos de 80 ms.
            let produced = (left.len() as f64 * skew) as f32;
            let late = (produced - left[left.len() - 1]) / 48.0;
            assert!((0.0..80.0).contains(&late), "{skew} {burst}: {late} ms");
        }
    }

    /// Nivel en dB, respecto al mayor, de lo que hay a mas de 40 Hz del tono de 1 kHz.
    fn away_from_the_tone(samples: &[f32]) -> (f64, f64) {
        const N: usize = 1 << 13;
        let fft = crate::fft::Fft::new(N);
        let (mut peak_hz, mut worst) = (0.0, f64::NEG_INFINITY);
        for block in samples.as_chunks::<N>().0 {
            // Ventana de Blackman-Harris: sus lobulos quedan por debajo de -90 dB.
            let mut re: Vec<f64> = block
                .iter()
                .enumerate()
                .map(|(i, &x)| {
                    let t = std::f64::consts::TAU * i as f64 / N as f64;
                    f64::from(x) * (0.35875 - 0.48829 * t.cos() + 0.14128 * (2.0 * t).cos() - 0.01168 * (3.0 * t).cos())
                })
                .collect();
            let mut im = vec![0.0; N];
            fft.forward(&mut re, &mut im);
            let power: Vec<f64> = (0..N / 2).map(|k| re[k] * re[k] + im[k] * im[k]).collect();
            let top = (0..N / 2).max_by(|&a, &b| power[a].total_cmp(&power[b])).unwrap();
            let hz = top as f64 * 48_000.0 / N as f64;
            if (hz - 1000.0_f64).abs() > (peak_hz - 1000.0_f64).abs() || peak_hz == 0.0 {
                peak_hz = hz;
            }
            for (k, &p) in power.iter().enumerate() {
                if (k as f64 * 48_000.0 / N as f64 - 1000.0).abs() > 40.0 {
                    worst = worst.max(10.0 * (p / power[top]).log10());
                }
            }
        }
        (peak_hz, worst)
    }

    #[test]
    fn a_tone_stays_clean_while_the_speed_is_corrected() {
        let tone = |n: usize| (std::f64::consts::TAU * 1000.0 * n as f64 / 48_000.0).sin() as f32;
        for skew in [1.002, 0.998] {
            let left = skewed(skew, 480, tone, 40);
            // Desde que ya suena seguido: entran los cambios de velocidad.
            let (hz, worst) = away_from_the_tone(&left[3 * 48_000..]);
            assert!((hz - 1000.0).abs() < 8.0, "{skew}: {hz} Hz");
            assert!(worst < -60.0, "{skew}: {worst} dB");
        }
    }

    /// Una rampa que espera a quien lee: cuenta las tramas que se le piden, y parada no da nada.
    struct Waiting {
        next: Arc<Mutex<(f32, bool)>>,
        rate: u32,
    }

    impl StreamInput for Waiting {
        fn rate(&self) -> u32 {
            self.rate
        }
        fn read(&mut self, out: &mut Vec<f32>, max: usize) -> usize {
            let mut s = self.next.lock().unwrap();
            if s.1 {
                return 0;
            }
            for _ in 0..max {
                s.0 += 1.0;
                out.extend_from_slice(&[s.0, -s.0]);
            }
            max
        }
        fn paced(&self) -> bool {
            true
        }
    }

    /// El sonido de un elemento: se lee solo lo que suena, y solo si el nodo llega a algun sitio; lo
    /// que no se lee espera, sin saltos.
    #[test]
    fn a_paced_source_is_read_only_as_it_is_heard() {
        for rate in [48_000, 24_000] {
            let next = Arc::new(Mutex::new((0.0, false)));
            let mut g = Graph::new(48_000.0, 2);
            let n = g.create_stream_source(Box::new(Waiting { next: next.clone(), rate }), Arc::new(AtomicBool::new(true))).unwrap();
            let read = || next.lock().unwrap().0 as usize;
            // Sin conectar no se lee.
            let quiet = render(&mut g, 4);
            assert!(quiet[0].iter().all(|&v| v == 0.0) && read() == 0, "{rate}");
            assert!(g.connect(n, 0, Graph::DESTINATION, 0));
            g.settle();
            let heard = render(&mut g, 10);
            let step = rate as f32 / 48_000.0;
            assert!(heard[0].iter().enumerate().all(|(i, &v)| (v - (1.0 + i as f32 * step)).abs() < 1e-2), "{rate}: {:?}", &heard[0][..8]);
            assert!(read() <= (10 * QUANTUM) * rate as usize / 48_000 + 2, "{rate}: {}", read());
            // Parado quien produce, silencio (salvo la trama o dos ya pedidas); al seguir, sin saltos.
            next.lock().unwrap().1 = true;
            let stopped = render(&mut g, 4);
            assert!(stopped[0][4..].iter().all(|&v| v == 0.0), "{rate}");
            next.lock().unwrap().1 = false;
            let again = render(&mut g, 4);
            let last = heard[0].iter().chain(&stopped[0]).copied().fold(0.0, f32::max);
            assert!(again[0][0] > last - 1.0 && again[0][0] <= last + 2.0, "{rate}: {last} -> {}", again[0][0]);
            // Desconectado, otra vez nada.
            assert!(g.disconnect(n, None, None, None));
            g.settle();
            let before = read();
            render(&mut g, 4);
            assert_eq!(read(), before, "{rate}");
        }
    }

    /// Un `AudioWorkletNode` sin salidas conectadas tira de lo que le entra, como en Chrome.
    #[test]
    fn an_unconnected_worklet_pulls_a_paced_source() {
        let next = Arc::new(Mutex::new((0.0, false)));
        let mut g = Graph::new(48_000.0, 2);
        let n = g.create_stream_source(Box::new(Waiting { next: next.clone(), rate: 48_000 }), Arc::new(AtomicBool::new(true))).unwrap();
        let w = g.create(crate::NodeKind::Worklet { inputs: 1, outputs: 1, channels: vec![2], params: Vec::new() }).unwrap();
        assert!(g.connect(n, 0, w, 0));
        while let Some(id) = g.step() {
            g.worklet_fail(id);
        }
        assert!(next.lock().unwrap().0 >= QUANTUM as f32);
    }

    /// Guarda lo escrito.
    struct Keep(Arc<Mutex<Vec<(f32, f32)>>>);

    impl StreamOutput for Keep {
        fn bytes(&self) -> usize {
            0
        }
        fn write(&mut self, left: &[f32], right: &[f32]) {
            self.0.lock().unwrap().extend(left.iter().copied().zip(right.iter().copied()));
        }
    }

    #[test]
    fn a_sink_gets_what_reaches_it_in_stereo_without_reaching_the_destination() {
        let mut g = Graph::new(48_000.0, 2);
        let heard = Arc::new(Mutex::new(Vec::new()));
        let sink = g.create_stream_sink(Box::new(Keep(heard.clone()))).unwrap();
        let source = g.create(NodeKind::ConstantSource).unwrap();
        assert!(g.connect(source, 0, sink, 0));
        g.start(source, 0.0, 0.0, None);
        let out = g.render_quantum();
        assert!(out.iter().all(|c| c.iter().all(|&x| x == 0.0)));
        // La fuente mono sale por los dos canales.
        assert_eq!(*heard.lock().unwrap(), vec![(1.0, 1.0); QUANTUM]);
    }
}
