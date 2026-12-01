//! Resolve a calling principal from a run identity using configured JSON-pointer paths.

use serde_json::Value;

fn pointer_get<'a>(root: &'a Value, path: &str) -> Option<&'a Value> {
    let path = path.trim();
    if path.is_empty() {
        return None;
    }
    if path.starts_with('/') {
        return root.pointer(path);
    }
    let mut ptr = String::new();
    for part in path.split('.') {
        if part.is_empty() {
            continue;
        }
        ptr.push('/');
        ptr.push_str(&part.replace('~', "~0").replace('/', "~1"));
    }
    root.pointer(&ptr)
}

/// Walk `principal_paths` in order; first non-empty string wins.
pub fn resolve_principal(identity: &Value, principal_paths: &[String]) -> String {
    for path in principal_paths {
        if let Some(s) = pointer_get(identity, path)
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            return s.to_string();
        }
    }
    String::new()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn resolves_from_seeded_path() {
        let id = json!({ "jwt": { "sub": r"AFRICA\userA" } });
        let paths = vec!["/jwt/sub".into()];
        assert_eq!(resolve_principal(&id, &paths), r"AFRICA\userA");
    }

    #[test]
    fn dotted_path() {
        let id = json!({ "jwt": { "preferred_username": r"AFRICA\u" } });
        let paths = vec!["jwt.preferred_username".into()];
        assert_eq!(resolve_principal(&id, &paths), r"AFRICA\u");
    }
}
