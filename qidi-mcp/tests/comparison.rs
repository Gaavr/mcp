use qidi_mcp::comparison::diff_values;
use qidi_mcp::model::{DifferenceEntry, DifferenceSide, DifferenceState};
use serde_json::{Value, json};

fn paths(differences: &[DifferenceEntry]) -> Vec<Vec<&str>> {
    differences
        .iter()
        .map(|difference| difference.path.iter().map(String::as_str).collect())
        .collect()
}

fn side(state: DifferenceState, value: Value) -> DifferenceSide {
    DifferenceSide { state, value }
}

#[test]
fn identical_inputs_yield_zero_differences() {
    let synthetic = json!({
        "layer_height": 0.2,
        "wall_loops": 3,
        "retraction": { "enabled": true, "length": 0.8, "speed": 40.0 },
        "tags": ["qidi", "synthetic"],
        "empty_list": [],
        "empty_text": "",
        "explicit_null": null,
        "nested": { "list": [{ "b": 2, "a": 1 }, null], "flag": false },
        "unicode": "печать слоя"
    });

    assert!(diff_values(&synthetic, &synthetic).is_empty());
    assert!(diff_values(&synthetic, &synthetic.clone()).is_empty());
    assert!(diff_values(&json!({}), &json!({})).is_empty());
    assert!(diff_values(&json!(null), &json!(null)).is_empty());
    assert!(diff_values(&json!(""), &json!("")).is_empty());
    assert!(diff_values(&json!([]), &json!([])).is_empty());
}

#[test]
fn identical_effective_values_in_different_key_order_yield_zero_differences() {
    let left: Value = serde_json::from_str(
        r#"{
            "settings": {
                "outer": { "inner": [1, { "z": 1, "a": null }, ""] },
                "empty_list": [],
                "empty_text": "",
                "flag": true,
                "count": 2,
                "ratio": 2.0
            },
            "name": "synthetic"
        }"#,
    )
    .expect("left JSON");
    let right: Value = serde_json::from_str(
        r#"{
            "name": "synthetic",
            "settings": {
                "ratio": 2,
                "count": 2.0,
                "flag": true,
                "empty_text": "",
                "empty_list": [],
                "outer": { "inner": [1.0, { "a": null, "z": 1 }, ""] }
            }
        }"#,
    )
    .expect("right JSON");

    assert!(diff_values(&left, &right).is_empty());
    assert!(diff_values(&right, &left).is_empty());
}

#[test]
fn missing_null_and_empty_states_are_distinct() {
    let left = json!({});
    let right = json!({
        "null_key": null,
        "empty_text": "",
        "empty_list": []
    });

    let differences = diff_values(&left, &right);

    assert_eq!(
        paths(&differences),
        vec![vec!["empty_list"], vec!["empty_text"], vec!["null_key"]]
    );
    assert_eq!(
        differences[0].left,
        side(DifferenceState::Missing, Value::Null)
    );
    assert_eq!(
        differences[0].right,
        side(DifferenceState::EmptyArray, Value::Null)
    );
    assert_eq!(
        differences[1].left,
        side(DifferenceState::Missing, Value::Null)
    );
    assert_eq!(
        differences[1].right,
        side(DifferenceState::EmptyString, Value::Null)
    );
    assert_eq!(
        differences[2].left,
        side(DifferenceState::Missing, Value::Null)
    );
    assert_eq!(
        differences[2].right,
        side(DifferenceState::Null, Value::Null)
    );

    let differences = diff_values(&json!({ "value": null }), &json!({ "value": "" }));
    assert_eq!(paths(&differences), vec![vec!["value"]]);
    assert_eq!(
        differences[0].left,
        side(DifferenceState::Null, Value::Null)
    );
    assert_eq!(
        differences[0].right,
        side(DifferenceState::EmptyString, Value::Null)
    );
}

#[test]
fn differing_object_key_order_is_equal() {
    let left: Value = serde_json::from_str(
        r#"{
            "alpha": 1,
            "beta": { "second": 2, "first": 1 },
            "gamma": [{ "b": 2, "a": 1 }]
        }"#,
    )
    .expect("left JSON");
    let right: Value = serde_json::from_str(
        r#"{
            "gamma": [{ "a": 1, "b": 2 }],
            "beta": { "first": 1, "second": 2 },
            "alpha": 1
        }"#,
    )
    .expect("right JSON");

    assert!(diff_values(&left, &right).is_empty());
}

