//! Validation rules for the settings editor.
//!
//! - Filesystem paths must be `home`, `host`, `~/...`, or absolute.
//! - No duplicate filesystem paths.
//! - Env entries are NAMES only, `[A-Z0-9_]+` (uppercase by convention;
//!   rustpack stores names, never values).

use crate::permissions::{FilesystemPermission, Permissions};

/// Is `path` an acceptable filesystem permission path?
/// Accepts `home`, `host`, `~/...`, and absolute paths (`/...`).
pub fn valid_fs_path(path: &str) -> bool {
    if path.is_empty() {
        return false;
    }
    match path {
        "home" | "host" => true,
        _ if path.starts_with("~/") => path.len() > 2,
        _ => path.starts_with('/'),
    }
}

/// Is `name` an acceptable env var name? `[A-Z0-9_]+`, must not start
/// with a digit.
pub fn valid_env_name(name: &str) -> bool {
    !name.is_empty()
        && name
            .chars()
            .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_')
        && !name.chars().next().unwrap().is_ascii_digit()
}

/// Validate a whole [`Permissions`] value the way the settings editor
/// does before saving. Returns a list of human-readable problems
/// (empty = valid).
pub fn validate_permissions(perms: &Permissions) -> Vec<String> {
    let mut problems = vec![];
    let mut seen_paths: Vec<&str> = vec![];
    for fs in &perms.filesystem {
        if !valid_fs_path(&fs.path) {
            problems.push(format!(
                "filesystem path {:?} must be home, host, ~/..., or an absolute path",
                fs.path
            ));
        }
        if seen_paths.contains(&fs.path.as_str()) {
            problems.push(format!("duplicate filesystem path {:?}", fs.path));
        } else {
            seen_paths.push(fs.path.as_str());
        }
    }
    let mut seen_env: Vec<&str> = vec![];
    for name in &perms.env {
        if !valid_env_name(name) {
            problems.push(format!(
                "env var name {name:?} must be [A-Z0-9_]+ and not start with a digit (names only, no values)"
            ));
        }
        if seen_env.contains(&name.as_str()) {
            problems.push(format!("duplicate env var {name:?}"));
        } else {
            seen_env.push(name.as_str());
        }
    }
    problems
}

/// Validate a single filesystem entry (path + access) before adding it
/// to a list. `existing` is the current list, for duplicate detection.
pub fn validate_fs_entry(
    path: &str,
    existing: &[FilesystemPermission],
) -> Result<(), String> {
    if !valid_fs_path(path) {
        return Err(format!(
            "path {path:?} must be home, host, ~/..., or an absolute path"
        ));
    }
    if existing.iter().any(|f| f.path == path) {
        return Err(format!("path {path:?} is already in the list"));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::permissions::{FsAccess, NetworkPermission};

    #[test]
    fn fs_path_home_host_tilde_absolute_ok() {
        for p in ["home", "host", "~/docs", "~/.config", "/etc/passwd", "/"] {
            assert!(valid_fs_path(p), "{p} should be valid");
        }
    }

    #[test]
    fn fs_path_relative_rejected() {
        for p in ["", "docs", "relative/path", "./x", "../x", "~", "HOME"] {
            assert!(!valid_fs_path(p), "{p} should be rejected");
        }
    }

    #[test]
    fn env_name_ok() {
        for n in ["PATH", "RUSTPACK_APP_ID", "HOME", "A1_B2", "X"] {
            assert!(valid_env_name(n), "{n} should be valid");
        }
    }

    #[test]
    fn env_name_rejected() {
        // lowercase, values, spaces, leading digit, empty
        for n in ["", "path", "FOO=bar", "FOO BAR", "1ABC", "foo-bar", "A-B"] {
            assert!(!valid_env_name(n), "{n} should be rejected");
        }
    }

    #[test]
    fn validate_permissions_clean() {
        let p = Permissions {
            network: NetworkPermission::Full,
            filesystem: vec![
                FilesystemPermission::read("home"),
                FilesystemPermission::write("~/docs"),
            ],
            env: vec!["FOO".into()],
            devices: vec!["dri".into()],
            registry: true,
        };
        assert!(validate_permissions(&p).is_empty());
    }

    #[test]
    fn validate_permissions_bad_path() {
        let p = Permissions {
            filesystem: vec![FilesystemPermission::read("relative/path")],
            ..Default::default()
        };
        let problems = validate_permissions(&p);
        assert_eq!(problems.len(), 1);
        assert!(problems[0].contains("relative/path"));
    }

    #[test]
    fn validate_permissions_duplicate_path() {
        let p = Permissions {
            filesystem: vec![
                FilesystemPermission::read("home"),
                FilesystemPermission::write("home"),
            ],
            ..Default::default()
        };
        let problems = validate_permissions(&p);
        assert!(problems.iter().any(|m| m.contains("duplicate")));
    }

    #[test]
    fn validate_permissions_bad_env() {
        let p = Permissions {
            env: vec!["lowercase".into(), "HAS=VALUE".into()],
            ..Default::default()
        };
        let problems = validate_permissions(&p);
        assert_eq!(problems.len(), 2);
    }

    #[test]
    fn validate_permissions_duplicate_env() {
        let p = Permissions {
            env: vec!["FOO".into(), "FOO".into()],
            ..Default::default()
        };
        assert!(validate_permissions(&p).iter().any(|m| m.contains("duplicate")));
    }

    #[test]
    fn validate_fs_entry_rejects_bad_and_dupes() {
        let existing = vec![FilesystemPermission::read("home")];
        assert!(validate_fs_entry("relative", &existing).is_err());
        assert!(validate_fs_entry("home", &existing).is_err());
        assert!(validate_fs_entry("~/docs", &existing).is_ok());
        assert!(validate_fs_entry("/tmp", &existing).is_ok());
    }

    #[test]
    fn validate_fs_entry_rejects_empty() {
        assert!(validate_fs_entry("", &[]).is_err());
    }

    #[test]
    fn fs_access_display() {
        assert_eq!(FsAccess::Read.to_string(), "read");
        assert_eq!(FsAccess::Write.to_string(), "write");
    }
}
