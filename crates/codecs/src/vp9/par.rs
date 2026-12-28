//! Reparto de un fotograma entre hilos. Cada columna de teselas se decodifica, de fila en fila de
//! superbloques, en una tira propia: su trozo de la fila y una fila de contexto, lo unico de
//! arriba que lee la prediccion intra. Tres carriles, uno por plano, copian las tiras al
//! fotograma y las filtran por orden: los planos no se miran entre si. Ninguna memoria en la que
//! se escribe la ven dos hilos a la vez: las tiras cambian de dueno bajo el candado.

use super::Error;
use super::bits::BoolDecoder;
use super::decode::{Threading, Tile};
use super::frame::{Frame, Plane};
use super::lf::{LfInfo, LoopFilter};
use super::probs::Counts;
use std::collections::VecDeque;
use std::sync::{Arc, Condvar, Mutex, MutexGuard};

/// Tira vacia del plano `p` para una columna de `width` muestras de luma: una fila de
/// superbloques y, delante, la fila de contexto.
pub(super) fn strip_plane(width: usize, p: usize, ss: (usize, usize)) -> Plane {
    let (sx, sy) = if p > 0 { ss } else { (0, 0) };
    let (stride, height) = (width >> sx, 64 >> sy);
    Plane { data: vec![0; stride * (height + 1)], stride, width: stride, height }
}

/// Una columna de teselas.
pub(super) struct Column<'a, 'b, 'm> {
    tile: Box<Tile<'a, 'b, 'm>>,
    /// Decodificador de cada fila de teselas que queda y la fila de bloques en la que empieza.
    decoders: std::iter::Peekable<std::vec::IntoIter<(usize, BoolDecoder<'b>)>>,
}

impl<'a, 'b, 'm> Column<'a, 'b, 'm> {
    pub(super) fn new(tile: Tile<'a, 'b, 'm>, decoders: Vec<(usize, BoolDecoder<'b>)>) -> Self {
        Column { tile: Box::new(tile), decoders: decoders.into_iter().peekable() }
    }
}

/// Una fila de superbloques que aun no han pasado los tres carriles.
struct Row {
    /// `[plano][columna]`.
    strips: [Vec<Vec<u8>>; 3],
    /// Lo que lee el filtro, de todo el ancho.
    info: Arc<Vec<LfInfo>>,
    /// Columnas que ya la han entregado y carriles que ya la han pasado.
    columns: usize,
    lanes: usize,
}

struct State<'a, 'b, 'm, 'p> {
    /// `None` mientras un hilo la decodifica.
    columns: Vec<Option<Column<'a, 'b, 'm>>>,
    /// Fila de superbloques que le toca a cada columna.
    next: Vec<usize>,
    /// Los planos del fotograma; `None` mientras un hilo trabaja en el.
    lanes: [Option<&'p mut Plane>; 3],
    /// Filas que ha pasado cada carril.
    passed: [usize; 3],
    /// Filas en vuelo, a partir de `base`.
    rows: VecDeque<Row>,
    base: usize,
    /// Tiras usadas, `[columna][plano]`, para no reservar en cada fila.
    spare: Vec<[Vec<Vec<u8>>; 3]>,
    /// El primer error en el orden de decodificar con un hilo: (fila, columna).
    failed: Option<((usize, usize), Error)>,
    running: usize,
    panicked: bool,
    #[cfg(test)]
    shuffle: u64,
}

#[derive(Clone, Copy)]
enum Id {
    Lane(usize),
    Column(usize),
}

/// Trabajo sacado del estado, que se hace sin el candado.
enum Task<'a, 'b, 'm, 'p> {
    Lane { p: usize, plane: &'p mut Plane, strips: Vec<Vec<u8>>, info: Arc<Vec<LfInfo>>, row: usize },
    Column { c: usize, column: Column<'a, 'b, 'm>, row: usize, spare: [Option<Vec<u8>>; 3] },
}

struct Shared<'a, 'b, 'm, 'p, 'f> {
    state: Mutex<State<'a, 'b, 'm, 'p>>,
    changed: Condvar,
    lf: Option<&'f LoopFilter>,
    /// Columna (en bloques) donde empieza cada columna de teselas.
    starts: Vec<usize>,
    ss: (usize, usize),
    mi_cols: usize,
    mi_rows: usize,
    sb_rows: usize,
    /// Filas que las columnas pueden adelantarse al carril mas atrasado (acota la memoria).
    lead: usize,
}

impl<'a, 'b, 'm, 'p> State<'a, 'b, 'm, 'p> {
    fn lane_ready(&self, p: usize, sb_rows: usize) -> bool {
        let row = self.passed[p];
        self.failed.is_none() && self.lanes[p].is_some() && row < sb_rows && self.rows.get(row - self.base).is_some_and(|r| r.columns == self.columns.len())
    }