#[test]
fn numbers_compare_by_numeric_value() {
    let left = json!({
        "int_float": 1,
        "negative_float_int": -2,
        "zero_negative_zero": 0,
        "large_exact": 9_007_199_254_740_992_u64
    });
    let right = json!({
        "int_float": 1.0,
        "negative_float_int": -2.0,
        "zero_negative_zero": -0.0,
        "large_exact": 9_007_199_254_740_992.0
    });

    assert!(diff_values(&left, &right).is_empty());

    let left = json!({
        "precision": 9_007_199_254_740_993_u64,
        "value": 1
    });
    let right = json!({
        "precision": 9_007_199_254_740_992.0,
        "value": 1.5
    });
    let differences = diff_values(&left, &right);
    assert_eq!(paths(&differences), vec![vec!["precision"], vec!["value"]]);
    assert_eq!(differences[0].left.state, DifferenceState::Value);
    assert_eq!(
        differences[0].left.value.as_u64(),
        Some(9_007_199_254_740_993)
    );
    assert_eq!(differences[0].right.state, DifferenceState::Value);
    assert_eq!(
        differences[0].right.value.as_f64(),
        Some(9_007_199_254_740_992.0)
    );
    assert_eq!(differences[1].left, side(DifferenceState::Value, json!(1)));
    assert_eq!(
        differences[1].right,
        side(DifferenceState::Value, json!(1.5))
    );
}

#[test]
fn array_order_is_significant() {
    let left = json!({
        "order": [1, 2, 3],
        "same": [{ "a": 1, "b": 2 }],
        "empty": []
    });
    let right = json!({
        "order": [3, 2, 1],
        "same": [{ "b": 2, "a": 1 }],
        "empty": [1]
    });

    let differences = diff_values(&left, &right);

    assert_eq!(paths(&differences), vec![vec!["empty"], vec!["order"]]);
    assert_eq!(
        differences[0].left,
        side(DifferenceState::EmptyArray, Value::Null)
    );
    assert_eq!(
        differences[0].right,
        side(DifferenceState::Value, json!([1]))
    );
    assert_eq!(
        differences[1].left,
        side(DifferenceState::Value, json!([1, 2, 3]))
    );
    assert_eq!(
        differences[1].right,
        side(DifferenceState::Value, json!([3, 2, 1]))
    );

    assert!(diff_values(&json!({ "order": [1, 2] }), &json!({ "order": [1.0, 2.0] })).is_empty());

    let root_differences = diff_values(&json!([1, 2]), &json!([2, 1]));
    assert_eq!(root_differences.len(), 1);
    assert!(root_differences[0].path.is_empty());
    assert_eq!(
        root_differences[0].left,
        side(DifferenceState::Value, json!([1, 2]))
    );
    assert_eq!(
        root_differences[0].right,
        side(DifferenceState::Value, json!([2, 1]))
    );
}

#[test]
fn nested_differences_are_sorted_by_path() {
    let left = json!({
        "zeta": 1,
        "alpha": { "second": 1, "first": 1 },
        "middle": { "same": 1 },
        "list": [1]
    });
    let right = json!({
        "zeta": 2,
        "alpha": { "second": 2, "first": 2 },
        "middle": { "same": 1 },
        "list": [2]
    });

    let differences = diff_values(&left, &right);

    assert_eq!(
        paths(&differences),
        vec![
            vec!["alpha", "first"],
            vec!["alpha", "second"],
            vec!["list"],
            vec!["zeta"]
        ]
    );
    assert_eq!(differences, diff_values(&left, &right));
}

#[test]
fn scalar_types_must_match() {
    let left = json!({
        "number_text": 1,
        "bool_number": true,
        "null_text": null,
        "object_scalar": { "a": 1 }
    });
    let right = json!({
        "number_text": "1",
        "bool_number": 1,
        "null_text": "",
        "object_scalar": 1
    });

    let differences = diff_values(&left, &right);

    assert_eq!(
        paths(&differences),
        vec![
            vec!["bool_number"],
            vec!["null_text"],
            vec!["number_text"],
            vec!["object_scalar"]
        ]
    );
    assert_eq!(
        differences[0].left,
        side(DifferenceState::Value, json!(true))
    );
    assert_eq!(differences[0].right, side(DifferenceState::Value, json!(1)));
    assert_eq!(
        differences[1].left,
        side(DifferenceState::Null, Value::Null)
    );
    assert_eq!(
        differences[1].right,
        side(DifferenceState::EmptyString, Value::Null)
    );
    assert_eq!(differences[2].left, side(DifferenceState::Value, json!(1)));
    assert_eq!(
        differences[2].right,
        side(DifferenceState::Value, json!("1"))
    );
    assert_eq!(
        differences[3].left,
        side(DifferenceState::Value, json!({ "a": 1 }))
    );
    assert_eq!(differences[3].right, side(DifferenceState::Value, json!(1)));
}
