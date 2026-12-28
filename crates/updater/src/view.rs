//! Lo que la interfaz ensena: el estado y sus textos.

use sillar_strings as s;

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum Status {
    /// Sin claves, sin ser de publicacion o en modo de prueba: no busca.
    #[default]
    NotThisVersion,
    /// Las actualizaciones llegan con el sistema.
    System,
    /// Aun no se ha buscado.
    NotYet,
    /// Apagado y sin nada reciente que decir.
    Off,
    Checking,
    UpToDate,
    Available {
        version: String,
        urgent: bool,
    },
    /// El ultimo intento no trajo un manifiesto que valga.
    Failed,
    /// Treinta dias sin uno.
    Stale,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct View {
    pub status: Status,
    /// Hay boton e interruptor que valgan.
    pub can_check: bool,
    /// El interruptor.
    pub enabled: bool,
    /// Ensenar el aviso de la primera vez.
    pub notice: bool,
    /// Adonde lleva «Obtener».
    pub web: String,
}

impl Default for View {
    fn default() -> View {
        View { status: Status::default(), can_check: false, enabled: false, notice: false, web: crate::WEB.into() }
    }
}

impl View {
    /// La linea de estado de los ajustes.
    pub fn status_text(&self) -> String {
        let text: &str = match &self.status {
            Status::NotThisVersion => s::UPDATE_NOT_THIS_VERSION,
            Status::System => s::UPDATE_SYSTEM,
            Status::NotYet => s::UPDATE_NOT_YET,
            Status::Off => s::UPDATE_OFF,
            Status::Checking => s::UPDATE_CHECKING,
            Status::UpToDate => s::UPDATE_UP_TO_DATE,
            Status::Available { version, urgent } => return s::update_available(version, *urgent),
            Status::Failed => s::UPDATE_FAILED,
            Status::Stale => s::UPDATE_STALE,
        };
        text.to_string()
    }

    /// La entrada del menu, si la hay, y si lleva a la web (si no, a los ajustes).
    pub fn menu_item(&self) -> Option<(String, bool)> {
        match &self.status {
            Status::Available { version, urgent } => Some((s::update_menu(version, *urgent), true)),
            Status::Stale => Some((self.status_text(), false)),
            _ => None,
        }
    }

    /// El punto del boton del menu: solo con algo que hacer; `true`, urgente.
    pub fn dot(&self) -> Option<bool> {
        match self.status {
            Status::Available { urgent, .. } => Some(urgent),
            _ => None,
        }
    }
}
