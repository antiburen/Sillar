//! Identidad que anuncia el navegador: el agente de usuario de la cabecera `User-Agent` y de
//! `navigator` (ventanas y workers), si existe `window.chrome` y las Client Hints de agente de
//! usuario (`Sec-CH-UA*` y `navigator.userAgentData`).
//!
//! Por defecto: el agente de Chrome con el nombre de Sillar al final, `window.chrome` con lo que trae Chrome y sin Client Hints (ver
//! [`default_client_hints`]). Las opciones ocultas
//! `--ua=chrome|propio|minimo|hibrido`, `--window-chrome=si|no` y
//! `--client-hints=sillar|sillar-chromium|no` sirven para medir que hacen las webs con cada identidad:
//! el navegador usa lo mismo en su red y se lo pasa a los renderers por el entorno, asi que todas
//! las superficies dicen lo mismo.

use std::ffi::OsString;

// Lo que tambien lee el renderer (entorno y Client Hints) vive en `sillar-renderer`.
pub use sillar_renderer::identity::{ClientHints, ENV_CLIENT_HINTS, ENV_USER_AGENT, ENV_WINDOW_CHROME, apply_in_renderer, platform_version};

/// Client Hints de la red con estas marcas: las mismas versiones que ve `navigator.userAgentData`
/// en el renderer, y la misma `platformVersion` (de este Windows).
pub fn net_client_hints(h: ClientHints) -> sillar_net::ClientHints {
    let full = h.brands().iter().map(|(b, _, f)| format!("\"{b}\";v=\"{f}\"")).collect::<Vec<_>>().join(", ");
    sillar_net::ClientHints {
        brands: h.header(),
        full_version_list: full,
        full_version: format!("{}.0.0.0", sillar_url::ua::CHROME_MAJOR),
        platform_version: sillar_renderer::identity::platform_version().to_string(),
    }
}

/// Client Hints que van con este agente de usuario si no se pidieron otras. Con el de por defecto
/// (y con el de Chrome), ninguna de momento: con la marca Sillar alguna web grande (Reddit) pide demostrar
/// que se es humano, y sin ellas no. Con los agentes que se piden para medir, su marca: con el
/// hibrido, Sillar y Chromium; con el propio, solo Sillar. Con el minimo, que no es de navegador de
/// escritorio, ninguna.
pub fn default_client_hints(ua: Option<UaVariant>) -> Option<ClientHints> {
    match ua {
        None | Some(UaVariant::Chrome) | Some(UaVariant::Minimal) => None,
        Some(UaVariant::Hybrid) => Some(ClientHints::WithChromium),
        Some(UaVariant::Own) => Some(ClientHints::Own),
    }
}

/// Agente de usuario que se anuncia.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UaVariant {
    /// El de Chrome (reducido), sin el nombre de Sillar.
    Chrome,
    /// Con la forma de los de escritorio, pero diciendo que es Sillar y sin `Chrome/` ni `Safari/`.
    Own,
    /// Solo el nombre y la version.
    Minimal,
    /// El de por defecto: el de Chrome con `Sillar/` al final, como hacen Edge (`Edg/`) y Opera
    /// (`OPR/`). Pedido aqui, con las Client Hints de [`default_client_hints`].
    Hybrid,
}

impl UaVariant {
    pub fn parse(s: &str) -> Option<UaVariant> {
        match s {
            "chrome" => Some(UaVariant::Chrome),
            "propio" => Some(UaVariant::Own),
            "minimo" => Some(UaVariant::Minimal),
            "hibrido" => Some(UaVariant::Hybrid),
            _ => None,
        }
    }

    pub fn user_agent(self) -> String {
        let v = env!("CARGO_PKG_VERSION");
        match self {
            UaVariant::Chrome => sillar_url::ua::CHROME_USER_AGENT.into(),
            UaVariant::Own => format!("Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Sillar/{v}"),
            UaVariant::Minimal => format!("Sillar/{v}"),
            UaVariant::Hybrid => sillar_net::default_user_agent(),
        }
    }
}

