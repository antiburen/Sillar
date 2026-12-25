//! Heuristicas de autorrelleno: que papel juega cada campo de un formulario (inicio de sesion,
//! registro, cambio de contrasena y direcciones) y que se envio. Sin DOM: recibe lo que hay en los
//! atributos y el valor de cada campo.
//!
//! Siguen las de Chrome: primero `autocomplete`, despues el tipo y la posicion de los campos de
//! contrasena y, para direcciones, el nombre, el `id` y el texto de ayuda del campo.

/// Longitud maxima de un usuario o una contrasena que se anuncia.
pub const MAX_VALUE: usize = 1024;
/// Papel de un campo para el autorrelleno.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Role {
    Username,
    CurrentPassword,
    NewPassword,
    FullName,
    GivenName,
    FamilyName,
    Email,
    Tel,
    Organization,
    Street,
    City,
    Region,
    PostalCode,
    Country,
}

impl Role {
    pub fn is_password(self) -> bool {
        matches!(self, Role::CurrentPassword | Role::NewPassword)
    }
    pub fn is_credential(self) -> bool {
        matches!(self, Role::Username | Role::CurrentPassword | Role::NewPassword)
    }
}

/// Clase de formulario con contrasena.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FormKind {
    Login,
    Signup,
    /// Contrasena actual y nueva.
    Change,
}

/// Lo que se envio en un formulario con contrasena.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Submitted {
    pub kind: FormKind,
    pub username: String,
    /// La contrasena que vale a partir de ahora (la nueva en registro y cambio).
    pub password: String,
    /// La anterior en un cambio de contrasena; vacia en los demas.
    pub old_password: String,
}

/// Lo que el clasificador necesita de cada campo.
#[derive(Clone, Debug, Default)]
pub struct FieldInfo {
    /// `type` en minusculas.
    pub ty: String,
    /// `autocomplete` en minusculas.
    pub autocomplete: String,
    /// Nombre, `id`, `placeholder` y `aria-label`, en minusculas.
    pub hints: String,
    pub value: String,
}

impl FieldInfo {
    fn is_password(&self) -> bool {
        self.ty == "password"
    }
    fn is_texty(&self) -> bool {
        matches!(self.ty.as_str(), "" | "text" | "email" | "tel" | "search" | "url")
    }
    /// Ultimo token de `autocomplete` que no es de seccion ni de envio.
    fn token(&self) -> &str {
        self.autocomplete
            .split_ascii_whitespace()
            .rfind(|t| !t.starts_with("section-") && !matches!(*t, "shipping" | "billing" | "home" | "work" | "mobile" | "fax" | "pager"))
            .unwrap_or("")
    }
}

fn any(h: &str, words: &[&str]) -> bool {
    words.iter().any(|w| h.contains(w))
}

/// Papel de un campo de direccion o datos personales; `None` si no lo parece o si es de pago.
fn address_role(f: &FieldInfo) -> Option<Role> {
    let t = f.token();
    if t.starts_with("cc-") || any(&f.hints, &["card", "tarjeta", "cvv", "cvc", "iban", "cuenta"]) {
        return None;
    }
    let by_token = match t {
        "name" => Some(Role::FullName),
        "given-name" => Some(Role::GivenName),
        "family-name" => Some(Role::FamilyName),
        "email" => Some(Role::Email),
        "tel" | "tel-national" => Some(Role::Tel),
        "organization" => Some(Role::Organization),
        "street-address" | "address-line1" => Some(Role::Street),
        "address-level2" => Some(Role::City),
        "address-level1" => Some(Role::Region),
        "postal-code" => Some(Role::PostalCode),
        "country" | "country-name" => Some(Role::Country),
        "off" => return None,
        "" => None,
        _ => return None,
    };
    if by_token.is_some() {
        return by_token;
    }
    if !f.is_texty() {
        return None;
    }
    if f.ty == "email" {
        return Some(Role::Email);
    }
    if f.ty == "tel" {
        return Some(Role::Tel);
    }
    let h = f.hints.as_str();
    if h.is_empty() || any(h, &["search", "buscar", "captcha", "user", "usuario", "login", "coupon", "cupon", "promo"]) {
        return None;
    }
    Some(if any(h, &["e-mail", "email", "correo"]) {
        Role::Email
    } else if any(h, &["phone", "tel", "movil", "móvil", "mobile"]) {
        Role::Tel
    } else if any(h, &["postal", "zip", "codigo postal", "código postal", "postcode"]) {
        Role::PostalCode
    } else if any(h, &["country", "pais", "país"]) {
        Role::Country
    } else if any(h, &["city", "ciudad", "localidad", "municipio", "town"]) {
        Role::City
    } else if any(h, &["provincia", "state", "region", "región", "county"]) {
        Role::Region
    } else if any(h, &["address", "direcci", "calle", "street", "domicilio"]) {
        Role::Street
    } else if any(h, &["company", "empresa", "organi"]) {
        Role::Organization
    } else if any(h, &["surname", "apellido", "last-name", "last_name", "lastname", "family"]) {
        Role::FamilyName
    } else if any(h, &["first-name", "first_name", "firstname", "given"]) {
        Role::GivenName
    } else if any(h, &["name", "nombre"]) {
        Role::FullName
    } else {
        return None;
    })
}

