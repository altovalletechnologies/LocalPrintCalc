//! Plantilla A4 compartida por Cairo PDF y la vista previa de GTK.
use std::io::Cursor;

use base64::{Engine, engine::general_purpose::STANDARD};
use cairo::{Context, FontSlant, FontWeight, Format, ImageSurface, PdfMetadata, PdfSurface};
use gtk::{gdk, glib};
use serde::{Deserialize, Serialize};

use crate::core::{Commercial, Fallible, Job, err, money, round_money};

pub const PALETTES: &[&str] = &["Arena", "Verde", "Azul", "Grafito"];
const MONTHS: &[&str] = &[
    "enero",
    "febrero",
    "marzo",
    "abril",
    "mayo",
    "junio",
    "julio",
    "agosto",
    "septiembre",
    "octubre",
    "noviembre",
    "diciembre",
];

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
#[serde(default)]
pub struct Template {
    pub title: String,
    pub business: String,
    pub tagline: String,
    pub delivery: String,
    pub conditions: String,
    pub payment: String,
    pub contact: String,
    pub palette: String,
    pub logo: String,
}
impl Default for Template {
    fn default() -> Self {
        Self {
            title: "Presupuesto".into(),
            business: String::new(),
            tagline: String::new(),
            delivery: String::new(),
            conditions: String::new(),
            payment: String::new(),
            contact: String::new(),
            palette: "Arena".into(),
            logo: String::new(),
        }
    }
}

type Color = (f64, f64, f64);
const INK: Color = (0.105, 0.108, 0.108);
const MUTED: Color = (0.31, 0.30, 0.29);
const LINE: Color = (0.88, 0.86, 0.83);
const ARENA: (Color, Color) = ((0.36, 0.24, 0.23), (0.955, 0.929, 0.897));

#[derive(Clone, Copy)]
enum Face {
    Sans,
    Bold,
    Serif,
}
struct Sheet<'a>(&'a Context);
impl Sheet<'_> {
    fn rect(&self, x: f64, y: f64, w: f64, h: f64, color: Color) -> Fallible<()> {
        let cr = self.0;
        cr.set_source_rgb(color.0, color.1, color.2);
        cr.rectangle(x, y, w, h);
        cr.fill().map_err(err)
    }
    fn font(&self, size: f64, face: Face) {
        let family = if matches!(face, Face::Serif) {
            "DejaVu Serif"
        } else {
            "DejaVu Sans"
        };
        let weight = if matches!(face, Face::Bold) {
            FontWeight::Bold
        } else {
            FontWeight::Normal
        };
        self.0.select_font_face(family, FontSlant::Normal, weight);
        self.0.set_font_size(size);
    }
    fn measure(&self, text: &str) -> Fallible<f64> {
        self.0
            .text_extents(text)
            .map(|e| e.x_advance())
            .map_err(err)
    }
    fn text(
        &self,
        value: &str,
        position: (f64, f64),
        style: (f64, Color, Face),
        width: f64,
        right: bool,
    ) -> Fallible<()> {
        let value = value
            .replace('\0', "")
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ");
        let (size, color, face) = style;
        self.font(size, face);
        let measured = self.measure(&value)?;
        if measured > width {
            self.font(size * width / measured, face);
        }
        let (x, y) = position;
        self.0
            .move_to(if right { x - self.measure(&value)? } else { x }, y);
        self.0.set_source_rgb(color.0, color.1, color.2);
        self.0.show_text(&value).map_err(err)
    }
    fn wrapped(
        &self,
        value: &str,
        position: (f64, f64),
        width: f64,
        rows: usize,
        mut size: f64,
        color: Color,
    ) -> Fallible<()> {
        let value = value.replace('\0', "");
        let mut paragraphs: Vec<String> = value
            .lines()
            .filter(|p| !p.trim().is_empty())
            .map(String::from)
            .collect();
        if paragraphs.len() > rows {
            let last = paragraphs.split_off(rows - 1).join(" · ");
            paragraphs.push(last);
        }
        let lines = loop {
            self.font(size, Face::Sans);
            let mut lines = Vec::new();
            for paragraph in &paragraphs {
                let mut line = String::new();
                for mut word in paragraph.split_whitespace() {
                    while self.measure(word)? > width {
                        if !line.is_empty() {
                            lines.push(std::mem::take(&mut line));
                        }
                        let mut split = word.len();
                        while self.measure(&word[..split])? > width {
                            split = word[..split]
                                .char_indices()
                                .next_back()
                                .map_or(0, |(i, _)| i);
                        }
                        if split == 0 {
                            break;
                        }
                        lines.push(word[..split].into());
                        word = &word[split..];
                    }
                    let candidate = if line.is_empty() {
                        word.into()
                    } else {
                        format!("{line} {word}")
                    };
                    if !line.is_empty() && self.measure(&candidate)? > width {
                        lines.push(std::mem::take(&mut line));
                        line = word.into();
                    } else {
                        line = candidate;
                    }
                }
                if !line.is_empty() {
                    lines.push(line);
                }
            }
            if lines.len() <= rows {
                break lines;
            }
            size *= 0.91;
        };
        for (i, line) in lines.iter().enumerate() {
            self.text(
                line,
                (position.0, position.1 + i as f64 * 13.),
                (size, color, Face::Sans),
                width,
                false,
            )?;
        }
        Ok(())
    }
}

