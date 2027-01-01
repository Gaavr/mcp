//! Offline profile comparison value diff.
//!
//! The diff engine consumes already resolved effective preset values. It
//! treats object key order as insignificant, array order as significant and
//! numbers by numeric value, and returns changed paths in deterministic order.

use std::collections::BTreeSet;

use serde_json::{Number, Value};

use crate::model::{DifferenceEntry, DifferenceSide, DifferenceState};

/// Compare two effective preset value trees.
///
/// Object keys are visited in sorted order and only changed paths are
/// returned. Paths are sorted deterministically. Missing keys, null values,
/// empty strings and empty arrays are classified as distinct states.
pub fn diff_values(left: &Value, right: &Value) -> Vec<DifferenceEntry> {
    let mut differences = Vec::new();
    diff_at(&mut differences, &[], left, right);
    differences.sort_by(|left, right| left.path.cmp(&right.path));
    differences
}

fn diff_at(differences: &mut Vec<DifferenceEntry>, path: &[String], left: &Value, right: &Value) {
    let (Value::Object(left_object), Value::Object(right_object)) = (left, right) else {
        if !values_equal(left, right) {
            push_difference(differences, path.to_vec(), Some(left), Some(right));
        }
        return;
    };

    let keys: BTreeSet<&str> = left_object
        .keys()
        .chain(right_object.keys())
        .map(String::as_str)
        .collect();
    for key in keys {
        let left_value = left_object.get(key);
        let right_value = right_object.get(key);
        let mut child_path = path.to_vec();
        child_path.push(key.to_string());
        match (left_value, right_value) {
            (Some(left_value), Some(right_value)) => {
                if values_equal(left_value, right_value) {
                    continue;
                }
                if matches!(
                    (left_value, right_value),
                    (Value::Object(_), Value::Object(_))
                ) {
                    diff_at(differences, &child_path, left_value, right_value);
                } else {
                    push_difference(differences, child_path, Some(left_value), Some(right_value));
                }
            }
            (Some(left_value), None) => {
                push_difference(differences, child_path, Some(left_value), None);
            }
            (None, Some(right_value)) => {
                push_difference(differences, child_path, None, Some(right_value));
            }
            (None, None) => {}
        }
    }
}

fn push_difference(
    differences: &mut Vec<DifferenceEntry>,
    path: Vec<String>,
    left: Option<&Value>,
    right: Option<&Value>,
) {
    differences.push(DifferenceEntry {
        path,
        left: difference_side(left),
        right: difference_side(right),
    });
}

fn difference_side(value: Option<&Value>) -> DifferenceSide {
    let (state, value) = match value {
        None => (DifferenceState::Missing, Value::Null),
        Some(Value::Null) => (DifferenceState::Null, Value::Null),
        Some(Value::String(text)) if text.is_empty() => (DifferenceState::EmptyString, Value::Null),
        Some(Value::Array(items)) if items.is_empty() => (DifferenceState::EmptyArray, Value::Null),
        Some(value) => (DifferenceState::Value, value.clone()),
    };
    DifferenceSide { state, value }
}

fn values_equal(left: &Value, right: &Value) -> bool {
    match (left, right) {
        (Value::Null, Value::Null) => true,
        (Value::Bool(left), Value::Bool(right)) => left == right,
        (Value::Number(left), Value::Number(right)) => numbers_equal(left, right),
        (Value::String(left), Value::String(right)) => left == right,
        (Value::Array(left), Value::Array(right)) => {
            left.len() == right.len()
                && left
                    .iter()
                    .zip(right.iter())
                    .all(|(left, right)| values_equal(left, right))
        }
        (Value::Object(left), Value::Object(right)) => {
            left.len() == right.len()
                && left.iter().all(|(key, left_value)| {
                    right
                        .get(key)
                        .is_some_and(|right_value| values_equal(left_value, right_value))
                })
        }
        _ => false,
    }
}

fn numbers_equal(left: &Number, right: &Number) -> bool {
    match (integer_value(left), integer_value(right)) {
        (Some(left), Some(right)) => left == right,
        (None, None) => left.as_f64() == right.as_f64(),
        (Some(integer), None) => right
            .as_f64()
            .is_some_and(|float| float_equals_integer(float, integer)),
        (None, Some(integer)) => left
            .as_f64()
            .is_some_and(|float| float_equals_integer(float, integer)),
    }
}

fn integer_value(number: &Number) -> Option<i128> {
    number
        .as_u64()
        .map(i128::from)
        .or_else(|| number.as_i64().map(i128::from))
}

fn float_equals_integer(float: f64, integer: i128) -> bool {
    if !float.is_finite() || float.fract() != 0.0 {
        return false;
    }
    if integer >= 0 {
        let Ok(integer) = u64::try_from(integer) else {
            return false;
        };
        (0.0..18_446_744_073_709_551_616.0).contains(&float) && float as u64 == integer
    } else {
        let Ok(integer) = i64::try_from(integer) else {
            return false;
        };
        (-9_223_372_036_854_775_808.0..9_223_372_036_854_775_808.0).contains(&float)
            && float as i64 == integer
    }
}
