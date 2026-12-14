//! A wiki page: TOML frontmatter between `+++` lines, then a markdown body. TOML keeps integers
//! and floats apart, so a v1 value survives the trip through pages exactly.

use serde_json::{Map, Value};

/// `(frontmatter, body)`, or why the page cannot be read. A page that fails here is never
/// overwritten: the run does not learn and `wg wiki lint` names it.
pub fn parse(text: &str) -> Result<(toml::Table, String), String> {
    let rest = text
        .strip_prefix("+++\n")
        .ok_or("does not start with a +++ frontmatter line")?;
    let end = rest
        .find("\n+++\n")
        .or_else(|| rest.strip_suffix("\n+++").map(|r| r.len()))
        .ok_or("its frontmatter has no closing +++ line")?;
    let front: toml::Table = rest[..end]
        .parse()
        .map_err(|e| format!("its frontmatter is not TOML: {e}"))?;
    let body = rest[end..]
        .strip_prefix("\n+++\n")
        .or_else(|| rest[end..].strip_prefix("\n+++"))
        .unwrap_or("");
    Ok((front, body.trim_end_matches('\n').to_string()))
}

pub fn render(front: &toml::Table, body: &str) -> String {
    let fm = toml::to_string(front).expect("a TOML table serializes");
    if body.is_empty() {
        format!("+++\n{fm}+++\n")
    } else {
        format!("+++\n{fm}+++\n{body}\n")
    }
}

/// JSON → TOML. `null` has no TOML form, so it is refused rather than dropped.
pub fn to_toml(v: &Value) -> Result<toml::Value, String> {
    Ok(match v {
        Value::Null => return Err("null has no TOML form".into()),
        Value::Bool(b) => toml::Value::Boolean(*b),
        Value::Number(n) => match n.as_i64() {
            Some(i) => toml::Value::Integer(i),
            None => toml::Value::Float(n.as_f64().ok_or("a number out of range")?),
        },
        Value::String(s) => toml::Value::String(s.clone()),
        Value::Array(a) => toml::Value::Array(a.iter().map(to_toml).collect::<Result<_, _>>()?),
        Value::Object(o) => toml::Value::Table(table(o)?),
    })
}

pub fn table(o: &Map<String, Value>) -> Result<toml::Table, String> {
    o.iter()
        .map(|(k, v)| Ok((k.clone(), to_toml(v)?)))
        .collect()
}

/// TOML → JSON; a datetime (never written by the kernel) becomes its string.
pub fn to_json(v: &toml::Value) -> Value {
    match v {
        toml::Value::String(s) => Value::String(s.clone()),
        toml::Value::Integer(i) => Value::from(*i),
        toml::Value::Float(f) => {
            serde_json::Number::from_f64(*f).map_or(Value::Null, Value::Number)
        }
        toml::Value::Boolean(b) => Value::Bool(*b),
        toml::Value::Datetime(d) => Value::String(d.to_string()),
        toml::Value::Array(a) => Value::Array(a.iter().map(to_json).collect()),
        toml::Value::Table(t) => Value::Object(object(t)),
    }
}

pub fn object(t: &toml::Table) -> Map<String, Value> {
    t.iter().map(|(k, v)| (k.clone(), to_json(v))).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_page_round_trips_and_keeps_integers_apart_from_floats() {
        let front = table(
            json!({ "id": "r1", "a": 2.25, "b": 1, "sig": "npm test | x", "tiers": { "opus": { "pass": 3 } } })
                .as_object()
                .unwrap(),
        )
        .unwrap();
        let text = render(&front, "Return a Result.\n\nSecond line.");
        let (f2, body) = parse(&text).unwrap();
        assert_eq!(f2, front);
        assert_eq!(body, "Return a Result.\n\nSecond line.");
        let back = Value::Object(object(&f2));
        assert_eq!(back["a"], json!(2.25));
        assert!(back["b"].is_u64());
        assert_eq!(parse(&render(&front, "")).unwrap().1, "");
        for bad in ["no frontmatter", "+++\nid = \n+++\n", "+++\nid = 1\n"] {
            assert!(parse(bad).is_err(), "{bad}");
        }
        assert!(to_toml(&json!({ "x": null })).is_err());
    }
}