fn use_default<'a>(value: &'a str, fallback: &'a str) -> &'a str {
    if value.is_empty() { fallback } else { value }
}
fn date_label(day: &str) -> String {
    let mut parts = day.split('-');
    let year = parts.next().unwrap_or("");
    let month = parts.next().and_then(|m| m.parse::<usize>().ok());
    let number = parts.next().and_then(|d| d.parse::<u8>().ok());
    match (
        month
            .and_then(|m| m.checked_sub(1))
            .and_then(|m| MONTHS.get(m)),
        number,
    ) {
        (Some(month), Some(number)) => format!("{number} de {month} de {year}"),
        _ => day.into(),
    }
}

fn draw(
    cr: &Context,
    job: &Job,
    commercial: &Commercial,
    day: &str,
    reference: &str,
    template: &Template,
) -> Fallible<()> {
    use Face::{Bold, Sans, Serif};
    let (price, unit, quantity) = commercial.amounts()?;
    let (accent, tint) = match template.palette.as_str() {
        "Verde" => ((0.11, 0.32, 0.28), (0.898, 0.944, 0.918)),
        "Azul" => ((0.13, 0.27, 0.44), (0.902, 0.935, 0.970)),
        "Grafito" => ((0.18, 0.20, 0.23), (0.924, 0.930, 0.939)),
        _ => ARENA,
    };
    let sheet = Sheet(cr);
    let text = |value: &str, x, y, size, color, face, width| {
        sheet.text(value, (x, y), (size, color, face), width, false)
    };
    let right = |value: &str, x, y, size, color, face, width| {
        sheet.text(value, (x, y), (size, color, face), width, true)
    };
    sheet.rect(0., 0., 595., 842., (0.998, 0.994, 0.985))?;
    sheet.rect(0., 0., 17., 842., tint)?;
    sheet.rect(17., 0., 2., 842., accent)?;
    text(
        use_default(&template.title, "Presupuesto"),
        51.,
        95.,
        38.,
        accent,
        Serif,
        315.,
    )?;
    text(
        &format!("{reference}   /   {}", date_label(day)),
        53.,
        124.,
        10.,
        MUTED,
        Sans,
        307.,
    )?;

    let business = use_default(&template.business, job.value("business"));
    let logo = !template.logo.is_empty();
    if logo || !business.is_empty() || !template.tagline.is_empty() {
        sheet.rect(384., 47., 162., 114., tint)?;
        if logo {
            let png = STANDARD.decode(&template.logo).map_err(err)?;
            let img = ImageSurface::create_from_png(&mut Cursor::new(png)).map_err(err)?;
            let (w, h) = (f64::from(img.width()), f64::from(img.height()));
            let scale = (132. / w).min(56. / h);
            cr.save().map_err(err)?;
            cr.translate(465. - w * scale / 2., 57. + (56. - h * scale) / 2.);
            cr.scale(scale, scale);
            cr.set_source_surface(&img, 0., 0.).map_err(err)?;
            cr.paint().map_err(err)?;
            cr.restore().map_err(err)?;
        }
        text(
            business,
            398.,
            if logo { 132. } else { 97. },
            13.,
            accent,
            Bold,
            134.,
        )?;
        text(
            &template.tagline,
            398.,
            if logo { 148. } else { 117. },
            9.,
            MUTED,
            Sans,
            134.,
        )?;
    }
    text("Cliente", 53., 203., 18., accent, Serif, 310.)?;
    text(
        use_default(job.value("customer"), "Consumidor final"),
        53.,
        227.,
        12.,
        INK,
        Bold,
        310.,
    )?;
    text(
        job.value("customer_phone"),
        53.,
        246.,
        10.,
        MUTED,
        Sans,
        315.,
    )?;
    text(
        job.value("customer_address"),
        53.,
        261.,
        10.,
        MUTED,
        Sans,
        315.,
    )?;
    text("VIGENCIA", 398., 204., 9., accent, Bold, 146.)?;
    text(
        &format!(
            "{} días desde la emisión",
            use_default(job.values.get("validity").map_or("", String::as_str), "0")
        ),
        398.,
        226.,
        10.,
        MUTED,
        Sans,
        146.,
    )?;

    let approximate = round_money(unit).checked_mul(quantity.into()) != Some(price);
    sheet.rect(53., 297., 493., 34., tint)?;
    text("Descripción", 66., 319., 11., accent, Serif, 216.)?;
    right("Unid.", 335., 319., 10., accent, Sans, 57.)?;
    right(
        if approximate {
            "Precio unit.*"
        } else {
            "Precio unit."
        },
        433.,
        319.,
        10.,
        accent,
        Sans,
        93.,
    )?;
    right("Importe", 533., 319., 10., accent, Sans, 94.)?;
    sheet.wrapped(job.value("piece"), (66., 351.), 216., 2, 11., INK)?;
    right(&quantity.to_string(), 335., 351., 10., INK, Sans, 57.)?;
    right(&money(unit), 433., 351., 10., INK, Sans, 93.)?;
    right(&money(price), 533., 351., 10., INK, Sans, 94.)?;
    sheet.rect(53., 375., 493., 1., LINE)?;
    if approximate {
        text(
            "* Precio unitario redondeado",
            66.,
            390.,
            8.,
            MUTED,
            Sans,
            216.,
        )?;
    }
    sheet.rect(274., 423., 272., 60., tint)?;
    text("TOTAL", 287., 449., 12., accent, Bold, 70.)?;
    text("Pesos argentinos", 287., 466., 8., MUTED, Sans, 80.)?;
    right(&money(price), 533., 461., 20., INK, Bold, 170.)?;

    let mut y = 501.;
    for (title, content, rows) in [
        (
            "Plazo de entrega",
            use_default(job.value("delivery"), &template.delivery),
            2,
        ),
        ("Forma de pago y condiciones", &template.conditions, 3),
        ("Observaciones", job.value("notes"), 4),
    ] {
        if content.trim().is_empty() {
            continue;
        }
        text(title, 53., y, 10., accent, Bold, 487.)?;
        sheet.wrapped(content, (53., y + 16.), 487., rows, 10., MUTED)?;
        y += 20. + rows as f64 * 13.;
    }
    sheet.rect(19., 704., 576., 138., tint)?;
    let blocks: Vec<_> = [
        ("Información para el pago", &template.payment),
        ("Datos de contacto", &template.contact),
    ]
    .into_iter()
    .filter(|(_, s)| !s.trim().is_empty())
    .collect();
    for (i, (title, content)) in blocks.iter().enumerate() {
        let x = 53. + i as f64 * 249.;
        text(title, x, 733., 11., accent, Bold, 232.)?;
        sheet.wrapped(
            content,
            (x, 754.),
            if blocks.len() > 1 { 232. } else { 486. },
            4,
            9.,
            MUTED,
        )?;
    }
    text(reference, 53., 824., 8., MUTED, Sans, 100.)?;
    right("1 / 1", 546., 824., 8., MUTED, Sans, 100.)?;
    Ok(())
}

