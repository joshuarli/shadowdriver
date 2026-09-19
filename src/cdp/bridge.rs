//! The value-level seam between the transport's `serde_json` boundary and the
//! `miniserde` payloads the browser layer still handles.
//!
//! The generated bindings, the transport, and everything that decodes into
//! typed values speak `serde_json`. The render and crawler paths predate them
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

use miniserde::json;

/// Convert a `serde_json` value into its `miniserde` equivalent.
pub(crate) fn to_miniserde(value: &serde_json::Value) -> json::Value {
    match value {
        serde_json::Value::Null => json::Value::Null,
        serde_json::Value::Bool(flag) => json::Value::Bool(*flag),
        serde_json::Value::Number(number) => json::Value::Number(number_to_miniserde(number)),
        serde_json::Value::String(text) => json::Value::String(text.clone()),
        serde_json::Value::Array(items) => {
            json::Value::Array(items.iter().map(to_miniserde).collect())
        }
        serde_json::Value::Object(entries) => json::Value::Object(
            entries
                .iter()
                .map(|(key, value)| (key.clone(), to_miniserde(value)))
                .collect(),
        ),
    }
}

/// Convert a `miniserde` value into its `serde_json` equivalent.
pub(crate) fn from_miniserde(value: json::Value) -> serde_json::Value {
    match value {
        json::Value::Null => serde_json::Value::Null,
        json::Value::Bool(flag) => serde_json::Value::Bool(flag),
        json::Value::Number(number) => number_from_miniserde(number),
        json::Value::String(text) => serde_json::Value::String(text),
        json::Value::Array(items) => {
            serde_json::Value::Array(items.into_iter().map(from_miniserde).collect())
        }
        json::Value::Object(entries) => serde_json::Value::Object(
            entries
                .into_iter()
                .map(|(key, value)| (key, from_miniserde(value)))
                .collect(),
        ),
    }
}

/// Integers are tested first so an exact `u64`/`i64` never becomes an `f64`.
fn number_to_miniserde(number: &serde_json::Number) -> json::Number {
    number
        .as_u64()
        .map(json::Number::U64)
        .or_else(|| number.as_i64().map(json::Number::I64))
        // `serde_json::Number` cannot hold NaN or an infinity, so the fallback
        // is unreachable for any number that could have come from the wire.
        .unwrap_or_else(|| json::Number::F64(number.as_f64().unwrap_or_default()))
}

/// JSON has no representation for NaN or an infinity, so a non-finite `f64`
/// has no faithful conversion and becomes `null` rather than a wrong number.
fn number_from_miniserde(number: json::Number) -> serde_json::Value {
    match number {
        json::Number::U64(value) => serde_json::Value::from(value),
        json::Number::I64(value) => serde_json::Value::from(value),
        json::Number::F64(value) => serde_json::Number::from_f64(value)
            .map_or(serde_json::Value::Null, serde_json::Value::Number),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json as sj;

    #[test]
    fn scalars_survive_the_round_trip_in_both_directions() {
        for value in [
            sj!(null),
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
            serde_json::Value::Null
        );
        assert_eq!(
            from_miniserde(json::Value::Number(json::Number::F64(f64::INFINITY))),
            serde_json::Value::Null
        );
    }

    #[test]
    fn object_key_order_is_the_same_in_both_representations() {
        // `miniserde::json::Object` is a `BTreeMap` and `serde_json::Map` is
        // insertion-ordered unless the `preserve_order` feature is on, so the
        // serialized text is compared rather than the maps.
        let value = sj!({"b": 1, "a": 2, "c": 3});
        assert_eq!(
            json::to_string(&to_miniserde(&value)),
            serde_json::to_string(&value).unwrap()
        );
    }
}