    fn column_ready(&self, c: usize, sb_rows: usize, lead: usize) -> bool {
        let row = self.next[c];
        self.columns[c].is_some()
            && row < sb_rows
            && match self.failed {
                None => row < self.passed.iter().copied().min().unwrap_or(0) + lead,
                // Tras un error solo se sigue con lo que un solo hilo habria hecho antes.
                Some((at, _)) => (row, c) < at,
            }
    }

    /// Primero los carriles, que van en serie; si no, la columna mas atrasada.
    fn choose(&mut self, sb_rows: usize, lead: usize) -> Option<Id> {
        let columns = || (0..self.columns.len()).filter(|&c| self.column_ready(c, sb_rows, lead));
        let lanes = || (0..3).filter(|&p| self.lane_ready(p, sb_rows));
        #[cfg(test)]
        if self.shuffle != 0 {
            let ready: Vec<Id> = lanes().map(Id::Lane).chain(columns().map(Id::Column)).collect();
            self.shuffle ^= self.shuffle << 13;
            self.shuffle ^= self.shuffle >> 7;
            self.shuffle ^= self.shuffle << 17;
            return ready.get((self.shuffle % ready.len().max(1) as u64) as usize).copied();
        }
        lanes().next().map(Id::Lane).or_else(|| columns().min_by_key(|&c| (self.next[c], c)).map(Id::Column))
    }

    fn take(&mut self, sb_rows: usize, lead: usize) -> Option<Task<'a, 'b, 'm, 'p>> {
        match self.choose(sb_rows, lead)? {
            Id::Lane(p) => {
                let row = self.passed[p];
                let r = self.rows.get_mut(row - self.base)?;
                let (strips, info) = (std::mem::take(&mut r.strips[p]), r.info.clone());
                let plane = self.lanes[p].take()?;
                Some(Task::Lane { p, plane, strips, info, row })
            }
            Id::Column(c) => {
                let column = self.columns[c].take()?;
                let spare = std::array::from_fn(|p| self.spare[c][p].pop());
                Some(Task::Column { c, column, row: self.next[c], spare })
            }
        }
    }
}

impl<'a, 'b, 'm, 'p> Shared<'a, 'b, 'm, 'p, '_> {
    fn lock(&self) -> MutexGuard<'_, State<'a, 'b, 'm, 'p>> {
        self.state.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// Lo que hace cada hilo, el llamante incluido: tareas hasta que no quede ninguna.
    fn work(&self) {
        let _alarm = Alarm(self);
        let mut state = self.lock();
        while !state.panicked {
            let Some(task) = state.take(self.sb_rows, self.lead) else {
                // Sin nada en marcha no puede aparecer nada mas: se ha acabado.
                if state.running == 0 {
                    break;
                }
                state = self.changed.wait(state).unwrap_or_else(|p| p.into_inner());
                continue;
            };
            state.running += 1;
            drop(state);
            state = match task {
                Task::Lane { p, plane, strips, info, row } => self.lane(p, plane, strips, &info, row),
                Task::Column { c, column, row, spare } => self.column(c, column, row, spare),
            };
            state.running -= 1;
            self.changed.notify_all();
        }
        drop(state);
        self.changed.notify_all();
    }

