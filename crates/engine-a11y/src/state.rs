//! Los estados de cada nodo (WAI-ARIA, HTML-AAM, ARIA in HTML). Donde el control nativo ya dice
//! algo (marcado, elegido, abierto, desactivado...), lo de ARIA no lo contradice.

use crate::Query;
use crate::place::Place;
use crate::util::{html, input_type, is_true, words};
use sillar_a11y::{Current, HasPopup, Invalid, Live, Role, Sort, States};
use sillar_css::StateFlags;
use sillar_css::values::Display;
use sillar_dom::{Element, NodeId};
use sillar_editing::forms::{Kind, choices};

/// La primera ficha de un atributo, en minusculas.
pub(crate) fn token(e: &Element, name: &str) -> Option<String> {
    let t = words(e.attr(name)?).next()?;
    Some(sillar_a11y::limits::clip(t, 32).to_ascii_lowercase())
}

/// Los campos en los que `readonly` y `required` dicen algo.
fn typed(e: &Element) -> bool {
    match &*html(e) {
        "textarea" => true,
        "input" => !matches!(&*input_type(e), "hidden" | "range" | "color" | "checkbox" | "radio" | "file" | "submit" | "reset" | "button" | "image"),
        _ => false,
    }
}

/// `aria-live` o el que trae el papel; `None` si no es una region viva.
pub(crate) fn live(e: &Element, role: Role) -> Option<Live> {
    match token(e, "aria-live").as_deref() {
        Some("polite") => Some(Live::Polite),
        Some("assertive") => Some(Live::Assertive),
        Some("off") => Some(Live::Off),
        _ => match role {
            Role::Alert => Some(Live::Assertive),
            Role::Status | Role::Log => Some(Live::Polite),
            _ => None,
        },
    }
}

