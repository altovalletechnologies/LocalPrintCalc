//! Cotización, formato comercial y datos compatibles con LocalPrintCalc 1.1.
use std::{collections::BTreeMap, fs, path::Path};

use gtk::glib;
use rusqlite::{Connection, OptionalExtension, params};
use rust_decimal::{Decimal as D, RoundingStrategy, prelude::ToPrimitive};
use serde::{Deserialize, Serialize, de::DeserializeOwned};

pub type Fallible<T> = Result<T, String>;
pub type Fields = BTreeMap<String, String>;
pub type Reference = (i64, String);

pub const FIELDS: &[(&str, &str, &str)] = &[
    ("piece", "Nombre de la pieza", ""),
    ("quantity", "Unidades del lote", "1"),
    ("hours", "Horas", "0"),
    ("minutes", "Minutos", "0"),
    ("seconds", "Segundos", "0"),
    ("power", "Consumo promedio (W)", ""),
    ("electricity", "Electricidad (AR$/kWh)", ""),
    ("life", "Vida útil (horas)", ""),
    ("parts", "Repuestos previstos (AR$)", ""),
    ("machine", "Compra de la impresora (AR$)", ""),
    ("risk", "Recargo por fallos (%)", "5"),
    ("extras", "Insumos extra (AR$)", ""),
    ("extras_markup", "Recargo de insumos (%)", "30"),
    ("labor", "Mano de obra (AR$)", ""),
    ("design", "Diseño (AR$)", ""),
    ("finish", "Acabado (AR$)", ""),
    ("pack", "Embalaje (AR$)", ""),
    ("shipping", "Envío (AR$)", ""),
    ("business", "Nombre de tu taller", ""),
    ("customer", "Cliente", ""),
    ("customer_phone", "Teléfono o correo del cliente", ""),
    ("customer_address", "Dirección del cliente", ""),
    ("validity", "Validez (días)", "7"),
    ("delivery", "Plazo para este pedido", ""),
    ("notes", "Nota para el cliente", ""),
    ("factor", "Multiplicador personalizado", "4"),
];
pub const PRINTER_FIELDS: &[&str] = &["power", "life", "parts", "machine"];

#[derive(Clone, Default, Debug, Deserialize, Serialize, PartialEq)]
#[serde(default)]
pub struct Filament {
    pub name: String,
    pub grams: String,
    pub rate: String,
}

