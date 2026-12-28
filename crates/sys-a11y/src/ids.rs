//! Los numeros de UI Automation que se usan (`UIAutomationClient.h` y `UIAutomationCoreApi.h`).

pub const PATTERN_INVOKE: i32 = 10000;
pub const PATTERN_VALUE: i32 = 10002;
pub const PATTERN_TOGGLE: i32 = 10015;

pub const EVENT_FOCUS_CHANGED: i32 = 20005;
pub const EVENT_INVOKED: i32 = 20009;

pub const CONTROL_TYPE: i32 = 30003;
pub const LOCALIZED_CONTROL_TYPE: i32 = 30004;
pub const NAME: i32 = 30005;
pub const ACCELERATOR_KEY: i32 = 30006;
pub const HAS_KEYBOARD_FOCUS: i32 = 30008;
pub const IS_KEYBOARD_FOCUSABLE: i32 = 30009;
pub const IS_ENABLED: i32 = 30010;
pub const HELP_TEXT: i32 = 30013;
pub const IS_CONTROL_ELEMENT: i32 = 30016;
pub const IS_CONTENT_ELEMENT: i32 = 30017;
pub const IS_PASSWORD: i32 = 30019;
pub const IS_OFFSCREEN: i32 = 30022;
pub const FRAMEWORK_ID: i32 = 30024;
pub const IS_REQUIRED_FOR_FORM: i32 = 30025;
pub const VALUE_VALUE: i32 = 30045;
pub const TOGGLE_STATE: i32 = 30086;
pub const ARIA_ROLE: i32 = 30101;
pub const ARIA_PROPERTIES: i32 = 30102;
pub const IS_DATA_VALID_FOR_FORM: i32 = 30103;
pub const LIVE_SETTING: i32 = 30135;
pub const POSITION_IN_SET: i32 = 30152;
pub const SIZE_OF_SET: i32 = 30153;
pub const LEVEL: i32 = 30154;
pub const LANDMARK_TYPE: i32 = 30157;
pub const LOCALIZED_LANDMARK_TYPE: i32 = 30158;
pub const FULL_DESCRIPTION: i32 = 30159;
pub const HEADING_LEVEL: i32 = 30173;
pub const IS_DIALOG: i32 = 30174;

pub const BUTTON: i32 = 50000;
pub const CHECKBOX: i32 = 50002;
pub const COMBOBOX: i32 = 50003;
pub const EDIT: i32 = 50004;
pub const HYPERLINK: i32 = 50005;
pub const IMAGE: i32 = 50006;
pub const LIST_ITEM: i32 = 50007;
pub const LIST: i32 = 50008;
pub const MENU: i32 = 50009;
pub const MENU_BAR: i32 = 50010;
pub const MENU_ITEM: i32 = 50011;
pub const PROGRESS_BAR: i32 = 50012;
pub const RADIO_BUTTON: i32 = 50013;
pub const SCROLL_BAR: i32 = 50014;
pub const SLIDER: i32 = 50015;
pub const SPINNER: i32 = 50016;
pub const STATUS_BAR: i32 = 50017;
pub const TAB: i32 = 50018;
pub const TAB_ITEM: i32 = 50019;
pub const TEXT: i32 = 50020;
pub const TOOL_BAR: i32 = 50021;
pub const TOOL_TIP: i32 = 50022;
pub const TREE: i32 = 50023;
pub const TREE_ITEM: i32 = 50024;
pub const GROUP: i32 = 50026;
pub const DATA_GRID: i32 = 50028;
pub const DATA_ITEM: i32 = 50029;
pub const DOCUMENT: i32 = 50030;
pub const PANE: i32 = 50033;
pub const HEADER_ITEM: i32 = 50035;
pub const TABLE: i32 = 50036;
pub const SEPARATOR: i32 = 50038;

pub const LANDMARK_CUSTOM: i32 = 80000;
pub const LANDMARK_FORM: i32 = 80001;
pub const LANDMARK_MAIN: i32 = 80002;
pub const LANDMARK_NAVIGATION: i32 = 80003;
pub const LANDMARK_SEARCH: i32 = 80004;
/// `HeadingLevel_None`; el nivel n es esto mas n, hasta 9.
pub const HEADING_NONE: i32 = 80050;

/// `UiaAppendRuntimeId`.
pub const APPEND_RUNTIME_ID: i32 = 3;