impl Query<'_> {
    /// Si la opcion nativa `n` esta elegida; las de cada `<select>` se miran una vez.
    fn option_chosen(&mut self, n: NodeId) -> Option<bool> {
        let doc = self.src.doc;
        let select = doc.ancestors(n).take(3).find(|&a| doc.element(a).is_some_and(|e| e.is_html("select")))?;
        let forms = self.src.forms;
        let chosen = self.chosen.entry(select).or_insert_with(|| {
            let list = choices(doc, select);
            forms.selected(doc, select, &list).iter().map(|&i| list[i].node).collect()
        });
        Some(chosen.contains(&n))
    }

    pub(crate) fn states(&mut self, n: NodeId, e: &Element, role: Role, place: Place) -> States {
        use Role as R;
        let doc = self.src.doc;
        let tag = &*html(e);
        let mut s = States::default();
        let mut set = |on: bool, f: States| {
            if on {
                s |= f;
            }
        };
        set(self.focusable(n), States::FOCUSABLE);
        let control = matches!(tag, "input" | "button" | "select" | "textarea");
        let native_disabled = match tag {
            _ if control => e.attr("disabled").is_some() || self.fieldsets.borrow_mut().disable(doc, n),
            "fieldset" | "optgroup" => e.attr("disabled").is_some(),
            "option" => e.attr("disabled").is_some() || doc.get(n).and_then(|x| x.parent()).is_some_and(|p| doc.attr(p, "disabled").is_some()),
            _ => false,
        };
        let disabled = native_disabled || is_true(e, "aria-disabled") || place.aria_disabled && self.focusable(n);
        set(disabled, States::DISABLED);
        let readonly = typed(e) && e.attr("readonly").is_some();
        set(!disabled && (readonly || is_true(e, "aria-readonly")), States::READONLY);
        let required =
            (typed(e) || tag == "select" || tag == "input" && matches!(&*input_type(e), "checkbox" | "radio" | "file")) && e.attr("required").is_some();
        set(required || is_true(e, "aria-required"), States::REQUIRED);
        set(is_true(e, "aria-busy"), States::BUSY);
        set(is_true(e, "aria-atomic") || matches!(role, R::Alert | R::Status) && e.attr("aria-atomic").is_none(), States::ATOMIC);
        let modal = self.src.modal == Some(n) || matches!(role, R::Dialog | R::AlertDialog) && is_true(e, "aria-modal");
        set(modal, States::MODAL);

        // Marcado, pulsado y elegido.
        let kind = if tag == "input" { input_type(e) } else { String::new() };
        let toggle = matches!(&*kind, "checkbox" | "radio");
        let aria_checked = token(e, "aria-checked");
        if toggle && !matches!(role, R::Button) {
            set(true, States::CHECKABLE);
            let script = self.src.forms.flags(doc, n, &Default::default());
            let mixed = kind == "checkbox" && role != R::Switch && script.contains(StateFlags::INDETERMINATE);
            set(mixed, States::MIXED);
            set(!mixed && self.src.forms.checked(doc, n), States::CHECKED);
        } else if matches!(role, R::Checkbox | R::Radio | R::Switch | R::MenuItemCheckbox | R::MenuItemRadio)
            || matches!(role, R::Option | R::TreeItem) && aria_checked.is_some()
        {
            set(true, States::CHECKABLE);
            set(aria_checked.as_deref() == Some("true"), States::CHECKED);
            set(aria_checked.as_deref() == Some("mixed") && matches!(role, R::Checkbox | R::MenuItemCheckbox), States::MIXED);
        }
        if role == R::Button
            && let Some(p) = token(e, "aria-pressed").filter(|p| matches!(&**p, "true" | "false" | "mixed"))
        {
            set(true, States::PRESSABLE);
            set(p == "true", States::PRESSED);
            set(p == "mixed", States::MIXED);
        }
        let native_option = if tag == "option" { self.option_chosen(n) } else { None };
        if let Some(on) = native_option {
            set(true, States::SELECTABLE);
            set(on, States::SELECTED);
        } else if matches!(role, R::Option | R::Tab | R::Row | R::GridCell | R::TreeItem | R::ColumnHeader | R::RowHeader) {
            let said = token(e, "aria-selected").filter(|v| v == "true" || v == "false");
            set(said.is_some() || matches!(role, R::Option | R::Tab), States::SELECTABLE);
            set(said.as_deref() == Some("true"), States::SELECTED);
        }
        let multiple = tag == "select" && e.attr("multiple").is_some();
        set(multiple || tag != "select" && is_true(e, "aria-multiselectable"), States::MULTISELECTABLE);

        // Abierto o cerrado.
        let details =
            (role == R::Summary).then(|| doc.get(n).and_then(|x| x.parent()).filter(|&p| doc.element(p).is_some_and(|p| p.is_html("details")))).flatten();
        let expanded = if let Some(d) = details {
            Some(doc.attr(d, "open").is_some())
        } else if let Some(&popover) = self.index.invokes.get(&n) {
            // Un popover cerrado no se pinta.
            Some(self.src.styles.style(popover).is_some_and(|s| s.layout.display != Display::None))
        } else {
            token(e, "aria-expanded").and_then(|v| match &*v {
                "true" => Some(true),
                "false" => Some(false),
                _ => None,
            })
        };
        if let Some(open) = expanded {
            set(true, States::EXPANDABLE);
            set(open, States::EXPANDED);
        }

        // Edicion.
        let text_field = typed(e) && !matches!(self.src.forms.kind(n), Some(Kind::Moment(_)));
        set(tag == "textarea" || role == R::TextBox && is_true(e, "aria-multiline"), States::MULTILINE);
        let content_editable = e.attr("contenteditable").is_some_and(|v| !v.eq_ignore_ascii_case("false"));
        set(!disabled && !readonly && (text_field || content_editable), States::EDITABLE);

        // `aria-sort`, `aria-haspopup`, `aria-autocomplete`, `aria-current` e invalidez.
        let suggests = self.index.suggests.contains(&n);
        let popup = match token(e, "aria-haspopup").as_deref() {
            Some("true" | "menu") => HasPopup::Menu,
            Some("listbox") => HasPopup::ListBox,
            Some("tree") => HasPopup::Tree,
            Some("grid") => HasPopup::Grid,
            Some("dialog") => HasPopup::Dialog,
            _ if suggests => HasPopup::ListBox,
            _ => HasPopup::No,
        };
        let current = match token(e, "aria-current").as_deref() {
            None | Some("false") => Current::No,
            Some("page") => Current::Page,
            Some("step") => Current::Step,
            Some("location") => Current::Location,
            Some("date") => Current::Date,
            Some("time") => Current::Time,
            Some(_) => Current::True,
        };
        let sort = match token(e, "aria-sort").as_deref() {
            Some("ascending") => Sort::Ascending,
            Some("descending") => Sort::Descending,
            Some("other") => Sort::Other,
            _ => Sort::No,
        };
        use sillar_a11y::Autocomplete as A;
        let autocomplete = match token(e, "aria-autocomplete").as_deref() {
            _ if suggests => A::List,
            Some("inline") => A::Inline,
            Some("list") => A::List,
            Some("both") => A::Both,
            _ => A::No,
        };
        let flags = if control { self.src.forms.flags(doc, n, &Default::default()) } else { StateFlags::NONE };
        let invalid = if flags.contains(StateFlags::INVALID) && flags.contains(StateFlags::USER_INTERACTED) {
            Invalid::True
        } else {
            match token(e, "aria-invalid").as_deref() {
                None | Some("false") => Invalid::No,
                Some("grammar") => Invalid::Grammar,
                Some("spelling") => Invalid::Spelling,
                Some(_) => Invalid::True,
            }
        };
        s.with_has_popup(popup)
            .with_current(current)
            .with_sort(sort)
            .with_autocomplete(autocomplete)
            .with_invalid(invalid)
            .with_live(live(e, role).unwrap_or_default())
    }
}
