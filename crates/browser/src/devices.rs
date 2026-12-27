//! De donde salen los dispositivos del equipo que ven las paginas. En modo de prueba nunca del
//! sistema, que ensenaria avisos suyos y daria la ubicacion del equipo: con `pruebas`, de mentira,
//! y sin ella de ninguna parte.

use sillar_devices::Providers;

pub(crate) fn providers(test: bool) -> Providers {
    if !test {
        return Providers {
            location: sillar_sys_devices::location::system(),
            gamepads: sillar_sys_devices::gamepad::system(),
            sensors: sillar_sys_devices::sensors::system(),
            speech: sillar_sys_devices::speech::system(),
        };
    }
    #[cfg(feature = "pruebas")]
    return Providers {
        location: Some(std::sync::Arc::new(sillar_devices::location::fake::Fake::default())),
        gamepads: Some(fake_pads()),
        sensors: Some(std::sync::Arc::new(fake_sensors())),
        speech: Some(std::sync::Arc::new(sillar_devices::speech::fake::Fake::default())),
    };
    #[cfg(not(feature = "pruebas"))]
    Providers::default()
}

/// Quien arrastra ante el sistema. Sin OLE aun no hay quien lo haga: el navegador de verdad no
/// arrastra; en las pruebas, uno que no sale a Windows.
pub(crate) fn drag(test: bool) -> Option<std::sync::Arc<dyn sillar_drag::Provider>> {
    #[cfg(feature = "pruebas")]
    if test {
        return Some(std::sync::Arc::new(sillar_drag::Fake));
    }
    let _ = test;
    None
}

/// Los mandos de mentira del modo de prueba, que el guion mueve (`mando`).
#[cfg(feature = "pruebas")]
pub(crate) fn fake_pads() -> std::sync::Arc<sillar_devices::gamepad::fake::Fake> {
    static FAKE: std::sync::OnceLock<std::sync::Arc<sillar_devices::gamepad::fake::Fake>> = std::sync::OnceLock::new();
    FAKE.get_or_init(Default::default).clone()
}

/// Los sensores de mentira del modo de prueba: ninguno hasta que el guion lo ponga (`sensor`).
#[cfg(feature = "pruebas")]
pub(crate) fn fake_sensors() -> sillar_devices::sensors::fake::Fake {
    static FAKE: std::sync::OnceLock<sillar_devices::sensors::fake::Fake> = std::sync::OnceLock::new();
    FAKE.get_or_init(Default::default).clone()
}