    /// Copia al plano `p` las tiras de la fila de superbloques `row` y la filtra.
    fn lane(&self, p: usize, plane: &'p mut Plane, strips: Vec<Vec<u8>>, info: &[LfInfo], row: usize) -> MutexGuard<'_, State<'a, 'b, 'm, 'p>> {
        let (sx, sy) = if p > 0 { self.ss } else { (0, 0) };
        let height = 64 >> sy;
        for (strip, &start) in strips.iter().zip(&self.starts) {
            let width = strip.len() / (height + 1);
            let x = (start * 8) >> sx;
            for (y, from) in strip.chunks_exact(width.max(1)).skip(1).enumerate() {
                let at = (row * height + y) * plane.stride + x;
                if let Some(to) = plane.data.get_mut(at..at + width) {
                    to.copy_from_slice(from);
                }
            }
        }
        if let Some(lf) = self.lf {
            lf.filter_plane_row(info, plane, p, self.ss, row * 8);
        }
        let mut state = self.lock();
        for (c, strip) in strips.into_iter().enumerate() {
            state.spare[c][p].push(strip);
        }
        state.lanes[p] = Some(plane);
        state.passed[p] += 1;
        let i = row - state.base;
        if let Some(r) = state.rows.get_mut(i) {
            r.lanes += 1;
        }
        while state.rows.front().is_some_and(|r| r.lanes == 3) {
            state.rows.pop_front();
            state.base += 1;
        }
        state
    }

    /// Decodifica la parte de la columna `c` de la fila de superbloques `row` y entrega su tira.
    fn column(&self, c: usize, mut column: Column<'a, 'b, 'm>, row: usize, spare: [Option<Vec<u8>>; 3]) -> MutexGuard<'_, State<'a, 'b, 'm, 'p>> {
        let r = row * 8;
        let tile = &mut column.tile;
        while let Some((_, d)) = column.decoders.next_if(|&(first, _)| first <= r) {
            tile.set_decoder(d);
        }
        tile.top = [r * 8, (r * 8) >> self.ss.1, (r * 8) >> self.ss.1];
        if let Err(e) = tile.decode_sb_row(r) {
            let mut state = self.lock();
            if state.failed.is_none_or(|(at, _)| (row, c) < at) {
                state.failed = Some(((row, c), e));
            }
            state.next[c] = self.sb_rows;
            state.columns[c] = Some(column);
            return state;
        }
        // La ultima fila de la tira pasa a ser la de contexto de la siguiente.
        let mut spare = spare.into_iter();
        let strips: [Vec<u8>; 3] = std::array::from_fn(|p| {
            let plane = &mut tile.planes[p];
            let last = plane.height * plane.stride;
            let mut next = spare.next().flatten().unwrap_or_else(|| vec![0; plane.data.len()]);
            next[..plane.stride].copy_from_slice(&plane.data[last..]);
            std::mem::replace(&mut plane.data, next)
        });
        let info: Vec<LfInfo> = match self.lf {
            Some(lf) => tile.mi[r..(r + 8).min(self.mi_rows)].iter().flat_map(|m| m.iter()).map(|m| lf.block_info(m, self.ss)).collect(),
            None => Vec::new(),
        };
        let width = tile.mi.get(r).map_or(1, |m| m.len()).max(1);

        let mut state = self.lock();
        let i = row - state.base;
        while state.rows.len() <= i {
            let cells = 8 * self.mi_cols;
            state.rows.push_back(Row { strips: Default::default(), info: Arc::new(vec![LfInfo::default(); cells]), columns: 0, lanes: 0 });
        }
        let columns = state.columns.len();
        if let Some(slot) = state.rows.get_mut(i) {
            for (p, strip) in strips.into_iter().enumerate() {
                slot.strips[p].resize_with(columns, Vec::new);
                slot.strips[p][c] = strip;
            }
            // Nadie mas tiene `info` hasta que estan todas las columnas.
            let all = Arc::make_mut(&mut slot.info);
            for (y, part) in info.chunks(width).enumerate() {
                let at = y * self.mi_cols + self.starts[c];
                all[at..at + part.len()].copy_from_slice(part);
            }
            slot.columns += 1;
        }
        state.next[c] += 1;
        state.columns[c] = Some(column);
        state
    }
}

/// Si un hilo se cae con una tarea a medias, los demas no la esperan para siempre.
struct Alarm<'s, 'a, 'b, 'm, 'p, 'f>(&'s Shared<'a, 'b, 'm, 'p, 'f>);

impl Drop for Alarm<'_, '_, '_, '_, '_, '_> {
    fn drop(&mut self) {
        if std::thread::panicking() {
            self.0.lock().panicked = true;
            self.0.changed.notify_all();
        }
    }
}

/// Decodifica en `frame`, de `mi_cols` x `mi_rows` bloques, las filas `0..end` con `threads` hilos como mucho (este
/// incluido) y suma en `counts` los recuentos de las columnas.
pub(super) fn run(
    columns: Vec<Column<'_, '_, '_>>,
    frame: &mut Frame,
    counts: &mut Counts,
    lf: Option<&LoopFilter>,
    (mi_cols, mi_rows, end): (usize, usize, usize),
    threads: usize,
    threading: Threading,
) -> Result<(), Error> {
    let ss = (frame.ss_x, frame.ss_y);
    let n = columns.len();
    let starts = columns.iter().map(|c| c.tile.cols().start).collect();
    let [y, u, v] = &mut frame.planes;
    let shared = Shared {
        state: Mutex::new(State {
            columns: columns.into_iter().map(Some).collect(),
            next: vec![0; n],
            lanes: [Some(y), Some(u), Some(v)],
            passed: [0; 3],
            rows: VecDeque::new(),
            base: 0,
            spare: (0..n).map(|_| Default::default()).collect(),
            failed: None,
            running: 0,
            panicked: false,
            #[cfg(test)]
            shuffle: threading.shuffle,
        }),
        changed: Condvar::new(),
        lf,
        starts,
        ss,
        mi_cols,
        mi_rows,
        sb_rows: end.div_ceil(8),
        lead: threads + 2,
    };
    std::thread::scope(|s| {
        for _ in 1..threads {
            // Si no se puede crear, los que haya (quiza solo este) hacen todo.
            if std::thread::Builder::new().name("sillar-vp9".into()).stack_size(threading.stack).spawn_scoped(s, || shared.work()).is_err() {
                break;
            }
        }
        shared.work();
    });
    let state = shared.state.into_inner().unwrap_or_else(|p| p.into_inner());
    if let Some((_, e)) = state.failed {
        return Err(e);
    }
    for column in state.columns.iter().flatten() {
        counts.add(&column.tile.counts);
    }
    Ok(())
}