/// Variables de entorno de los renderers para esta identidad (vacio si no se pidio nada).
pub fn renderer_env(ua: Option<UaVariant>, window_chrome: Option<bool>, hints: Option<ClientHints>) -> Vec<(OsString, OsString)> {
    let mut env = Vec::new();
    if let Some(u) = ua {
        env.push((ENV_USER_AGENT.into(), u.user_agent().into()));
    }
    if let Some(on) = window_chrome {
        env.push((ENV_WINDOW_CHROME.into(), if on { "1" } else { "0" }.into()));
    }
    if let Some(h) = hints {
        env.push((ENV_CLIENT_HINTS.into(), if h == ClientHints::Own { "sillar" } else { "sillar-chromium" }.into()));
    }
    env
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn client_hints_follow_the_user_agent() {
        assert_eq!(default_client_hints(None), None);
        assert_eq!(default_client_hints(Some(UaVariant::Chrome)), None);
        assert_eq!(default_client_hints(Some(UaVariant::Hybrid)), Some(ClientHints::WithChromium));
        assert_eq!(default_client_hints(Some(UaVariant::Own)), Some(ClientHints::Own));
        assert_eq!(default_client_hints(Some(UaVariant::Minimal)), None);
        // Las de la opcion mandan; `--client-hints=no` las quita.
        let o = crate::app::parse_args(&["--ua=hibrido".into(), "--client-hints=no".into()]);
        assert_eq!(o.effective_client_hints(), None);
        let o = crate::app::parse_args(&["--client-hints=sillar".into()]);
        assert_eq!(o.effective_client_hints(), Some(ClientHints::Own));
        let o = crate::app::parse_args(&["--client-hints=no".into()]);
        assert_eq!(o.effective_client_hints(), None);
        assert_eq!(crate::app::parse_args(&[]).effective_client_hints(), None);
    }

    #[test]
    fn variants_are_coherent() {
        let v = env!("CARGO_PKG_VERSION");
        let chrome = UaVariant::parse("chrome").unwrap().user_agent();
        assert!(chrome.ends_with(" Safari/537.36"), "{chrome}");
        let own = UaVariant::parse("propio").unwrap().user_agent();
        assert_eq!(own, format!("Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Sillar/{v}"));
        assert!(!own.contains("Chrome/") && !own.contains("Safari/"));
        assert_eq!(UaVariant::parse("minimo").unwrap().user_agent(), format!("Sillar/{v}"));
        assert_eq!(UaVariant::parse("hibrido").unwrap().user_agent(), format!("{chrome} Sillar/{}.0.0.0", sillar_net::CHROME_MAJOR));
        assert_eq!(UaVariant::Hybrid.user_agent(), sillar_net::default_user_agent());
        assert_eq!(UaVariant::parse("otro"), None);
        assert!(renderer_env(None, None, None).is_empty());
        let env = renderer_env(Some(UaVariant::Minimal), Some(true), Some(ClientHints::Own));
        assert_eq!(
            env,
            vec![(ENV_USER_AGENT.into(), format!("Sillar/{v}").into()), (ENV_WINDOW_CHROME.into(), "1".into()), (ENV_CLIENT_HINTS.into(), "sillar".into())]
        );
    }

    /// Con la version 159 la marca GREASE y el orden coinciden con los de Chrome 159
    /// (`"Google Chrome";v="159", "Not/A)Brand";v="8", "Chromium";v="159"`), con Sillar en el
    /// lugar de la marca del producto.
    #[test]
    fn brands_follow_chromium() {
        assert_eq!(sillar_net::CHROME_MAJOR, 159, "revisar las marcas esperadas al cambiar de version");
        let v = env!("CARGO_PKG_VERSION");
        let major = v.split('.').next().unwrap();
        assert_eq!(ClientHints::Own.header(), format!("\"Sillar\";v=\"{major}\", \"Not/A)Brand\";v=\"8\""));
        assert_eq!(ClientHints::WithChromium.header(), format!("\"Sillar\";v=\"{major}\", \"Not/A)Brand\";v=\"8\", \"Chromium\";v=\"159\""));
        let full: Vec<String> = ClientHints::WithChromium.brands().into_iter().map(|b| b.2).collect();
        assert_eq!(full, vec![v.to_string(), "8.0.0.0".into(), "159.0.0.0".into()]);
        assert_eq!(ClientHints::parse("sillar"), Some(ClientHints::Own));
        assert_eq!(ClientHints::parse("sillar-chromium"), Some(ClientHints::WithChromium));
        assert_eq!(ClientHints::parse("chrome"), None);
    }

    #[test]
    fn hidden_options() {
        let args = |a: &[&str]| crate::app::parse_args(&a.iter().map(|s| s.to_string()).collect::<Vec<_>>());
        let o = args(&[]);
        assert_eq!((o.user_agent, o.window_chrome, o.client_hints), (None, None, None));
        let o = args(&["--ua=propio", "--window-chrome=si", "--client-hints=sillar"]);
        assert_eq!((o.user_agent, o.window_chrome, o.client_hints), (Some(UaVariant::Own), Some(true), Some(ClientHints::Own)));
        let o = args(&["--ua=hibrido", "--window-chrome=no", "--client-hints=sillar-chromium"]);
        assert_eq!((o.user_agent, o.window_chrome, o.client_hints), (Some(UaVariant::Hybrid), Some(false), Some(ClientHints::WithChromium)));
        let o = args(&["--ua=firefox", "--window-chrome=quiza", "--client-hints=google"]);
        assert_eq!((o.user_agent, o.window_chrome, o.client_hints), (None, None, None));
    }
}
