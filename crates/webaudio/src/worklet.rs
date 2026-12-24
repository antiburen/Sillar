//! `AudioWorkletNode`: el grafo no llama a nadie. Al llegar a un nodo con procesador se detiene
//! ([`crate::Graph::step`]); quien calcula pide lo que entra ([`crate::Graph::worklet_job`]), llama
//! al procesador donde corresponda y devuelve lo que salio ([`crate::Graph::worklet_done`]). Hasta
//! entonces las salidas del nodo son silencio.

use crate::graph::{Node, State};
use crate::mix::Bus;
use crate::{NodeId, QUANTUM};

/// Un parametro de un procesador.
#[derive(Clone, Copy, Debug)]
pub struct WorkletParam {
    pub default: f32,
    pub min: f32,
    pub max: f32,
    pub a_rate: bool,
}

/// Lo que un procesador tiene que calcular en un cuanto.
#[derive(Clone, Debug, Default)]
pub struct WorkletJob {
    pub node: NodeId,
    /// Primera trama del cuanto.
    pub frame: u64,
    /// Por entrada, sus canales (ninguno si no le llega nada activo).
    pub inputs: Vec<Vec<Vec<f32>>>,
    /// Canales de cada salida.
    pub outputs: Vec<usize>,
    /// Por parametro, un valor (constante en el cuanto) o `QUANTUM`.
    pub params: Vec<Vec<f32>>,
}

pub(crate) struct Worklet {
    /// `outputChannelCount`; vacio, un canal o, con una entrada y una salida, los de la entrada.
    channels: Vec<u32>,
    /// No ha fallado.
    alive: bool,
    /// Lo que devolvio el ultimo `process`.
    keep: bool,
}

impl Worklet {
    pub(crate) fn new(channels: Vec<u32>) -> Worklet {
        Worklet { channels, alive: true, keep: true }
    }

    pub(crate) fn own_bytes(&self) -> usize {
        std::mem::size_of::<Worklet>() + self.channels.capacity() * 4
    }

    /// Deja en silencio las salidas del nodo, con los canales de este cuanto. Devuelve si hay que
    /// llamar al procesador: sigue vivo y devolvio cierto o le llega algo activo (`active`).
    pub(crate) fn begin(&self, ins: &[Bus], outs: &mut [Bus], active: &[bool]) -> bool {
        let follow = self.channels.is_empty() && ins.len() == 1 && outs.len() == 1 && active.first() == Some(&true);
        for (k, o) in outs.iter_mut().enumerate() {
            let n = if follow { ins[0].channels() } else { self.channels.get(k).map_or(1, |&c| c as usize) };
            o.silence(n);
        }
        self.alive && (self.keep || active.contains(&true))
    }
}

/// Lo que entra en el nodo `id` (ya mezclado) y lo que tiene que salir. `active` dice si a una
/// entrada le llega algo.
pub(crate) fn job(nodes: &[Node], id: usize, frame: u64, active: &[bool]) -> Option<WorkletJob> {
    let node = nodes.get(id)?;
    if !matches!(node.state, State::Worklet(_)) {
        return None;
    }
    let inputs = node
        .in_bus
        .iter()
        .enumerate()
        .map(|(i, b)| if active.get(i) == Some(&true) { (0..b.channels()).map(|c| b.ch(c).to_vec()).collect() } else { Vec::new() })
        .collect();
    let params = node.params.iter().map(|p| if p.constant || !p.a_rate { vec![p.at(0)] } else { p.block.to_vec() }).collect();
    Some(WorkletJob { node: id as NodeId, frame, inputs, outputs: node.outputs.iter().map(Bus::channels).collect(), params })
}

/// Lo que escribio el procesador y lo que devolvio.
pub(crate) fn done(node: &mut Node, outputs: &[Vec<Vec<f32>>], keep: bool) {
    let State::Worklet(w) = &mut node.state else { return };
    w.keep = keep;
    for (bus, out) in node.outputs.iter_mut().zip(outputs) {
        for c in 0..bus.channels().min(out.len()) {
            if out[c].len() == QUANTUM {
                bus.ch_mut(c).copy_from_slice(&out[c]);
            }
        }
    }
}

