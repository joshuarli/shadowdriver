//! The value-level seam between the transport's `deser_value` boundary and the
//! `miniserde` payloads the browser layer still handles.
//!
//! The generated bindings, the transport, and everything that decodes into
//! typed values speak `deser_value`. The render and crawler paths predate them
//! and manipulate [`miniserde::json::Value`] directly: evaluated JavaScript
//! results, JS hook payloads, and the diagnostics documents that end up in
//! render traces. Those are genuinely dynamic payloads — no generated type
//! describes them — so a conversion is the honest seam between the two.
//!
//! Conversion is structural, one node at a time; nothing here re-parses text.
//! Numbers keep their exact width in both directions, because
//! [`miniserde::json::Number`] distinguishes `u64`, `i64`, and `f64` rather
//! than collapsing everything into `f64`: a Chromium `id` or a byte count
//! survives the round trip unchanged.
//!
//! This module shrinks as call sites move to generated types. Every call is a
//! place where a payload's shape is not yet known statically, which is exactly
//! what the migration is removing.

use deser_value::{Kind, Map, Value};
use miniserde::json;

/// Convert a `deser_value` value into its `miniserde` equivalent.
pub(crate) fn to_miniserde(value: &Value) -> json::Value {
    match value.kind() {
        Kind::Null => json::Value::Null,
        Kind::Bool(flag) => json::Value::Bool(*flag),
        Kind::U64(number) => json::Value::Number(json::Number::U64(*number)),
        Kind::I64(number) => json::Value::Number(json::Number::I64(*number)),
        Kind::F64(number) => json::Value::Number(json::Number::F64(*number)),
        Kind::F32(number) => json::Value::Number(json::Number::F64(f64::from(*number))),
        Kind::Str(text) | Kind::Lexical(text) => json::Value::String(text.clone()),
        Kind::Char(character) => json::Value::String(character.to_string()),
        Kind::Seq(items) => json::Value::Array(items.iter().map(to_miniserde).collect()),
        Kind::Map(entries) => json::Value::Object(
            entries
                .iter()
                .filter_map(|(key, value)| Some((key.as_str()?.to_owned(), to_miniserde(value))))
                .collect(),
        ),
        _ => value
            .as_f64()
            .map_or(json::Value::Null, |number| {
                json::Value::Number(json::Number::F64(number))
            }),
    }
}

/// Convert a `miniserde` value into its `deser_value` equivalent.
pub(crate) fn from_miniserde(value: json::Value) -> Value {
    match value {
        json::Value::Null => Value::null(),
        json::Value::Bool(flag) => Value::from(flag),
        json::Value::Number(number) => number_from_miniserde(number),
        json::Value::String(text) => Value::from(text),
        json::Value::Array(items) => {
            Value::from(items.into_iter().map(from_miniserde).collect::<Vec<_>>())
        }
        json::Value::Object(entries) => {
            let mut map = Map::with_capacity(entries.len());
            for (key, value) in entries {
                map.insert(key, from_miniserde(value));
            }
            Value::from(map)
        }
    }
}

/// JSON has no representation for NaN or an infinity, so a non-finite `f64`
/// has no faithful conversion and becomes `null` rather than a wrong number.
fn number_from_miniserde(number: json::Number) -> Value {
    match number {
        json::Number::U64(value) => Value::from(value),
        json::Number::I64(value) => Value::from(value),
        json::Number::F64(value) if value.is_finite() => Value::from(value),
        json::Number::F64(_) => Value::null(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use deser_value::value as sj;

    #[test]
    fn scalars_survive_the_round_trip_in_both_directions() {
        for value in [
            Value::null(),
            sj!(true),
            sj!(false),
            sj!(0),
            sj!(-1),
            sj!(""),
            sj!("héllo — ünïcode"),
        ] {
            let there = to_miniserde(&value);
            assert_eq!(from_miniserde(there), value);
            let back = from_miniserde(to_miniserde(&value));
            // `miniserde::json::Value` has no `PartialEq`; compare via its
            // deterministic (BTreeMap-backed) serialization instead.
            assert_eq!(
                json::to_string(&to_miniserde(&back)),
                json::to_string(&to_miniserde(&value))
            );
        }
    }

    #[test]
    fn integer_widths_are_preserved_in_both_directions() {
        // Beyond f64's exact range: a conversion through `f64` would round.
        let big = u64::MAX - 1;
        let converted = to_miniserde(&sj!(big));
        assert!(matches!(converted, json::Value::Number(json::Number::U64(v)) if v == big));
        assert_eq!(from_miniserde(converted), sj!(big));

        let negative = i64::MIN + 1;
        let converted = to_miniserde(&sj!(negative));
        assert!(matches!(converted, json::Value::Number(json::Number::I64(v)) if v == negative));
        assert_eq!(from_miniserde(converted), sj!(negative));

        let fractional = to_miniserde(&sj!(1.5));
        assert!(matches!(fractional, json::Value::Number(json::Number::F64(v)) if v == 1.5));
        assert_eq!(from_miniserde(fractional), sj!(1.5));
    }

    #[test]
    fn nested_containers_convert_structurally() {
        let value = sj!({
            "id": 7,
            "items": [1, "two", {"three": [true, null]}],
            "empty": {},
            "none": [],
        });
        let there = to_miniserde(&value);
        assert_eq!(from_miniserde(there), value);
    }

    #[test]
    fn a_non_finite_float_becomes_null_rather_than_a_wrong_number() {
        assert_eq!(
            from_miniserde(json::Value::Number(json::Number::F64(f64::NAN))),
            Value::null()
        );
        assert_eq!(
            from_miniserde(json::Value::Number(json::Number::F64(f64::INFINITY))),
            Value::null()
        );
    }

    #[test]
    fn miniserde_objects_serialize_keys_in_sorted_order() {
        let value = sj!({"b": 1, "a": 2, "c": 3});
        assert_eq!(
            json::to_string(&to_miniserde(&value)),
            r#"{"a":2,"b":1,"c":3}"#
        );
    }
}
