//! Tipos publicos de ventanas y eventos: los de `sillar_desktop::window`, iguales en todos los sistemas.

pub use sillar_desktop::window::{
    AccessibilityHook, AccessibilityRequest, Backdrop, Cursor, Event, Frame, FrameOptions, HitArea, HitTestConfig, Image, KeyEvent, MAX_HIT_REGIONS,
    MAX_SURFACE_SIDE, MIN_TIMER, Modifiers, MouseButton, Rect, SizeState, TimerId, WindowAttributes, WindowEvent, WindowId, vk,
};