/// Papeles de los campos de un formulario (en el mismo orden) y su clase, si tiene contrasena.
/// `use_values` decide con los valores escritos (al enviar) ademas de los atributos.
pub fn classify(fields: &[FieldInfo], use_values: bool) -> (Vec<Option<Role>>, Option<FormKind>) {
    let mut roles: Vec<Option<Role>> = vec![None; fields.len()];
    let pw: Vec<usize> = (0..fields.len()).filter(|&i| fields[i].is_password()).collect();
    if pw.is_empty() {
        for (i, f) in fields.iter().enumerate() {
            roles[i] = address_role(f);
        }
        return (roles, None);
    }
    // Contrasenas: primero lo que declara la pagina.
    let new_hint = |f: &FieldInfo| any(&f.hints, &["new", "nueva", "nuevo", "confirm", "repe", "again", "verif", "registr", "signup", "sign-up", "create"]);
    let old_hint = |f: &FieldInfo| any(&f.hints, &["old", "current", "actual", "anterior"]);
    let declared = |i: usize| match fields[i].token() {
        "new-password" => Some(Role::NewPassword),
        "current-password" => Some(Role::CurrentPassword),
        _ => None,
    };
    if pw.iter().all(|&i| declared(i).is_some()) {
        for &i in &pw {
            roles[i] = declared(i);
        }
    } else {
        match pw.len() {
            1 => {
                let i = pw[0];
                roles[i] = declared(i).or(Some(if new_hint(&fields[i]) && !old_hint(&fields[i]) { Role::NewPassword } else { Role::CurrentPassword }));
            }
            2 => {
                let (a, b) = (pw[0], pw[1]);
                let same = use_values && !fields[a].value.is_empty() && fields[a].value == fields[b].value;
                let pair = if same || (!old_hint(&fields[a]) && !use_values) || (!old_hint(&fields[a]) && fields[a].value == fields[b].value) {
                    (Role::NewPassword, Role::NewPassword)
                } else {
                    (Role::CurrentPassword, Role::NewPassword)
                };
                roles[a] = declared(a).or(Some(pair.0));
                roles[b] = declared(b).or(Some(pair.1));
            }
            _ => {
                for (k, &i) in pw.iter().enumerate() {
                    roles[i] = declared(i).or(Some(if k == 0 { Role::CurrentPassword } else { Role::NewPassword }));
                }
            }
        }
    }
    // Usuario: el declarado o el ultimo campo de texto antes de la primera contrasena.
    let first_pw = pw[0];
    let declared_user = (0..fields.len())
        .find(|&i| !fields[i].is_password() && matches!(fields[i].token(), "username" | "email") && (!use_values || !fields[i].value.is_empty()));
    let before = (0..first_pw).rev().filter(|&i| {
        fields[i].is_texty() && fields[i].token() != "off" && address_role(&fields[i]).is_none_or(|r| matches!(r, Role::Email | Role::Tel | Role::FullName))
    });
    let user = declared_user.or_else(|| {
        let mut b = before.clone();
        if use_values { b.find(|&i| !fields[i].value.trim().is_empty()) } else { b.next() }
    });
    if let Some(u) = user {
        roles[u] = Some(Role::Username);
    }
    let has_new = roles.contains(&Some(Role::NewPassword));
    let has_cur = roles.contains(&Some(Role::CurrentPassword));
    let kind = match (has_cur, has_new) {
        (true, true) => FormKind::Change,
        (false, true) => FormKind::Signup,
        _ => FormKind::Login,
    };
    (roles, Some(kind))
}

