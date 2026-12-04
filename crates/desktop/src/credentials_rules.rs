//! Studio email/password rules (same rules as botflow_security::credentials).
//! Kept local so the web (WASM) target does not pull ring / clang.

/// True when `s` looks like a usable email address (local@domain.tld).
pub fn is_valid_email(s: &str) -> bool {
    let s = s.trim();
    if s.is_empty() || s.len() > 254 || s.contains(char::is_whitespace) {
        return false;
    }
    let Some((local, domain)) = s.split_once('@') else {
        return false;
    };
    if local.is_empty() || local.len() > 64 || domain.is_empty() {
        return false;
    }
    if local.starts_with('.') || local.ends_with('.') || local.contains("..") {
        return false;
    }
    if domain.starts_with('.') || domain.ends_with('.') || domain.contains("..") {
        return false;
    }
    if !domain.contains('.') {
        return false;
    }
    let mut labels = domain.split('.');
    let mut count = 0usize;
    for label in labels.by_ref() {
        count += 1;
        if label.is_empty() || label.len() > 63 {
            return false;
        }
        if label.starts_with('-') || label.ends_with('-') {
            return false;
        }
        if !label.chars().all(|c| c.is_ascii_alphanumeric() || c == '-') {
            return false;
        }
    }
    if count < 2 {
        return false;
    }
    let tld = domain.rsplit('.').next().unwrap_or("");
    tld.len() >= 2 && tld.chars().all(|c| c.is_ascii_alphabetic())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PasswordChecks {
    pub over_8_chars: bool,
    pub has_number: bool,
    pub has_special: bool,
    pub has_upper_and_lower: bool,
}

impl PasswordChecks {
    pub fn evaluate(password: &str) -> Self {
        let has_upper = password.chars().any(|c| c.is_ascii_uppercase());
        let has_lower = password.chars().any(|c| c.is_ascii_lowercase());
        Self {
            over_8_chars: password.chars().count() > 8,
            has_number: password.chars().any(|c| c.is_ascii_digit()),
            has_special: password.chars().any(|c| !c.is_ascii_alphanumeric()),
            has_upper_and_lower: has_upper && has_lower,
        }
    }

    pub fn ok(self) -> bool {
        self.over_8_chars && self.has_number && self.has_special && self.has_upper_and_lower
    }

    pub fn checklist() -> &'static [(&'static str, fn(&Self) -> bool)] {
        &[
            ("Password must be over 8 characters", |c| c.over_8_chars),
            ("Password must contain 1 number", |c| c.has_number),
            ("Password must contain 1 special character", |c| c.has_special),
            (
                "Password must contain 1 upper case and 1 lower case letter",
                |c| c.has_upper_and_lower,
            ),
        ]
    }
}

pub fn validate_email(email: &str) -> Result<(), &'static str> {
    if email.trim().is_empty() {
        return Err("Email is required");
    }
    if !is_valid_email(email) {
        return Err("Enter a valid email address");
    }
    Ok(())
}

pub fn validate_password(password: &str) -> Result<(), &'static str> {
    let checks = PasswordChecks::evaluate(password);
    if checks.ok() {
        return Ok(());
    }
    for (label, test) in PasswordChecks::checklist() {
        if !test(&checks) {
            return Err(*label);
        }
    }
    Err("Password does not meet requirements")
}