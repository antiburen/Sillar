//! Formularios de inicio de sesion, registro, cambio de contrasena y direcciones: que es cada
//! campo, que se envio y como se rellena lo que elige el usuario.
//!
//! El motor no guarda ni pide credenciales: avisa al anfitrion de que campo tiene el foco (y que
//! papel juega) y de lo que se envio en un formulario con contrasena. Rellena solo cuando el
//! anfitrion se lo ordena, y solo el formulario del ultimo campo que anuncio.
//!
//! Las heuristicas siguen las de Chrome: primero `autocomplete`, despues el tipo y la posicion de
//! los campos de contrasena y, para direcciones, el nombre, el `id` y el texto de ayuda del campo.

use crate::forms::{self, Kind};
use crate::host::Host;
use crate::page::Doc;
use rsm_dom::{Document, NodeId};
use rsm_gfx::IRect;

pub use rsm_formvalue::autofill::{FieldInfo, FormKind, MAX_VALUE, Role, Submitted, classify, submitted};

/// Campos de un formulario que se examinan.
const MAX_FIELDS: usize = 256;

/// Campo con el foco que se puede rellenar.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FocusedField {
    /// Identificador que el anfitrion devuelve al pedir el relleno.
    pub id: u32,
    pub role: Role,
    /// Caja del campo en pixeles fisicos de la pagina.
    pub rect: IRect,
    pub form: FormKind,
}

/// Estado del autorrelleno de un documento.
#[derive(Default)]
pub(crate) struct State {
    /// Ultimo campo anunciado y su identificador.
    focused: Option<(u32, NodeId)>,
    next: u32,
    /// Ya se aviso al anfitrion de este campo (o de que no hay ninguno).
    reported: Option<Option<NodeId>>,
}

fn lower(s: Option<&str>) -> String {
    s.map(|v| v.trim().to_lowercase()).unwrap_or_default()
}

impl Doc {
    /// Controles rellenables que comparten formulario con `n` (o que no tienen ninguno, si `n`
    /// tampoco), en orden del documento.
    fn autofill_group(&self, anchor: NodeId) -> Vec<NodeId> {
        let doc = self.dom.doc();
        let forms = self.view.shared.forms.borrow();
        let form = forms::owner(doc, anchor);
        doc.descendants(doc.root())
            .filter(|n| matches!(forms.kind(*n), Some(Kind::Text | Kind::Password)) && forms::owner(doc, *n) == form)
            .take(MAX_FIELDS)
            .collect()
    }

    fn field_info(&self, doc: &Document, n: NodeId) -> FieldInfo {
        let forms = self.view.shared.forms.borrow();
        let hints = ["name", "id", "placeholder", "aria-label"].iter().filter_map(|a| doc.attr(n, a)).map(|v| v.to_lowercase()).collect::<Vec<_>>().join(" ");
        FieldInfo { ty: lower(doc.attr(n, "type")), autocomplete: lower(doc.attr(n, "autocomplete")), hints, value: forms.value(doc, n) }
    }

    fn group_roles(&self, nodes: &[NodeId], use_values: bool) -> (Vec<Option<Role>>, Option<FormKind>) {
        let doc = self.dom.doc();
        let infos: Vec<FieldInfo> = nodes.iter().map(|n| self.field_info(doc, *n)).collect();
        classify(&infos, use_values)
    }

    /// Avisa al anfitrion del formulario con contrasena que se va a enviar.
    pub(crate) fn report_submission(&mut self, host: &mut dyn Host, form: NodeId) {
        let doc = self.dom.doc();
        let forms = self.view.shared.forms.borrow();
        let nodes: Vec<NodeId> = doc
            .descendants(doc.root())
            .filter(|n| matches!(forms.kind(*n), Some(Kind::Text | Kind::Password)) && forms::owner(doc, *n) == Some(form))
            .take(MAX_FIELDS)
            .collect();
        drop(forms);
        let infos: Vec<FieldInfo> = nodes.iter().map(|n| self.field_info(doc, *n)).collect();
        if let Some(s) = submitted(&infos) {
            host.form_submitted(s);
        }
    }

    /// Comunica al anfitrion el campo rellenable con el foco, si cambio.
    pub(crate) fn update_autofill_focus(&mut self, host: &mut dyn Host) {
        let focus = self.view.ui.focus.filter(|n| matches!(self.view.shared.forms.borrow().kind(*n), Some(Kind::Text | Kind::Password)));
        if self.input.autofill.reported == Some(focus) {
            return;
        }
        self.input.autofill.reported = Some(focus);
        let field = focus.and_then(|n| {
            let doc = self.dom.doc();
            if forms::disabled(doc, n) || doc.attr(n, "readonly").is_some() {
                return None;
            }
            let group = self.autofill_group(n);
            let (roles, kind) = self.group_roles(&group, false);
            let role = group.iter().position(|g| *g == n).and_then(|i| roles[i])?;
            let r = self.view.layout.bounding_client_rect(n)?;
            let s = self.view.env.px();
            let st = &mut self.input.autofill;
            st.next = st.next.wrapping_add(1).max(1);
            st.focused = Some((st.next, n));
            let rect = IRect::new((r.x * s) as i32, (r.y * s) as i32, (r.w * s).ceil() as i32, (r.h * s).ceil() as i32);
            Some(FocusedField { id: st.next, role, rect, form: kind.unwrap_or(FormKind::Login) })
        });
        if field.is_none() {
            self.input.autofill.focused = None;
        }
        host.autofill_focus(field);
    }

    /// Rellena el formulario del campo `id` con lo que eligio el usuario. Solo vale el ultimo
    /// campo anunciado; cada valor va a los campos de su papel.
    pub(crate) fn autofill(&mut self, id: u32, values: &[(Role, String)]) -> usize {
        let Some((fid, anchor)) = self.input.autofill.focused else { return 0 };
        if fid != id || self.dom.doc().get(anchor).is_none() {
            return 0;
        }
        let group = self.autofill_group(anchor);
        let (roles, _) = self.group_roles(&group, false);
        let mut filled = 0;
        for (n, role) in group.iter().zip(roles) {
            let Some(role) = role else { continue };
            let Some((_, v)) = values.iter().find(|(r, _)| *r == role) else { continue };
            let doc = self.dom.doc();
            if forms::disabled(doc, *n) || doc.attr(*n, "readonly").is_some() {
                continue;
            }
            let v: String = v.chars().filter(|c| !c.is_control()).collect();
            let v = match forms::max_length(doc, *n) {
                Some(m) => v.chars().take(m).collect(),
                None => v,
            };
            let changed = self.view.shared.forms.borrow_mut().get_mut(*n).is_some_and(|c| {
                let changed = c.edit.text() != v;
                c.edit.set(v);
                changed
            });
            if changed {
                self.view.shared.forms.borrow_mut().edited(doc, *n);
                self.view.control_changed(doc, *n);
                self.dispatch(*n, crate::hooks::DomEvent::Simple("input"));
                let n = *n;
                self.js(move |w| w.commit_value(n));
            }
            filled += 1;
        }
        self.view.canvas.stale = true;
        filled
    }
}
