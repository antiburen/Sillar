//! Lo que se dicen el guion de `document.startViewTransition` y quien pinta.

/// Lo que pide el guion. El numero es el suyo para esa transicion.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ViewTransitionRequest {
    /// Capturar lo que hay en el proximo fotograma.
    Start(u32),
    /// Lo mismo para una transicion entre documentos: lo capturado es para el que viene.
    Outbound(u32),
    /// El documento que llega recibe lo que capturo el anterior: poner el arbol tras `pagereveal`.
    Inbound(u32),
    /// El cambio del documento ya esta hecho.
    Updated(u32),
    /// Dejarla: la pantalla vuelve a pintar lo que hay.
    Skip(u32),
    /// La transicion en curso, o sus tipos, cambiaron para los selectores (estan en el documento).
    Marked,
    /// `waitUntil`: con `true`, aunque acaben las animaciones no termina hasta el `false`.
    Hold(u32, bool),
}

/// Lo que se le contesta.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ViewTransitionEvent {
    /// Capturado: toca llamar al cambio del documento.
    Update,
    /// El arbol de `::view-transition` esta puesto.
    Ready,
    Finished,
    /// No se pudo capturar (nombres repetidos o demasiados).
    NoCapture,
    /// Tampoco empezar, con el documento ya cambiado.
    NoStart,
    /// No se puede seguir (otro tamano, documento oculto).
    Invalid,
    /// El cambio del documento tardo demasiado.
    Timeout,
}