#[derive(Clone, Default, Debug, Deserialize, Serialize, PartialEq)]
#[serde(default)]
pub struct Job {
    pub values: Fields,
    pub filaments: Vec<Filament>,
    pub imported: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub commercial: Option<Commercial>,
}
impl Job {
    pub fn value(&self, key: &str) -> &str {
        self.values
            .get(key)
            .map(String::as_str)
            .unwrap_or_else(|| FIELDS.iter().find(|f| f.0 == key).map_or("", |f| f.2))
    }
    pub fn set(&mut self, key: &str, value: impl Into<String>) {
        self.values.insert(key.into(), value.into());
    }
    fn number(&self, key: &str) -> Fallible<D> {
        number(self.value(key)).map_err(|error| {
            let title = FIELDS.iter().find(|f| f.0 == key).map_or(key, |f| f.1);
            format!("{title}. {error}")
        })
    }
    pub fn validate(&mut self) -> Fallible<Totals> {
        let total = calculate(self)?;
        if self.value("piece").is_empty() {
            return Err("Ingresá el nombre de la pieza.".into());
        }
        if ["hours", "minutes", "seconds"]
            .iter()
            .all(|k| self.number(k) == Ok(D::ZERO))
        {
            return Err("Ingresá el tiempo total de impresión.".into());
        }
        if self
            .filaments
            .iter()
            .all(|f| number(&f.grams) == Ok(D::ZERO))
        {
            return Err("Ingresá el peso total de impresión.".into());
        }
        if self
            .filaments
            .iter()
            .any(|f| f.rate.is_empty() && number(&f.grams).is_ok_and(|g| g > D::ZERO))
        {
            return Err("Ingresá el precio por kg de cada filamento usado. Para material sin costo, ingresá 0.".into());
        }
        let days = self.number("validity")?;
        if !days.fract().is_zero() || days > D::from(3650) {
            return Err("Ingresá una validez de 0 a 3650 días.".into());
        }
        self.set("validity", days.trunc().to_string());
        Ok(total)
    }
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
pub struct Commercial {
    pub price: String,
    pub unit: String,
    pub quantity: String,
}
impl Commercial {
    pub fn amounts(&self) -> Fallible<(D, D, u64)> {
        Ok((
            self.price.parse().map_err(err)?,
            self.unit.parse().map_err(err)?,
            self.quantity.parse().map_err(err)?,
        ))
    }
}

#[derive(Clone, Debug)]
pub struct Totals {
    pub lines: [(&'static str, D); 11],
    pub cost: D,
    pub profit: D,
    pub price: D,
    pub unit: D,
    pub quantity: u64,
}
impl Totals {
    pub fn commercial(&self) -> Commercial {
        Commercial {
            price: self.price.to_string(),
            unit: self.unit.to_string(),
            quantity: self.quantity.to_string(),
        }
    }
}

pub fn err(error: impl std::fmt::Display) -> String {
    error.to_string()
}

pub fn number(raw: &str) -> Fallible<D> {
    let raw = raw.trim();
    if raw.is_empty() {
        return Ok(D::ZERO);
    }
    let localized;
    let raw = if raw.contains(',') {
        localized = raw.replace('.', "").replace(',', ".");
        &localized
    } else {
        raw
    };
    let value = raw
        .parse::<D>()
        .or_else(|_| D::from_scientific(raw))
        .map_err(|_| "Ingresá un número válido.".to_string())?;
    if value.is_zero() {
        return Ok(D::ZERO);
    }
    if value.is_sign_negative() || value > D::from(999_999_999_999u64) {
        return Err("Ingresá un número positivo o cero dentro del rango permitido.".into());
    }
    Ok(value)
}

pub fn round_money(value: D) -> D {
    value.round_dp_with_strategy(2, RoundingStrategy::MidpointAwayFromZero)
}
pub fn money(value: D) -> String {
    let fixed = format!("{:.2}", round_money(value));
    let (integer, cents) = fixed.split_once('.').unwrap_or((&fixed, "00"));
    let unsigned = integer.trim_start_matches('-');
    let mut spaced = String::with_capacity(fixed.len() + 8);
    spaced.push_str("AR$ ");
    if integer.starts_with('-') {
        spaced.push('-');
    }
    for (i, digit) in unsigned.chars().enumerate() {
        if i > 0 && (unsigned.len() - i).is_multiple_of(3) {
            spaced.push('.');
        }
        spaced.push(digit);
    }
    spaced.push(',');
    spaced.push_str(cents);
    spaced
}

pub fn calculate(job: &Job) -> Fallible<Totals> {
    let get = |key| job.number(key);
    let range = || "El importe supera el rango admitido.".to_string();
    let div = |a: D, b: D| a.checked_div(b).ok_or_else(range);
    let mul = |a: D, b: D| a.checked_mul(b).ok_or_else(range);
    let add = |a: D, b: D| a.checked_add(b).ok_or_else(range);
    let sum = |parts: &[D]| parts.iter().copied().try_fold(D::ZERO, add);
    let qty = get("quantity")?;
    if qty < D::ONE || !qty.fract().is_zero() {
        return Err("Las unidades del lote deben ser un entero mayor que cero.".into());
    }
    let (hours, minutes, seconds) = (get("hours")?, get("minutes")?, get("seconds")?);
    if minutes >= D::from(60)
        || seconds >= D::from(60)
        || [hours, minutes, seconds]
            .iter()
            .any(|v| !v.fract().is_zero())
    {
        return Err("Usá horas enteras y minutos y segundos de 0 a 59.".into());
    }
    let duration = hours + (minutes * D::from(60) + seconds) / D::from(3600);
    let material = job
        .filaments
        .iter()
        .enumerate()
        .try_fold(D::ZERO, |cost, (i, f)| {
            let grams = number(&f.grams).map_err(|e| format!("Filamento {}. {e}", i + 1))?;
            let rate = number(&f.rate).map_err(|e| format!("Filamento {}. {e}", i + 1))?;
            add(cost, div(mul(grams, rate)?, D::from(1000))?)
        })?;
    let electricity = div(
        mul(mul(get("power")?, get("electricity")?)?, duration)?,
        D::from(1000),
    )?;
    let (parts, machine, life) = (get("parts")?, get("machine")?, get("life")?);
    if life.is_zero() && (!parts.is_zero() || !machine.is_zero()) {
        return Err("Ingresá la vida útil para calcular el desgaste y la amortización.".into());
    }
    let (wear, depreciation) = if life.is_zero() {
        (D::ZERO, D::ZERO)
    } else {
        (
            div(mul(parts, duration)?, life)?,
            div(mul(machine, duration)?, life)?,
        )
    };
    let production = sum(&[material, electricity, wear, depreciation])?;
    let risk = div(mul(production, get("risk")?)?, D::from(100))?;
    let (labor, design, finish, pack) =
        (get("labor")?, get("design")?, get("finish")?, get("pack")?);
    let (extras, shipping, factor) = (get("extras")?, get("shipping")?, get("factor")?);
    if factor < D::ONE {
        return Err("El multiplicador debe ser al menos 1.".into());
    }
    let base = sum(&[production, risk, labor, design, finish, pack])?;
    let extras_sale = mul(extras, D::ONE + get("extras_markup")? / D::from(100))?;
    let cost = sum(&[base, extras, shipping])?;
    let price = round_money(sum(&[mul(base, factor)?, extras_sale, shipping])?);
    let lines = [
        ("Filamento", material),
        ("Electricidad", electricity),
        ("Desgaste y repuestos", wear),
        ("Amortización de la impresora", depreciation),
        ("Recargo por fallos", risk),
        ("Mano de obra", labor),
        ("Diseño", design),
        ("Acabado", finish),
        ("Embalaje", pack),
        ("Insumos", extras),
        ("Envío", shipping),
    ];
    Ok(Totals {
        lines,
        cost,
        price,
        profit: price - cost,
        unit: price / qty,
        quantity: qty.to_u64().ok_or_else(range)?,
    })
}

pub fn today() -> String {
    glib::DateTime::now_local()
        .and_then(|d| d.format("%F"))
        .map(|d| d.to_string())
        .unwrap_or_else(|_| "1970-01-01".into())
}

#[derive(Deserialize, Serialize, Default)]
#[serde(default)]
pub struct Draft {
    pub data: Job,
    pub saved: Option<Reference>,
}

pub struct Store(Connection);
impl Store {
    pub fn open(path: &Path) -> Fallible<Self> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).map_err(err)?;
        }
        let conn = Connection::open(path).map_err(err)?;
        conn.busy_timeout(std::time::Duration::from_secs(4))
            .map_err(err)?;
        conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS records (
            id INTEGER PRIMARY KEY, kind TEXT NOT NULL, name TEXT NOT NULL, day TEXT NOT NULL,
            payload TEXT NOT NULL, UNIQUE(kind, name) ON CONFLICT ABORT);
            CREATE TABLE IF NOT EXISTS quotes (
            id INTEGER PRIMARY KEY AUTOINCREMENT, day TEXT NOT NULL, payload TEXT NOT NULL);",
        )
        .map_err(err)?;
        Ok(Self(conn))
    }
    pub fn get<T: DeserializeOwned>(&self, kind: &str, name: &str) -> Fallible<Option<T>> {
        let value: Option<String> = self
            .0
            .query_row(
                "SELECT payload FROM records WHERE kind=?1 AND name=?2",
                params![kind, name],
                |row| row.get(0),
            )
            .optional()
            .map_err(err)?;
        value
            .map(|data| serde_json::from_str(&data).map_err(err))
            .transpose()
    }
    pub fn save<T: Serialize + ?Sized>(&self, kind: &str, name: &str, value: &T) -> Fallible<()> {
        let value = serde_json::to_string(value).map_err(err)?;
        self.0
            .execute(
                "INSERT INTO records(kind,name,day,payload) VALUES(?1,?2,?3,?4)
            ON CONFLICT(kind,name) DO UPDATE SET day=excluded.day,payload=excluded.payload",
                params![kind, name, today(), value],
            )
            .map_err(err)?;
        Ok(())
    }
    pub fn list<T: DeserializeOwned>(&self, kind: &str) -> Fallible<Vec<(String, T)>> {
        let mut stmt = self
            .0
            .prepare("SELECT name,payload FROM records WHERE kind=?1 ORDER BY name COLLATE NOCASE")
            .map_err(err)?;
        let rows = stmt
            .query_map([kind], |r| {
                Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
            })
            .map_err(err)?;
        rows.map(|r| {
            let (name, value) = r.map_err(err)?;
            Ok((name, serde_json::from_str(&value).map_err(err)?))
        })
        .collect()
    }
    pub fn names(&self, kind: &str) -> Fallible<Vec<String>> {
        let mut stmt = self
            .0
            .prepare("SELECT name FROM records WHERE kind=?1 ORDER BY name COLLATE NOCASE")
            .map_err(err)?;
        let rows = stmt.query_map([kind], |r| r.get(0)).map_err(err)?;
        rows.map(|r| r.map_err(err)).collect()
    }
    pub fn quote(&self, job: &Job, commercial: Commercial) -> Fallible<Reference> {
        let mut job = job.clone();
        job.commercial = Some(commercial);
        let day = today();
        self.0
            .execute(
                "INSERT INTO quotes(day,payload) VALUES(?1,?2)",
                params![day, serde_json::to_string(&job).map_err(err)?],
            )
            .map_err(err)?;
        Ok((self.0.last_insert_rowid(), day))
    }
    pub fn history(&self) -> Fallible<Vec<(Reference, Job)>> {
        let mut stmt = self
            .0
            .prepare("SELECT id,day,payload FROM quotes ORDER BY id DESC")
            .map_err(err)?;
        let rows = stmt
            .query_map([], |r| Ok(((r.get(0)?, r.get(1)?), r.get::<_, String>(2)?)))
            .map_err(err)?;
        rows.map(|r| {
            let (id, value) = r.map_err(err)?;
            Ok((id, serde_json::from_str(&value).map_err(err)?))
        })
        .collect()
    }
    pub fn remove(&self, kind: &str, name: &str) -> Fallible<()> {
        self.0
            .execute(
                "DELETE FROM records WHERE kind=?1 AND name=?2",
                params![kind, name],
            )
            .map_err(err)?;
        Ok(())
    }
    pub fn remove_quote(&self, id: i64) -> Fallible<()> {
        self.0
            .execute("DELETE FROM quotes WHERE id=?1", [id])
            .map_err(err)?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reference_quote_and_argentine_currency() {
        let mut job = Job::default();
        for (key, value) in [
            ("hours", "5"),
            ("minutes", "30"),
            ("power", "270"),
            ("electricity", "300"),
            ("life", "4320"),
            ("parts", "150000"),
        ] {
            job.set(key, value);
        }
        job.filaments.push(Filament {
            name: "PLA".into(),
            grams: "25".into(),
            rate: "25.000,00".into(),
        });
        let total = calculate(&job).unwrap();
        assert_eq!(money(total.price), "AR$ 5.298,18");
        assert_eq!(money(total.cost), "AR$ 1.324,55");
        assert_eq!(money(number("-0,00").unwrap()), "AR$ 0,00");
        assert!(number("NaN").is_err());
        assert!(number("1000000000000").is_err());
    }

    #[test]
    #[ignore = "requiere una base y casos generados con LocalPrintCalc 1.1"]
    fn legacy_python_compatibility() {
        let fixture = std::path::PathBuf::from(std::env::var_os("LOCALPRINTCALC_FIXTURE").unwrap());
        let data: serde_json::Value =
            serde_json::from_slice(&fs::read(fixture.join("parity.json")).unwrap()).unwrap();
        for case in data.as_array().unwrap() {
            let job: Job = serde_json::from_value(case["job"].clone()).unwrap();
            let total = calculate(&job).unwrap();
            let expected = &case["expected"];
            for (key, value) in [
                ("cost", total.cost),
                ("price", total.price),
                ("unit", total.unit),
                ("profit", total.profit),
            ] {
                assert_eq!(
                    money(value),
                    expected[key].as_str().unwrap(),
                    "{key} for {job:?}"
                );
            }
            for ((_, value), expected) in total
                .lines
                .iter()
                .zip(expected["lines"].as_array().unwrap())
            {
                assert_eq!(money(*value), expected.as_str().unwrap());
            }
        }
        let store = Store::open(&fixture.join("taller-3d/taller.sqlite3")).unwrap();
        let mut history = store.history().unwrap();
        let ((id, _), job) = history.remove(0);
        assert_eq!(id, 1);
        assert_eq!(job.value("customer"), "Inés Giménez");
        assert!(
            store
                .get::<Fields>("printer", "Mi impresora")
                .unwrap()
                .is_some()
        );
        assert!(
            store
                .get::<Fields>("material", "PLA verde")
                .unwrap()
                .is_some()
        );
        assert!(
            store
                .get::<Job>("product", "Soporte articulado")
                .unwrap()
                .is_some()
        );
        assert!(store.get::<Draft>("settings", "draft").unwrap().is_some());
        let template: crate::pdf::Template = store.get("settings", "pdf").unwrap().unwrap();
        assert!(!template.logo.is_empty());
        let pdf = crate::pdf::export(
            &job,
            job.commercial.as_ref().unwrap(),
            "2027-01-01",
            id,
            &template,
        )
        .unwrap();
        fs::write(fixture.join("rust.pdf"), pdf).unwrap();
        let plates = crate::orca::read(&fixture.join("verified.gcode.3mf")).unwrap();
        assert_eq!(plates.len(), 2);
        assert_eq!(plates[0].0, "Placa 1");
        let code = crate::orca::read(&fixture.join("verified.gcode")).unwrap();
        assert_eq!(plates[1].1, code[0].1);
    }
}
