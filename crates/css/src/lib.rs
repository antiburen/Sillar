//! Parser CSS, selectores, cascada y estilos computados.
//!
//! Recorrido habitual del integrador:
//! 1. [`StyleSheet::parse`] por cada hoja y [`StyleEngine::add_sheet`].
//! 2. [`StyleEngine::restyle`] con el [`sillar_dom::Document`] y un [`ElementState`].
//! 3. [`StyleEngine::style`] por cada elemento; los grupos del [`ComputedStyle`] se comparten
//!    con `Rc` entre elementos.
//! 4. Tras cada cambio del DOM, el aviso correspondiente (`attribute_changed`,
//!    `state_changed`, `node_inserted`, `node_removed`...) y de nuevo `restyle`.
#![forbid(unsafe_code)]
#![doc(test(attr(forbid(unsafe_code))))]

// Modulos de los crates de debajo con sus rutas de siempre (`crate::calc`...): la fachada
// reexporta su interfaz publica tal como era antes de la division.
use sillar_css_syntax::{parser, token, util};
use sillar_css_values::{calc, color, context, custom, declaration, device, media, properties, registered, shorthand};
use sillar_selectors::{matching, selector};

mod cascade;
mod cue;
mod engine;
mod hints;
mod page;
pub use sillar_css_syntax::limits;
mod function;
mod scope;
mod shadow;
mod stylesheet;
mod stylist;
mod supports;
mod tree_counts;
pub use sillar_css_values::CornerShape;
pub use sillar_css_values::motion;
pub use sillar_css_values::values;
pub use sillar_css_values::{anchor, position_try};

pub use calc::{CalcNode, LengthPercentage, MathFn};
pub use cascade::AnimatedCustom;
pub use color::{AbsColor, Color, ColorMix, ColorSpace, HueMethod};
pub use context::{FontMetrics, FontMetricsProvider};
pub use cue::CueTarget;
pub use custom::CustomMap;
pub use declaration::{CssWide, DeclId, Declaration, DeclarationBlock, ParseOptions, PropertyId, RawValue, Value};
pub use device::{Contrast, Device, MediaType};
pub use engine::implicit_scope_root;
pub use engine::{HighlightStyle, PriorPseudos, RestyleStats, SheetId, StyleEngine, TransitionName, VisitedColors, interpolate, ua_stylesheets};
pub use hints::{FrameTrack, frameset_template, frameset_tracks};
pub use hints::{picks_by_media, source_admitted};
pub use matching::{ElementState, MatchContext, NoState, StateFlags, VisitedMode, closest, matches, query_selector, query_selector_all};
pub use media::{Cmp, Condition, ContainerCondition, FeatureValue, MediaFeature, MediaList, MediaQuery};
pub use page::PageBox;
pub use properties::*;
pub use registered::{RegisterError, Registration, Registry, Syntax, UrlResolver};
pub use selector::{
    AttrOp, AttrSelector, Combinator, Compound, Nth, NthKind, PseudoClass, PseudoElement, RelativeSelector, Selector, SelectorList, Simple, parse_selector_list,
};
pub use shadow::{name_tree, tree_sees};
pub use shorthand::ShorthandId;
pub use stylesheet::{
    CssError, CssRule, CssType, FontDisplay, FontFaceRule, FontSource, FunctionParameter, FunctionRule, ImportRule, Keyframe, KeyframeOffset, KeyframesRule,
    LayerName, PageRule, PositionTryRule, PropertyRule, RuleContext, ScopeRule, StyleRule, StyleSheet, ViewTransitionRule, has_font_face,
    parse_keyframe_selector, position_try_block, replace_font_face,
};
pub use stylist::Origin;
pub use supports::{supports_condition, supports_declaration};
