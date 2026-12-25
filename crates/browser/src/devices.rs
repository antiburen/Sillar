//! De donde salen los dispositivos del equipo que ven las paginas. En modo de prueba nunca del
//! sistema, que ensenaria avisos suyos y daria la ubicacion del equipo: con `pruebas`, de mentira,
//! y sin ella de ninguna parte.

use rsm_devices::Providers;

pub(crate) fn providers(test: bool) -> Providers {
    if !test {
        return Providers {
            location: rsm_sys::location::system(),
            gamepads: rsm_sys::gamepad::system(),
            sensors: rsm_sys::sensors::system(),
            speech: rsm_sys::speech::system(),
        };
    }
    #[cfg(feature = "pruebas")]
    return Providers {
        location: Some(std::sync::Arc::new(rsm_devices::location::fake::Fake::default())),
        gamepads: Some(fake_pads()),
        sensors: Some(std::sync::Arc::new(fake_sensors())),
        speech: Some(std::sync::Arc::new(rsm_devices::speech::fake::Fake::default())),
    };
    #[cfg(not(feature = "pruebas"))]
    Providers::default()
}

/// Quien arrastra ante el sistema. Sin OLE aun no hay quien lo haga: el navegador de verdad no
/// arrastra; en las pruebas, uno que no sale a Windows.
pub(crate) fn drag(test: bool) -> Option<std::sync::Arc<dyn rsm_drag::Provider>> {
    #[cfg(feature = "pruebas")]
    if test {
        return Some(std::sync::Arc::new(rsm_drag::Fake));
    }
    let _ = test;
    None
}

/// Los mandos de mentira del modo de prueba, que el guion mueve (`mando`).
#[cfg(feature = "pruebas")]
pub(crate) fn fake_pads() -> std::sync::Arc<rsm_devices::gamepad::fake::Fake> {
    static FAKE: std::sync::OnceLock<std::sync::Arc<rsm_devices::gamepad::fake::Fake>> = std::sync::OnceLock::new();
    FAKE.get_or_init(Default::default).clone()
}

/// Los sensores de mentira del modo de prueba: ninguno hasta que el guion lo ponga (`sensor`).
#[cfg(feature = "pruebas")]
pub(crate) fn fake_sensors() -> rsm_devices::sensors::fake::Fake {
    static FAKE: std::sync::OnceLock<rsm_devices::sensors::fake::Fake> = std::sync::OnceLock::new();
    FAKE.get_or_init(Default::default).clone()
}
