//! «Guardar como PDF»: el papel, y el archivo en trozos hacia el navegador segun se escribe.

use super::dialogs;
use sillar_engine::{PageBox, PrintError, PrintSetup, PrintedPage};
use sillar_protocol::{Bytes, PageId, ToBrowser};
use std::io::{BufWriter, Write};
use std::time::{SystemTime, UNIX_EPOCH};

const CHUNK: usize = 512 << 10;
/// Margenes de 1 cm, en px CSS.
const MARGIN: f32 = 96.0 / 2.54;
/// Regiones que usan el papel carta.
const LETTER: [&str; 7] = ["US", "CA", "MX", "CO", "CL", "VE", "PH"];

/// El papel: A4, o carta donde se usa, segun la region del primer idioma.
pub(crate) fn setup(languages: &[String], backgrounds: bool) -> PrintSetup {
    let region = languages.first().and_then(|l| l.rsplit_once('-')).map(|l| l.1);
    let (width, height) = if region.is_some_and(|r| LETTER.contains(&r)) { (816.0, 1056.0) } else { (210.0 * MARGIN / 10.0, 297.0 * MARGIN / 10.0) };
    PrintSetup { paper: PageBox { width, height, margin: [MARGIN; 4] }, scale: 1.0, backgrounds }
}

/// Manda como PDF las hojas pedidas de `page` y dice si salio entero.
pub(crate) fn send(page: PageId, pages: Option<Result<Vec<PrintedPage>, PrintError>>, title: &str) {
    let ok = matches!(pages, Some(Ok(pages)) if write(page, &pages, title).is_ok());
    dialogs::send(&ToBrowser::PrintEnd { page, ok });
}

fn write(page: PageId, pages: &[PrintedPage], title: &str) -> Result<(), sillar_print::Error> {
    let now = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_millis() as i64);
    let t = sillar_sys::time::CivilTime::from_ms(now);
    // En UTC: la zona del usuario no sale en el archivo.
    let created = sillar_print::Date { year: t.year as u16, month: t.month, day: t.day, hour: t.hour, minute: t.minute, second: t.second };
    let settings = sillar_print::Settings { title: title.into(), created: Some(created), ..Default::default() };
    let mut writer = sillar_print::Writer::new(BufWriter::with_capacity(CHUNK, Chunks(page)), &settings)?;
    for p in pages {
        writer.page(p, &[], &mut || false)?;
    }
    writer.finish(&mut || false)?;
    Ok(())
}

/// Lo escrito sale en mensajes de `CHUNK` bytes como mucho.
struct Chunks(PageId);

impl Write for Chunks {
    fn write(&mut self, data: &[u8]) -> std::io::Result<usize> {
        let n = data.len().min(CHUNK);
        if n > 0 && !dialogs::send(&ToBrowser::PrintData { page: self.0, data: Bytes(data[..n].to_vec()) }) {
            return Err(std::io::ErrorKind::BrokenPipe.into());
        }
        Ok(n)
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}
