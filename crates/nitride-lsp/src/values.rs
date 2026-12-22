//! Statement values for inlay hints: the program runs with the built-in host
//! handlers the catalog names, as the CLI's fixtures do, and with the
//! WebAssembly components its bindings name. Process bindings never run from
//! the editor, and no effect is granted.
use crate::registry::Loaded;
use nitride_core::*;

/// Optional statement evaluation supplied by the embedding program. Offsets
/// are UTF-8 bytes in the original document. The evaluator may run on a worker.
pub type ValueEvaluator = fn(&Program<'_>, &str) -> Option<(Vec<ValueHint>, Vec<Diagnostic>)>;

#[derive(Debug, PartialEq, Eq)]
pub struct ValueHint {
    pub offset: u32,
    pub label: String,
    pub insert: Option<String>,
}

/// The fuel one hint run's calls into a component may spend together, about
/// one unit per WebAssembly instruction: a component that loops stops there.
#[cfg(feature = "components")]
const FUEL: u64 = 200_000_000;

/// `yyyy-MM-dd` of a day number, the inverse of `iso_date_day_number`.
pub fn iso_date(day: i64) -> String {
    // Howard Hinnant's civil_from_days, shifted from 1970-01-01 to 0001-01-01.
    let z = day - 719_162 + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!("{y:04}-{m:02}-{d:02}")
}

fn label(value: &Datum, ty: &str) -> String {
    match value {
        Datum::Number(n) => number_label(*n, ty),
        Datum::Integer(i) => {
            if ty.ends_with("Date") && (-999_999_999..=999_999_999).contains(i) {
                format!("= {}", iso_date(*i))
            } else {
                numeric_label(i, ty)
            }
        }
        Datum::Boolean(b) => format!("= {b}"),
        other => format!("= {other}"),
    }
}

fn number_label(value: f64, ty: &str) -> String {
    let number = || {
        if value.fract() == 0.0 && value.abs() < 1e15 {
            format!("{}", value as i64)
        } else {
            format!("{value}")
        }
    };
    if ty.ends_with("Date") && value.fract() == 0.0 && value.abs() < 1e9 {
        format!("= {}", iso_date(value as i64))
    } else {
        numeric_label(number(), ty)
    }
}

fn numeric_label(number: impl std::fmt::Display, ty: &str) -> String {
    if ty == "Core.Scalar" {
        format!("= {number}")
    } else {
        format!("= {number} {}", ty.rsplit('.').next().unwrap_or(ty))
    }
}

/// Bindings to the language's WebAssembly components, with each operation
/// that needs an effect denied. A component that does not load adds none.
#[cfg(feature = "components")]
fn components<'g>(language: &'g Language<'g>, loaded: &Loaded) -> Vec<HostBinding<'g>> {
    let data = &loaded.prepared.data;
    let needs = |op: &str| -> Vec<String> {
        data["catalog"]["operations"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|o| o["id"] == op)
            .flat_map(|o| o["effects"].as_array().cloned().unwrap_or_default())
            .filter_map(|e| e.as_str().map(str::to_owned))
            .collect()
    };
    let bound = loaded
        .components
        .iter()
        .filter_map(|(binding, path)| {
            nitride_wasm::bounded_bindings(language, data, binding, path, Some(FUEL)).ok()
        })
        .flatten()
        .collect();
    host::grant(bound, &needs, &[])
}

/// Without the `components` feature no component runs.
#[cfg(not(feature = "components"))]
fn components<'g>(_: &'g Language<'g>, _: &Loaded) -> Vec<HostBinding<'g>> {
    vec![]
}

/// Computes statement hints and any diagnostics from a host evaluator.
pub fn compute(
    program: &Program<'_>,
    loaded: &Loaded,
    source: &str,
    evaluate: Option<ValueEvaluator>,
) -> (Vec<ValueHint>, Vec<Diagnostic>) {
    if let Some(result) = evaluate.and_then(|evaluate| evaluate(program, source)) {
        return result;
    }
    let language = program.language;
    let mut bindings = host::bindings(language);
    bindings.extend(components(language, loaded));
    let host = host::host_values(language, host::utc_today());
    let Ok(report) = execute_with_values(program, &bindings, &host, Limits::default()) else {
        return (vec![], vec![]);
    };
    let hints = program
        .statements
        .iter()
        .filter(|s| s.symbol.is_none())
        .zip(report.values)
        .filter_map(|(statement, value)| {
            let node = program.nodes.get(statement.value as usize)?;
            Some(ValueHint {
                offset: node.span[1],
                label: label(&value, node.ty),
                insert: None,
            })
        })
        .collect();
    (hints, vec![])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn integer_hints_preserve_all_digits() {
        assert_eq!(
            label(&Datum::Integer(i64::MAX), "Test.Id"),
            "= 9223372036854775807 Id"
        );
        assert_eq!(
            label(&Datum::Integer(i64::MIN), "Core.Scalar"),
            "= -9223372036854775808"
        );
        assert_eq!(label(&Datum::Integer(0), "Dates.Date"), "= 0001-01-01");
    }

    #[test]
    fn iso_round_trip() {
        let last = iso_date_day_number("9999-12-31").unwrap();
        let mut day = 0;
        while day <= last {
            assert_eq!(iso_date_day_number(&iso_date(day)), Some(day), "{day}");
            day += 97;
        }
        assert_eq!(iso_date(0), "0001-01-01");
    }
}
