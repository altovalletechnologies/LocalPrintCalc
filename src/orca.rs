//! Lectura de estimaciones de OrcaSlicer sin extraer archivos al disco.
use crate::core::{Fallible, err, number};
use regex::Regex;
use rust_decimal::{Decimal, prelude::ToPrimitive};
use serde_json::Value;
use std::{
    collections::BTreeMap,
    fs::File,
    io::{BufRead, BufReader, Read},
    path::Path,
    sync::LazyLock,
};
use zip::ZipArchive;

const MAX_GCODE: u64 = 512 * 1024 * 1024;
const MAX_STATS: u64 = 2 * 1024 * 1024;
const METADATA_MISSING: &str = "El archivo no contiene el tiempo y el peso estimados. Ingresalos a mano o exportá el G-code laminado desde OrcaSlicer.";

static DURATION: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^(?:(\d+)d\s*)?(?:(\d+)h\s*)?(?:(\d+)m\s*)?(?:(\d+)s)?\s*$").unwrap()
});
static PLATE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)^Metadata/plate_(\d+)\.(gcode|statistics\.json)$").unwrap());
static METADATA: LazyLock<[Regex; 5]> = LazyLock::new(|| {
    [
        r"(?i)\btotal estimated time:\s*([^;]+)",
        r"(?i)\bestimated printing time\s*\(normal mode\)\s*=\s*([^;]+)",
        r"(?i)\bmodel printing time:\s*([^;]+)",
        r"(?i)(?:^|;)\s*filament used\s*\[g\]\s*=\s*([^;]+)",
        r"(?i)\btotal filament used\s*\[g\]\s*=\s*([^;]+)",
    ]
    .map(|pattern| Regex::new(pattern).unwrap())
});

#[derive(Clone, Debug, PartialEq)]
pub struct Estimate {
    pub seconds: u64,
    pub weights: Vec<(i64, Decimal)>,
}
pub type Plates = Vec<(String, Estimate)>;

fn duration(input: &str) -> Fallible<u64> {
    let bad_time = || "No se pudo leer el tiempo estimado.".to_string();
    let captures = DURATION.captures(input).ok_or_else(bad_time)?;
    (1..=4)
        .zip([86400, 3600, 60, 1])
        .try_fold(0u64, |total, (group, factor)| {
            let part = captures
                .get(group)
                .map_or(Ok(0u64), |m| m.as_str().parse())
                .map_err(|_| bad_time())?;
            part.checked_mul(factor)
                .and_then(|v| total.checked_add(v))
                .ok_or_else(bad_time)
        })
}

fn checked(seconds: u64, mut weights: Vec<(i64, Decimal)>) -> Fallible<Estimate> {
    weights.retain(|(_, value)| *value > Decimal::ZERO);
    if seconds == 0 || weights.is_empty() {
        return Err("El archivo debe contener un tiempo y un peso mayores que cero.".into());
    }
    Ok(Estimate { seconds, weights })
}

fn gcode(source: impl Read) -> Fallible<Estimate> {
    let mut reader = BufReader::with_capacity(64 * 1024, source.take(MAX_GCODE + 1));
    let mut line = Vec::new();
    let mut length = 0u64;
    let mut found: [Option<String>; 5] = Default::default();
    loop {
        line.clear();
        let read = reader.read_until(b'\n', &mut line).map_err(err)?;
        if read == 0 {
            break;
        }
        length += read as u64;
        if length > MAX_GCODE {
            return Err("El archivo supera el tamaño admitido (512 MiB).".into());
        }
        if line.iter().find(|c| !c.is_ascii_whitespace()) != Some(&b';') {
            continue;
        }
        let text = String::from_utf8_lossy(&line);
        for (index, pattern) in METADATA.iter().enumerate() {
            if let Some(captures) = pattern.captures(text.trim()) {
                found[index] = Some(captures[1].trim().into());
            }
        }
    }
    let time = found[..3]
        .iter()
        .flatten()
        .find(|s| !s.is_empty())
        .ok_or(METADATA_MISSING)?;
    let weights = found[3..]
        .iter()
        .flatten()
        .find(|s| !s.is_empty())
        .ok_or(METADATA_MISSING)?;
    let weights = weights
        .split(',')
        .enumerate()
        .map(|(i, weight)| Ok((i as i64 + 1, number(weight)?)))
        .collect::<Fallible<Vec<_>>>()?;
    checked(duration(time)?, weights)
}

