//! Como escribe fechas y horas cada idioma.

use crate::{MomentType, read_date, read_month, read_time, read_week};

/// Una parte editable de un campo de fecha u hora.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Part {
    Year,
    Month,
    Week,
    Day,
    Hour,
    Minute,
    Second,
    /// Antes o despues del mediodia.
    Period,
}

/// Un trozo de lo que se ve: una parte o el texto fijo que las separa.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Piece {
    Field(Part),
    Fixed(&'static str),
}

/// Como escribe fechas y horas un idioma.
#[derive(Clone, Copy, Debug)]
pub struct Style {
    /// Orden de dia, mes y año, y lo que va entre ellos.
    order: [Part; 3],
    separator: &'static str,
    /// Reloj de 12 horas.
    pub twelve: bool,
    pub spanish: bool,
    /// Las semanas del calendario empiezan en domingo.
    pub sunday_first: bool,
}

impl Default for Style {
    fn default() -> Style {
        Style::of("en-US")
    }
}

impl Style {
    /// El estilo de una etiqueta de idioma (`es-ES`, `en-US`...). Los que no se conocen, dia,
    /// mes y año con reloj de 24 horas.
    pub fn of(language: &str) -> Style {
        use Part::{Day, Month, Year};
        let tag = language.to_ascii_lowercase();
        let (primary, region) = tag.split_once('-').unwrap_or((&tag, ""));
        let american = primary == "en" && matches!(region, "" | "us" | "ph");
        let (order, separator) = match primary {
            _ if american => ([Month, Day, Year], "/"),
            "ja" | "zh" | "ko" | "hu" | "lt" => ([Year, Month, Day], "/"),
            "de" | "ru" | "pl" | "cs" | "da" | "fi" | "nb" | "tr" | "uk" => ([Day, Month, Year], "."),
            _ => ([Day, Month, Year], "/"),
        };
        let sunday_first = american || matches!(primary, "he" | "ja" | "ko") || matches!(tag.as_str(), "en-ca" | "pt-br" | "zh-tw");
        Style { order, separator, twelve: american, spanish: primary == "es", sunday_first }
    }

    /// Lo que se ve en un campo, de izquierda a derecha.
    pub fn pieces(&self, ty: MomentType, seconds: bool) -> Vec<Piece> {
        use Piece::{Field, Fixed};
        let mut out = Vec::with_capacity(12);
        let date = |out: &mut Vec<Piece>| {
            for (i, part) in self.order.iter().enumerate() {
                if i > 0 {
                    out.push(Fixed(self.separator));
                }
                out.push(Field(*part));
            }
        };
        let time = |out: &mut Vec<Piece>| {
            out.extend([Field(Part::Hour), Fixed(":"), Field(Part::Minute)]);
            if seconds {
                out.extend([Fixed(":"), Field(Part::Second)]);
            }
            if self.twelve {
                out.extend([Fixed(" "), Field(Part::Period)]);
            }
        };
        match ty {
            MomentType::Date => date(&mut out),
            MomentType::Time => time(&mut out),
            MomentType::DateTime => {
                date(&mut out);
                out.push(Fixed(" "));
                time(&mut out);
            }
            MomentType::Month => {
                out.extend([Field(Part::Month), Fixed(if self.spanish { " de " } else { " " }), Field(Part::Year)]);
            }
            MomentType::Week => {
                out.extend([Fixed(self.week_word()), Field(Part::Week), Fixed(", "), Field(Part::Year)]);
            }
        }
        out
    }

    fn week_word(&self) -> &'static str {
        if self.spanish { "Semana " } else { "Week " }
    }

    pub fn month_name(&self, month: u32) -> &'static str {
        const ES: [&str; 12] = ["enero", "febrero", "marzo", "abril", "mayo", "junio", "julio", "agosto", "septiembre", "octubre", "noviembre", "diciembre"];
        const EN: [&str; 12] = ["January", "February", "March", "April", "May", "June", "July", "August", "September", "October", "November", "December"];
        let names = if self.spanish { &ES } else { &EN };
        names[(month.clamp(1, 12) - 1) as usize]
    }

    fn date(&self, value: &str) -> Option<String> {
        let (y, m, d) = read_date(value)?;
        let parts = self.order.map(|p| match p {
            Part::Day => format!("{d:02}"),
            Part::Month => format!("{m:02}"),
            _ => format!("{y:04}"),
        });
        Some(parts.join(self.separator))
    }

    fn time(&self, value: &str) -> Option<String> {
        let t = read_time(value)?;
        let hour = if self.twelve { (t.hour + 11) % 12 + 1 } else { t.hour };
        let mut out = format!("{hour}:{:02}", t.minute);
        if let Some(s) = t.second {
            out.push_str(&format!(":{s:02}"));
            if !t.fraction.is_empty() {
                out.push(if self.spanish { ',' } else { '.' });
                out.push_str(&format!("{:0<3}", t.fraction));
            }
        }
        if self.twelve {
            out.push_str(if t.hour < 12 { " AM" } else { " PM" });
        }
        Some(out)
    }

    /// Un valor (ya saneado) dicho en una frase, como en los mensajes de Chrome.
    pub fn describe(&self, ty: MomentType, value: &str) -> String {
        let said = match ty {
            MomentType::Date => self.date(value),
            MomentType::Time => self.time(value),
            MomentType::DateTime => value.split_once('T').and_then(|(d, t)| Some(format!("{} {}", self.date(d)?, self.time(t)?))),
            MomentType::Month => read_month(value).map(|(y, m)| format!("{}{}{y:04}", self.month_name(m), if self.spanish { " de " } else { " " })),
            MomentType::Week => read_week(value).map(|(y, w)| format!("{}{w:02}, {y:04}", self.week_word())),
        };
        said.unwrap_or_else(|| value.to_string())
    }
}
