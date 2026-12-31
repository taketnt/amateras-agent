use amateras_agent::tools::deferral::checked_arguments;
use serde_json::{json, Value};
fn schema(rule: Value) -> Value {
    json!({"parameters":{"type":"object","properties":{"x":rule},"required":["x"]}})
}
fn check(rule: Value, val: Value) -> Result<Value, String> {
    let body = json!({"x":val});
    let result = checked_arguments(&schema(rule), None, &body);
    assert_eq!(body["x"], val);
    result
        .map(|a| a["x"].clone())
        .map_err(|e| e.constraint.into())
}
macro_rules! valid{
($($name:ident:$rule:tt,$value:expr;)+)=>{$(#[test]fn $name(){assert_eq!(check(json!($rule),json!($value)).unwrap(),json!($value))})+}
}
macro_rules! invalid{
($($name:ident:$rule:tt,$value:expr,$kind:literal;)+)=>{$(#[test]fn $name(){assert_eq!(check(json!($rule),json!($value)).unwrap_err(),$kind)})+}
}
valid! {
nullable:{"nullable":true,"type":"integer"},Value::Null;
union:{"type":["integer","string"]},"hello";
fractional_integer:{"type":"integer"},1.0;
null_choice:{"enum":[null,"yes"]},Value::Null;
literal_reference:{"const":{"$ref":"untouched"}},json!({"$ref":"untouched"});
one_branch:{"oneOf":[{"type":"number"},{"type":"string"}]},3;
either_branch:{"anyOf":[{"type":"boolean"},{"type":"integer"}]},true;
both_rules:{"allOf":[{"minimum":1},{"maximum":6}]},2;
not_rule:{"not":{"const":"foo"}},"bar";
empty_array:{"maxItems":0},json!([]);
prefix_and_items:{"prefixItems":[{"type":"integer"}],"items":{"type":"string"}},json!([1,"x"]);
some_items:{"contains":{"type":"integer"},"minContains":2},json!([2,3,"z"]);
no_matches_allowed:{"contains":{"type":"integer"},"minContains":0,"maxContains":0},json!(["a"]);
string_codepoints:{"minLength":2,"maxLength":2},"あ😀";
anchored_pattern:{"pattern":"^[A-Z]+$"},"ABC";
decimal_step:{"multipleOf":0.1},0.3;
branch_off:{"if":{"type":"string"},"then":{"pattern":"[0-9]"},"else":{"minimum":1}},3;
large_integer:{"maximum":9007199254740993u64},9007199254740993u64;
additional_allowed:{"additionalProperties":true},json!({"x":1});
property_pattern:{"patternProperties":{"^v":{"type":"number"}},"additionalProperties":false},json!({"value":2});
}
invalid! {
null_rejected:{"type":"integer"},Value::Null,"type";
enum_mismatch:{"enum":["x","y"]},"z","enum";
const_mismatch:{"const":"x"},"z","const";
ambiguous:{"oneOf":[{"minimum":1},{"minimum":2}]},3,"oneOf";
no_choice:{"anyOf":[{"const":1},{"const":2}]},3,"anyOf";
partial:{"allOf":[{"minimum":1},{"maximum":6}]},7,"maximum";
excluded:{"not":{"const":0}},0,"not";
too_short:{"minLength":2},"a","minLength";
too_long:{"maxLength":1},"abc","maxLength";
bad_format:{"pattern":"^a+$"},"baa","pattern";
bad_regex:{"pattern":"["},"a","schema";
below:{"minimum":1},0,"minimum";
above:{"maximum":1},2,"maximum";
excluded_lower:{"exclusiveMinimum":2},2,"exclusiveMinimum";
excluded_upper:{"exclusiveMaximum":2},2,"exclusiveMaximum";
large_comparison:{"maximum":9007199254740992u64},9007199254740993u64,"maximum";
decimal_remainder:{"multipleOf":0.2},0.3,"multipleOf";
negative_step:{"multipleOf":-1},1,"multipleOf";
empty:{"minItems":1},json!([]),"minItems";
item_overflow:{"maxItems":1},json!([1,2]),"maxItems";
duplicate:{"uniqueItems":true},json!([1,1]),"uniqueItems";
nested_type:{"items":{"type":"boolean"}},json!([false,1]),"type";
prefix_type:{"prefixItems":[{"type":"number"}]},json!(["s"]),"type";
missing_match:{"contains":{"const":3}},json!([1,2]),"contains";
match_count:{"contains":{"type":"integer"},"maxContains":1},json!([2,3]),"contains";
object_min:{"minProperties":1},json!({}),"minProperties";
object_max:{"maxProperties":0},json!({"a":0}),"maxProperties";
required:{"required":["item"]},json!({}),"required";
extra:{"additionalProperties":false},json!({"x":0}),"additionalProperties";
additional_type:{"additionalProperties":{"type":"integer"}},json!({"x":false}),"type";
dependency:{"dependentRequired":{"a":["b"]}},json!({"a":1}),"dependentRequired";
bad_key:{"propertyNames":{"pattern":"^v"}},json!({"a":1}),"pattern";
matching_key:{"patternProperties":{"^a":{"minimum":5}}},json!({"abc":1}),"minimum";
then_fail:{"if":{"type":"string"},"then":{"minLength":2}},"a","minLength";
else_fail:{"if":{"type":"string"},"else":{"maximum":1}},3,"maximum";
remote:{"$ref":"https://example.invalid/schema"},1,"$ref";
file_ref:{"$ref":"file:///never"},1,"$ref";
broken:{"$ref":"#/$defs/missing"},1,"$ref";
recursive:{"$ref":"#/properties/x"},1,"budget";
unresolved_negated:{"not":{"$ref":"#/bad"}},1,"$ref";
}
#[test]
fn coerce() {
    assert_eq!(check(json!({"type":"integer"}), json!("3")).unwrap(), 3)
}
#[test]
fn nested_path() {
    let e = checked_arguments(
        &schema(json!({"items":{"properties":{"k.v":{"type":"integer"}}}})),
        None,
        &json!({"x":[{"k.v":"secret"}]}),
    )
    .unwrap_err();
    assert_eq!(e.path, r#"arguments.x[0]["k.v"]"#);
    assert!(!e.response().to_string().contains("secret"));
    assert_eq!(e.response()["executed"], false)
}
#[test]
fn pointer_escape() {
    let s = json!({"parameters":{"properties":{"x":{"$ref":"#/$defs/a~1b~0c"}},"$defs":{"a/b~c":{"minimum":2}}}});
    assert_eq!(
        checked_arguments(&s, None, &json!({"x":1}))
            .unwrap_err()
            .constraint,
        "minimum"
    )
}
#[test]
fn own_limits() {
    for (rule, input, accepted) in [
        (json!({"maximum":1}), json!(2), true),
        (json!({"minimum":1}), json!(0), false),
        (json!({"maxItems":1}), json!([1, 2]), true),
        (json!({"minItems":1,"maxItems":1}), json!([1, 2]), false),
    ] {
        let s = schema(rule);
        assert_eq!(
            checked_arguments(&s, Some(&s), &json!({"x":input})).is_ok(),
            accepted
        )
    }
}
#[test]
fn override_not_trusted() {
    let s = schema(json!({"maximum":3}));
    let own = schema(json!({"maximum":5}));
    assert!(checked_arguments(&s, Some(&own), &json!({"x":4})).is_err())
}
#[test]
fn reject_non_object() {
    assert!(checked_arguments(&json!({}), None, &json!([])).is_err())
}
#[test]
fn root_required() {
    assert_eq!(
        checked_arguments(&schema(json!({})), None, &json!({}))
            .unwrap_err()
            .path,
        "arguments.x"
    )
}
#[test]
fn recursive_tree() {
    let s = json!({"parameters":{"type":"object","properties":{"next":{"$ref":"#"}}}});
    assert!(checked_arguments(&s, None, &json!({"next":{"next":{}}})).is_ok())
}

mod compatibility {
    use super::*;
    #[test]
    fn pointer_spaces() {
        let s = json!({"parameters":{"properties":{"x":{"$ref":"#/$defs/a%20b"}},"$defs":{"a b":{"minimum":5}}}});
        assert_eq!(
            checked_arguments(&s, None, &json!({"x":1}))
                .unwrap_err()
                .constraint,
            "minimum"
        )
    }
    #[test]
    fn pointer_unicode() {
        let s = json!({"parameters":{"properties":{"x":{"$ref":"#/$defs/%E5%80%A4"}},"$defs":{"値":{"minimum":5}}}});
        assert!(checked_arguments(&s, None, &json!({"x":5})).is_ok())
    }
    #[test]
    fn bad_pointer_escape() {
        for r in ["#/$defs/a~2b", "#/$defs/%GG", "#/$defs/%FF", "#/$defs/a%"] {
            let s = json!({"parameters":{"properties":{"x":{"$ref":r}}}});
            assert_eq!(
                checked_arguments(&s, None, &json!({"x":1}))
                    .unwrap_err()
                    .constraint,
                "$ref"
            )
        }
    }
    #[test]
    fn dependent_schema() {
        let s = json!({"dependentSchemas":{"opt":{"required":["token"]}}});
        assert!(check(s.clone(), json!({})).is_ok());
        assert!(check(s.clone(), json!({"opt":1})).is_err());
        assert!(check(s, json!({"opt":1,"token":"x"})).is_ok())
    }
    #[test]
    fn legacy_schema() {
        let s = json!({"dependencies":{"opt":{"required":["token"]}}});
        assert!(check(s.clone(), json!({})).is_ok());
        assert!(check(s, json!({"opt":true})).is_err())
    }
    #[test]
    fn legacy_dependencies() {
        let s = json!({"dependencies":{"opt":["token","id"]}});
        assert!(check(s.clone(), json!({"opt":true,"token":1})).is_err());
        assert!(check(s, json!({"opt":true,"token":1,"id":2})).is_ok())
    }
    #[test]
    fn legacy_tuple() {
        let s = json!({"items":[{"type":"integer"},{"type":"boolean"}],"additionalItems":false});
        assert!(check(s.clone(), json!([1, true])).is_ok());
        assert!(check(s.clone(), json!([1, 2])).is_err());
        assert_eq!(
            check(s, json!([1, true, 3])).unwrap_err(),
            "additionalItems"
        )
    }
    #[test]
    fn legacy_tuple_extras() {
        let s = json!({"items":[{"type":"integer"}],"additionalItems":{"type":"string"}});
        assert!(check(s.clone(), json!([1, "s"])).is_ok());
        assert!(check(s, json!([1, 2])).is_err())
    }
}
