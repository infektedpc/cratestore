//! Crate name <-> rustpack app id mapping, and app-id validation.
//!
//! Contract (from rustpack-core `validate_app_id` and rustpack-cli
//! `synthesize_manifest`, re-read 2026-11-21): a synthesized install gets
//! id `io.crates.<crate name with '-' replaced by '_'>`, e.g. serde ->
//! `io.crates.serde`, my-cool-crate -> `io.crates.my_cool_crate`.
//! App ids are reverse-DNS: at least 3 dot components, domain parts
//! lowercase, last part may start uppercase, components `[A-Za-z0-9_-]`
//! starting with a letter.

/// Map a crates.io crate name to its rustpack app id.
pub fn crate_to_app_id(crate_name: &str) -> String {
    format!("io.crates.{}", crate_name.replace('-', "_"))
}

/// Validate a reverse-DNS app id (mirrors rustpack-core::validate_app_id).
pub fn validate_app_id(id: &str) -> Result<(), String> {
    let parts: Vec<&str> = id.split('.').collect();
    if parts.len() < 3 {
        return Err(format!(
            "app id {id:?} must have at least 3 dot-separated components (e.g. org.example.Hello)"
        ));
    }
    for (i, part) in parts.iter().enumerate() {
        if part.is_empty() {
            return Err(format!("app id {id:?} has an empty component"));
        }
        let mut chars = part.chars();
        let first = chars.next().unwrap();
        let last = i == parts.len() - 1;
        if last {
            if !first.is_ascii_alphabetic() {
                return Err(format!(
                    "app id {id:?}: component {part:?} must start with a letter"
                ));
            }
        } else if !first.is_ascii_lowercase() {
            return Err(format!(
                "app id {id:?}: domain component {part:?} must start with a lowercase letter"
            ));
        }
        if !part
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
        {
            return Err(format!(
                "app id {id:?}: component {part:?} may only contain [A-Za-z0-9_-]"
            ));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mapping_simple() {
        assert_eq!(crate_to_app_id("serde"), "io.crates.serde");
    }

    #[test]
    fn mapping_dashes_to_underscores() {
        assert_eq!(crate_to_app_id("my-cool-crate"), "io.crates.my_cool_crate");
        assert_eq!(crate_to_app_id("tokio-util"), "io.crates.tokio_util");
    }

    #[test]
    fn mapping_result_is_valid_app_id() {
        for name in ["serde", "my-cool-crate", "rand", "a-b-c"] {
            let id = crate_to_app_id(name);
            assert!(validate_app_id(&id).is_ok(), "{id} should validate");
        }
    }

    #[test]
    fn app_id_ok() {
        assert!(validate_app_id("org.example.Hello").is_ok());
        assert!(validate_app_id("io.crates.foo-bar").is_ok());
        assert!(validate_app_id("io.crates.serde").is_ok());
    }

    #[test]
    fn app_id_too_few_components() {
        assert!(validate_app_id("hello").is_err());
        assert!(validate_app_id("org.example").is_err());
    }

    #[test]
    fn app_id_uppercase_domain_rejected() {
        assert!(validate_app_id("Org.example.Hello").is_err());
    }

    #[test]
    fn app_id_empty_component_rejected() {
        assert!(validate_app_id("org..Hello").is_err());
    }

    #[test]
    fn app_id_leading_digit_rejected() {
        assert!(validate_app_id("1org.example.Hello").is_err());
        assert!(validate_app_id("org.example.1Hello").is_err());
    }
}
