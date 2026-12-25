//! `VideoDecoder`: lo que la API web pide al integrador ([`crate::host::Host::codec_send`]) y lo
//! que este contesta (`Window::codec_event`). El numero de decodificador lo pone la API y solo
//! vale dentro de su documento. La memoria compartida de los fotogramas es cosa del integrador:
//! aqui llegan ya copiados.

/// Lo que se pide.
#[derive(Debug, PartialEq, Eq)]
pub enum CodecOp {
    /// Abre un decodificador H.264 (si el numero ya esta abierto, cierra el anterior). `config`:
    /// `avcC`; vacio, los trozos son Annex B. `width` y `height`: orientativos (0: no se saben).
    Open {
        width: u32,
        height: u32,
        config: Vec<u8>,
    },
    /// Un trozo entero; los numeros crecen.
    Chunk {
        number: u32,
        key: bool,
        data: Vec<u8>,
    },
    /// Ya se ha quedado con el fotograma del hueco: se puede reusar.
    Free {
        memory: u32,
        slot: u32,
    },
    Flush,
    /// Tira lo pendiente; lo que salga despues lleva `generation`.
    Reset {
        generation: u32,
    },
    Close,
}

/// Un fotograma decodificado: NV12 sin relleno, del tamano codificado.
#[derive(Debug, PartialEq, Eq)]
pub struct Picture {
    pub generation: u32,
    /// El trozo del que salio.
    pub number: u32,
    /// Donde esta, para [`CodecOp::Free`].
    pub memory: u32,
    pub slot: u32,
    pub width: u32,
    pub height: u32,
    /// La zona visible: x, y, ancho y alto.
    pub visible: (u32, u32, u32, u32),
    /// 0 BT.601, 1 BT.709, 2 BT.2020.
    pub matrix: u8,
    pub full_range: bool,
    pub data: Vec<u8>,
}

/// Por que no sigue un decodificador.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CodecFail {
    /// Datos que no se entienden.
    Data,
    /// Configuracion no admitida.
    Unsupported,
    /// Sin memoria, demasiados o atascado.
    Resources,
}

/// Lo que se contesta.
#[derive(Debug, PartialEq, Eq)]
pub enum CodecEvent {
    Picture(Picture),
    /// El trozo `number` entro en el decodificador: cabe otro.
    Taken {
        generation: u32,
        number: u32,
    },
    Flushed {
        generation: u32,
    },
    Failed(CodecFail),
}