/// Lo que se envia en un formulario, a partir de sus campos.
pub fn submitted(fields: &[FieldInfo]) -> Option<Submitted> {
    let (roles, kind) = classify(fields, true);
    let kind = kind?;
    let find = |r: Role| roles.iter().position(|x| *x == Some(r)).map(|i| fields[i].value.clone());
    let username = find(Role::Username).unwrap_or_default().trim().to_string();
    let (password, old_password) = match kind {
        FormKind::Login => (find(Role::CurrentPassword)?, String::new()),
        FormKind::Signup => (find(Role::NewPassword)?, String::new()),
        FormKind::Change => (find(Role::NewPassword)?, find(Role::CurrentPassword).unwrap_or_default()),
    };
    if password.is_empty() || password.len() > MAX_VALUE || username.len() > MAX_VALUE || old_password.len() > MAX_VALUE {
        return None;
    }
    // En un cambio, la confirmacion distinta de la nueva es un error del usuario: no se guarda.
    if kind == FormKind::Change || kind == FormKind::Signup {
        let news: Vec<&String> = roles.iter().zip(fields).filter(|(r, _)| **r == Some(Role::NewPassword)).map(|(_, f)| &f.value).collect();
        if news.iter().any(|v| **v != password) {
            return None;
        }
    }
    Some(Submitted { kind, username, password, old_password })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn f(ty: &str, ac: &str, hints: &str, value: &str) -> FieldInfo {
        FieldInfo { ty: ty.into(), autocomplete: ac.into(), hints: hints.into(), value: value.into() }
    }

    #[test]
    fn login_form() {
        let fields = [f("text", "", "q buscar", ""), f("email", "", "correo", "ana@example.org"), f("password", "", "clave", "secreta")];
        let (roles, kind) = classify(&fields, false);
        assert_eq!(kind, Some(FormKind::Login));
        assert_eq!(roles, vec![None, Some(Role::Username), Some(Role::CurrentPassword)]);
        let s = submitted(&fields).unwrap();
        assert_eq!((s.kind, s.username.as_str(), s.password.as_str()), (FormKind::Login, "ana@example.org", "secreta"));
    }

    #[test]
    fn signup_with_confirmation_and_declared_roles() {
        let fields = [f("text", "username", "usuario", "ana"), f("password", "new-password", "", "Nueva-1"), f("password", "new-password", "", "Nueva-1")];
        let (roles, kind) = classify(&fields, false);
        assert_eq!(kind, Some(FormKind::Signup));
        assert_eq!(roles[1], Some(Role::NewPassword));
        assert_eq!(submitted(&fields).unwrap().password, "Nueva-1");
        // Confirmacion distinta: no se ofrece guardar.
        let bad = [f("text", "username", "", "ana"), f("password", "new-password", "", "a"), f("password", "new-password", "", "b")];
        assert!(submitted(&bad).is_none());
        // Sin `autocomplete`, dos contrasenas iguales son un registro.
        let plain = [f("text", "", "user", "ana"), f("password", "", "pass", "x1"), f("password", "", "pass2", "x1")];
        assert_eq!(classify(&plain, true).1, Some(FormKind::Signup));
    }

    #[test]
    fn change_password() {
        let fields = [f("password", "", "contraseña actual", "vieja"), f("password", "", "nueva", "nueva"), f("password", "", "repetir", "nueva")];
        let s = submitted(&fields).unwrap();
        assert_eq!((s.kind, s.password.as_str(), s.old_password.as_str(), s.username.as_str()), (FormKind::Change, "nueva", "vieja", ""));
    }

    #[test]
    fn empty_or_huge_passwords_are_not_reported() {
        assert!(submitted(&[f("text", "", "u", "ana"), f("password", "", "", "")]).is_none());
        assert!(submitted(&[f("text", "", "u", "ana"), f("password", "", "", &"x".repeat(MAX_VALUE + 1))]).is_none());
        assert!(submitted(&[f("text", "", "u", "ana")]).is_none());
    }

    #[test]
    fn address_fields_without_payment_cards() {
        let fields = [
            f("text", "given-name", "", ""),
            f("text", "", "apellidos", ""),
            f("text", "", "direccion", ""),
            f("text", "", "codigo postal", ""),
            f("text", "cc-number", "numero", ""),
            f("text", "", "numero de tarjeta", ""),
            f("tel", "", "x", ""),
            f("text", "off", "nombre", ""),
        ];
        let (roles, kind) = classify(&fields, false);
        assert_eq!(kind, None);
        assert_eq!(roles, vec![Some(Role::GivenName), Some(Role::FamilyName), Some(Role::Street), Some(Role::PostalCode), None, None, Some(Role::Tel), None]);
    }
}
