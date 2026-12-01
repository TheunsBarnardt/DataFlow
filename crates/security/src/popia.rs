//! POPIA / FAIS response scrubber — defense-in-depth over SQL views.
//! Deny substrings come from node / project config (`deniedSubstrings`); nothing is hardcoded here.

use serde_json::{Map, Value};

fn fold_key(key: &str) -> String {
    key.to_ascii_lowercase().replace('_', "")
}

pub fn is_denied_key(key: &str, denied_substrings: &[String]) -> bool {
    if denied_substrings.is_empty() {
        return false;
    }
    let k = fold_key(key);
    denied_substrings.iter().any(|d| {
        let needle = fold_key(d);
        !needle.is_empty() && k.contains(&needle)
    })
}

/// Optional allowlist: when non-empty, only listed keys (plus non-denied) are kept.
pub fn is_allowed_key(key: &str, allowed_keys: &[String], denied_substrings: &[String]) -> bool {
    if is_denied_key(key, denied_substrings) {
        return false;
    }
    if allowed_keys.is_empty() {
        return true;
    }
    let folded = fold_key(key);
    allowed_keys.iter().any(|a| fold_key(a) == folded)
}

/// Recursively drop denied (and optionally non-allowlisted) object keys.
pub fn scrub_value(value: Value, allowed_keys: &[String], denied_substrings: &[String]) -> Value {
    match value {
        Value::Object(map) => {
            let mut out = Map::new();
            for (k, v) in map {
                if is_allowed_key(&k, allowed_keys, denied_substrings) {
                    out.insert(k, scrub_value(v, allowed_keys, denied_substrings));
                }
            }
            Value::Object(out)
        }
        Value::Array(items) => Value::Array(
            items
                .into_iter()
                .map(|v| scrub_value(v, allowed_keys, denied_substrings))
                .collect(),
        ),
        other => other,
    }
}

/// Parse a JSON array of strings from a node parameter (array or JSON string).
pub fn string_list_param(value: Option<&Value>) -> Vec<String> {
    match value {
        Some(Value::Array(arr)) => arr
            .iter()
            .filter_map(|v| v.as_str().map(|s| s.trim().to_string()))
            .filter(|s| !s.is_empty())
            .collect(),
        Some(Value::String(s)) => {
            let t = s.trim();
            if t.is_empty() {
                return Vec::new();
            }
            if let Ok(Value::Array(arr)) = serde_json::from_str(t) {
                return arr
                    .iter()
                    .filter_map(|v| v.as_str().map(|s| s.trim().to_string()))
                    .filter(|s| !s.is_empty())
                    .collect();
            }
            t.split(',')
                .map(|p| p.trim().to_string())
                .filter(|s| !s.is_empty())
                .collect()
        }
        _ => Vec::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn seed_denied() -> Vec<String> {
        [
            "identity",
            "passport",
            "crmnumber",
            "counterpart",
            "sourceaccount",
            "email",
            "mobile",
            "phone",
            "address",
            "password",
            "sarstax",
            "taxnumber",
            "registrationnumber",
            "idnumber",
            "uniquenumber",
        ]
        .into_iter()
        .map(str::to_string)
        .collect()
    }

    #[test]
    fn strips_denied_keys_only() {
        let denied = seed_denied();
        let raw = json!({
            "clientRef": "aaa",
            "fullname": "Alpha",
            "identityNumber": "900101",
            "CRMNumber": "X",
            "emailAddress": "a@b.com",
            "UniqueNumber": "U1",
            "nested": { "mobileNumber": "1", "branchCode": "JHB" }
        });
        let scrubbed = scrub_value(raw, &[], &denied);
        assert_eq!(scrubbed["clientRef"], "aaa");
        assert_eq!(scrubbed["fullname"], "Alpha");
        assert!(scrubbed.get("identityNumber").is_none());
        assert!(scrubbed.get("CRMNumber").is_none());
        assert!(scrubbed.get("emailAddress").is_none());
        assert!(scrubbed.get("UniqueNumber").is_none());
        assert!(scrubbed["nested"].get("mobileNumber").is_none());
        assert_eq!(scrubbed["nested"]["branchCode"], "JHB");
    }

    #[test]
    fn empty_deny_keeps_all() {
        let raw = json!({ "emailAddress": "a@b.com", "clientRef": "x" });
        let scrubbed = scrub_value(raw, &[], &[]);
        assert_eq!(scrubbed["emailAddress"], "a@b.com");
        assert_eq!(scrubbed["clientRef"], "x");
    }

    #[test]
    fn optional_allowlist() {
        let denied = seed_denied();
        let allowed = vec!["clientRef".into(), "branchCode".into()];
        let raw = json!({
            "clientRef": "x",
            "branchCode": "JHB",
            "extraField": "nope",
            "emailAddress": "a@b.com"
        });
        let scrubbed = scrub_value(raw, &allowed, &denied);
        assert_eq!(scrubbed["clientRef"], "x");
        assert_eq!(scrubbed["branchCode"], "JHB");
        assert!(scrubbed.get("extraField").is_none());
        assert!(scrubbed.get("emailAddress").is_none());
    }
}