pub fn export(
    job: &Job,
    result: &Commercial,
    day: &str,
    id: i64,
    template: &Template,
) -> Fallible<Vec<u8>> {
    let surface = PdfSurface::for_stream(595., 842., Vec::<u8>::new()).map_err(err)?;
    let reference = format!("P-{id:04}");
    surface
        .set_metadata(PdfMetadata::Title, &format!("Presupuesto {reference}"))
        .map_err(err)?;
    {
        let cr = Context::new(&surface).map_err(err)?;
        draw(&cr, job, result, day, &reference, template)?;
        cr.show_page().map_err(err)?;
    }
    surface
        .finish_output_stream()
        .map_err(err)?
        .downcast::<Vec<u8>>()
        .map(|bytes| *bytes)
        .map_err(|_| "No se pudo finalizar el PDF.".into())
}

pub fn preview(
    job: &Job,
    result: &Commercial,
    day: &str,
    reference: &str,
    template: &Template,
) -> Fallible<gdk::MemoryTexture> {
    let surface = ImageSurface::create(Format::ARgb32, 1190, 1684).map_err(err)?;
    {
        let cr = Context::new(&surface).map_err(err)?;
        cr.scale(2., 2.);
        draw(&cr, job, result, day, reference, template)?;
    }
    let stride = surface.stride();
    let pixels = surface.take_data().map_err(err)?;
    let bytes = glib::Bytes::from_owned(pixels);
    #[cfg(target_endian = "little")]
    let format = gdk::MemoryFormat::B8g8r8a8Premultiplied;
    #[cfg(target_endian = "big")]
    let format = gdk::MemoryFormat::A8r8g8b8Premultiplied;
    Ok(gdk::MemoryTexture::new(
        1190,
        1684,
        format,
        &bytes,
        stride as usize,
    ))
}

pub fn filename(value: &str) -> String {
    let clean: String = value
        .chars()
        .filter(|c| c.is_alphanumeric() || matches!(c, '_' | ' ' | '-'))
        .collect::<String>()
        .trim()
        .chars()
        .take(60)
        .collect();
    if clean.is_empty() {
        "pieza".into()
    } else {
        clean
    }
}