/// El procesador fallo: silencio para siempre.
pub(crate) fn fail(node: &mut Node) {
    if let State::Worklet(w) = &mut node.state {
        w.alive = false;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Graph, NodeKind};

    fn processor(g: &mut Graph, inputs: u32, outputs: u32) -> NodeId {
        let params = vec![WorkletParam { default: 0.5, min: 0.0, max: 1.0, a_rate: true }];
        g.create(NodeKind::Worklet { inputs, outputs, channels: Vec::new(), params }).unwrap()
    }

    /// Calcula un cuanto doblando lo que entra; devuelve cuantas veces se llamo y lo que recibio.
    fn run(g: &mut Graph, keep: bool) -> Vec<WorkletJob> {
        let mut seen = Vec::new();
        while let Some(id) = g.step() {
            let job = g.worklet_job(id).unwrap();
            let out: Vec<Vec<Vec<f32>>> = job
                .outputs
                .iter()
                .map(|&n| {
                    (0..n)
                        .map(|c| job.inputs.first().and_then(|i| i.get(c)).map_or_else(|| vec![0.25; QUANTUM], |x| x.iter().map(|v| v * 2.0).collect()))
                        .collect()
                })
                .collect();
            g.worklet_done(id, &out, keep);
            seen.push(job);
        }
        seen
    }

    /// El cuanto se para en el procesador, le da la entrada mezclada y sus parametros, y lo que
    /// escribe sigue por el grafo.
    #[test]
    fn a_quantum_stops_at_each_processor() {
        let mut g = Graph::new(48_000.0, 1);
        let src = g.create(NodeKind::ConstantSource).unwrap();
        let node = processor(&mut g, 1, 1);
        g.connect(src, 0, node, 0);
        g.connect(node, 0, Graph::DESTINATION, 0);
        // Sin empezar la fuente no le llega nada; sigue llamandose porque devolvio cierto.
        let jobs = run(&mut g, true);
        assert_eq!(jobs.len(), 1);
        assert_eq!((jobs[0].inputs[0].len(), jobs[0].outputs[0], jobs[0].params[0].len()), (0, 1, 1));
        g.start(src, 0.0, 0.0, None);
        let jobs = run(&mut g, true);
        assert_eq!((jobs[0].inputs[0].len(), jobs[0].inputs[0][0][0], jobs[0].params[0][0]), (1, 1.0, 0.5));
        assert_eq!(g.output()[0][0], 2.0);
        assert_eq!(g.current_frame(), 2 * QUANTUM as u64);
    }

    /// Con `process` falso solo se llama mientras le llegue algo activo, y tras fallar, nunca.
    #[test]
    fn a_processor_runs_while_fed_or_kept() {
        let mut g = Graph::new(48_000.0, 1);
        let src = g.create(NodeKind::ConstantSource).unwrap();
        let node = processor(&mut g, 1, 1);
        g.connect(src, 0, node, 0);
        g.connect(node, 0, Graph::DESTINATION, 0);
        g.start(src, 0.0, 0.0, None);
        g.stop(src, 2.0 * QUANTUM as f64 / 48_000.0);
        let calls: Vec<usize> = (0..5).map(|_| run(&mut g, false).len()).collect();
        assert_eq!(calls, [1, 1, 0, 0, 0]);
        // Sin fuente y devolviendo falso desde el principio: una sola llamada.
        let alone = processor(&mut g, 0, 1);
        g.connect(alone, 0, Graph::DESTINATION, 0);
        let calls: Vec<usize> = (0..3).map(|_| run(&mut g, false).len()).collect();
        assert_eq!(calls, [1, 0, 0]);
        let failing = processor(&mut g, 0, 1);
        assert_eq!(g.step(), Some(failing));
        g.worklet_fail(failing);
        assert_eq!(g.step(), None);
        assert_eq!(run(&mut g, true).len(), 0);
    }

    /// La cola de un retardo mantiene activa la entrada del procesador que le sigue.
    #[test]
    fn a_delay_tail_keeps_the_processor_fed() {
        let mut g = Graph::new(48_000.0, 1);
        let src = g.create(NodeKind::ConstantSource).unwrap();
        let delay = g.create(NodeKind::Delay { max_time: 256.0 / 48_000.0 }).unwrap();
        let node = processor(&mut g, 1, 1);
        g.connect(src, 0, delay, 0);
        g.connect(delay, 0, node, 0);
        g.start(src, 0.0, 0.0, None);
        g.stop(src, QUANTUM as f64 / 48_000.0);
        let calls: Vec<usize> = (0..6).map(|_| run(&mut g, false).len()).collect();
        assert_eq!(calls, [1, 1, 1, 0, 0, 0]);
    }

    /// Un flujo que da siempre 0,5 en los dos canales.
    struct Half;
    impl crate::StreamInput for Half {
        fn rate(&self) -> u32 {
            48_000
        }
        fn read(&mut self, out: &mut Vec<f32>, max: usize) -> usize {
            let frames = QUANTUM.min(max);
            out.resize(out.len() + 2 * frames, 0.5);
            frames
        }
    }

    /// Detras de la fuente de un `MediaStream` (un microfono) el procesador recibe sus dos canales y
    /// lo que suena, tambien antes de que la fuente tenga con que empezar.
    #[test]
    fn a_processor_behind_a_stream_gets_its_channels() {
        let mut g = Graph::new(48_000.0, 2);
        let audible = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(true));
        let src = g.create_stream_source(Box::new(Half), audible).unwrap();
        let node = processor(&mut g, 1, 1);
        g.connect(src, 0, node, 0);
        let first = run(&mut g, true);
        assert_eq!(first[0].inputs[0].len(), 2);
        let mut last = first;
        for _ in 0..20 {
            last = run(&mut g, true);
        }
        assert_eq!((last[0].inputs[0].len(), last[0].inputs[0][0][0], last[0].inputs[0][1][127]), (2, 0.5, 0.5));
    }
}
