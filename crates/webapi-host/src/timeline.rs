//! Lineas de tiempo de desplazamiento y de vista tal como cruzan entre los guiones y el motor.

use sillar_css::values::{RangeBound, TimelineAxis, ViewInset};
use sillar_dom::NodeId;

/// Una linea de desplazamiento o de vista: la de un `ScrollTimeline` o un `ViewTimeline`, o la que
/// sigue una animacion de CSS.
#[derive(Clone, PartialEq, Debug)]
pub enum TimelineRef {
    /// La caja que se desplaza y el eje; sin caja, inactiva.
    Scroll(Option<NodeId>, TimelineAxis),
    /// La caja que se mira mientras su contenedor se desplaza.
    View(NodeId, TimelineAxis, ViewInset),
}

/// `rangeStart` y `rangeEnd`, o `animation-range-start` y `-end`.
pub type TimelineRange = [RangeBound; 2];

/// Desde donde cuenta una animacion ligada, en fracciones de la linea entera.
#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub enum LinkClock {
    /// El principio de su tramo, o el final si va hacia atras (web-animations-2 2.3.7.1).
    #[default]
    Auto,
    /// Su `startTime`.
    Start(f32),
    /// Detenida: su tiempo actual.
    Hold(f32),
}

/// Donde esta una linea y donde cae en ella un tramo, en fracciones de la linea entera.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct TimelinePosition {
    pub now: f32,
    pub range: (f32, f32),
    /// En una linea de vista, los desplazamientos (en px) de su 0 % y su 100 %.
    pub cover: Option<(f32, f32)>,
}

#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub struct TimelineSample {
    /// La caja que se desplaza.
    pub source: Option<NodeId>,
    /// `None` si la linea no esta activa.
    pub position: Option<TimelinePosition>,
}

/// La linea que un script pone a una de sus animaciones. Los tiempos del efecto van entonces en
/// fracciones de su tramo.
#[derive(Clone, PartialEq, Debug)]
pub struct ScriptLink {
    pub timeline: TimelineRef,
    pub range: TimelineRange,
    pub clock: LinkClock,
}

/// Lo que se cuenta a los scripts de una animacion de CSS ligada.
#[derive(Clone, PartialEq, Debug)]
pub struct CssLink {
    /// `None` si la linea no esta activa.
    pub position: Option<TimelinePosition>,
    pub clock: LinkClock,
    pub range: TimelineRange,
    /// La duracion del efecto es `auto`: sale de repartir su tramo.
    pub shared_out: bool,
}