fn stats(mut source: impl Read) -> Fallible<Estimate> {
    let mut bytes = Vec::new();
    source
        .by_ref()
        .take(MAX_STATS + 1)
        .read_to_end(&mut bytes)
        .map_err(err)?;
    if bytes.len() as u64 > MAX_STATS {
        return Err("El archivo supera el tamaño admitido.".into());
    }
    let data: Value = serde_json::from_slice(&bytes).map_err(err)?;
    let dec = |value: &Value| match value {
        Value::String(s) => number(s),
        Value::Number(n) => number(&n.to_string()),
        _ => Err("Las estadísticas de la placa no contienen un número válido.".into()),
    };
    let seconds = dec(&data["time"])?
        .trunc()
        .to_u64()
        .ok_or("El tiempo de la placa supera el rango admitido.")?;
    let rows = data["filaments"]
        .as_array()
        .ok_or("Las estadísticas no contienen filamentos.")?;
    let weights = rows
        .iter()
        .map(|row| {
            let id = row["id"]
                .as_i64()
                .or_else(|| row["id"].as_str().and_then(|s| s.parse().ok()))
                .ok_or("No se pudo leer el número de filamento.")?;
            Ok((id, dec(&row["weight"])?))
        })
        .collect::<Fallible<Vec<_>>>()?;
    checked(seconds, weights)
}

pub fn read(path: &Path) -> Fallible<Plates> {
    let input = File::open(path).map_err(err)?;
    if !path
        .extension()
        .is_some_and(|value| value.eq_ignore_ascii_case("3mf"))
    {
        if input.metadata().map_err(err)?.len() > MAX_GCODE {
            return Err("El archivo supera el tamaño admitido (512 MiB).".into());
        }
        return Ok(vec![("Archivo".into(), gcode(input)?)]);
    }
    let mut archive = ZipArchive::new(input).map_err(err)?;
    let mut plates: BTreeMap<u32, (Option<usize>, Option<usize>)> = BTreeMap::new();
    for i in 0..archive.len() {
        let member = archive.by_index_raw(i).map_err(err)?;
        if let Some(parts) = PLATE.captures(member.name()) {
            let index = parts[1].parse::<u32>().map_err(err)?;
            let entry = plates.entry(index).or_default();
            if parts[2].eq_ignore_ascii_case("gcode") {
                entry.1 = Some(i);
            } else {
                entry.0 = Some(i);
            }
        }
    }
    if plates.is_empty() {
        return Err(
            "Exportá un .gcode.3mf laminado. El archivo no contiene placas listas para imprimir."
                .into(),
        );
    }
    let mut estimates = Vec::with_capacity(plates.len());
    for (plate, (stats_index, code_index)) in plates {
        let mut outcome = Err(METADATA_MISSING.into());
        for (index, limit, is_stats) in [
            (stats_index, MAX_STATS, true),
            (code_index, MAX_GCODE, false),
        ] {
            let Some(index) = index else { continue };
            outcome = archive.by_index(index).map_err(err).and_then(|file| {
                if file.size() > limit {
                    return Err("El archivo supera el tamaño admitido.".into());
                }
                if is_stats { stats(file) } else { gcode(file) }
            });
            if outcome.is_ok() {
                break;
            }
        }
        estimates.push((
            format!("Placa {plate}"),
            outcome.map_err(|e| format!("Placa {plate}. {e}"))?,
        ));
    }
    Ok(estimates)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normal_and_bambu_estimates() {
        let example = b"; filament used [g] = 7.29, 0, 4.56\nG90\n; total filament used [g] = 11.85\n; estimated printing time (normal mode) = 23m 46s\n";
        let result = gcode(&example[..]).unwrap();
        assert_eq!(result.seconds, 1426);
        assert_eq!(
            result.weights,
            vec![(1, number("7.29").unwrap()), (3, number("4.56").unwrap())]
        );
        let bambu=b"; model printing time: 1m 3s; total estimated time: 3m 9s\n; total filament used [g] = 9.85\n";
        assert_eq!(gcode(&bambu[..]).unwrap().seconds, 189);
        assert!(gcode(&b"G28\nG90\n"[..]).is_err());
    }
}
