//! The permissions model for the settings editor, plus the
//! validation rules the editor enforces.
//!
//! Serialized form matches the `rustpack permissions get/set --json`
//! document exactly (same fields, kebab-case `network`, lowercase
//! `access`, env as names only). rustpack stores these permissions
//! in the deployed app's `flatpack.toml` `[permissions]` section —
//! the GUI never reads or writes that file itself; it only ever
//! sends this model to the CLI.
//!
//! ```json
//! {"api_version": 1, "app_id": "io.crates.serde",
//!  "network": "none" | "crates-io-only" | "full",
//!  "filesystem": [{"path": "...", "access": "read" | "write"}],
//!  "env": ["VAR"], "devices": ["dri", "usb"], "registry": false}
//! ```

use serde::{Deserialize, Serialize};

/// Network permission. Serialized kebab-case in TOML.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "kebab-case")]
pub enum NetworkPermission {
    #[default]
    None,
    CratesIoOnly,
    Full,
}

impl NetworkPermission {
    pub fn as_str(&self) -> &'static str {
        match self {
            NetworkPermission::None => "none",
            NetworkPermission::CratesIoOnly => "crates-io-only",
            NetworkPermission::Full => "full",
        }
    }

    pub fn all() -> [NetworkPermission; 3] {
        [
            NetworkPermission::None,
            NetworkPermission::CratesIoOnly,
            NetworkPermission::Full,
        ]
    }
}

impl std::fmt::Display for NetworkPermission {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Filesystem access level.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum FsAccess {
    Read,
    Write,
}

impl std::fmt::Display for FsAccess {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            FsAccess::Read => f.write_str("read"),
            FsAccess::Write => f.write_str("write"),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FilesystemPermission {
    /// `home`, `host`, an absolute path, or `~/...`.
    pub path: String,
    pub access: FsAccess,
}

impl FilesystemPermission {
    pub fn read(path: &str) -> Self {
        Self { path: path.to_string(), access: FsAccess::Read }
    }
    pub fn write(path: &str) -> Self {
        Self { path: path.to_string(), access: FsAccess::Write }
    }
}

/// The `[permissions]` section. Defaults match rustpack's synthesized
/// installs except network (synthesized = crates-io-only; see
/// [`Permissions::synthesized_default`]).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Permissions {
    #[serde(default)]
    pub network: NetworkPermission,
    #[serde(default)]
    pub filesystem: Vec<FilesystemPermission>,
    /// Environment variable NAMES only (never `NAME=value`).
    #[serde(default)]
    pub env: Vec<String>,
    /// Devices: `dri`, `input`, `sound`, `usb`, ...
    #[serde(default)]
    pub devices: Vec<String>,
    /// May the app read the local cargo registry cache?
    #[serde(default)]
    pub registry: bool,
}

impl Permissions {
    /// What `rustpack install <name>@<version>` synthesizes for a plain
    /// crate: network crates-io-only, registry true, nothing else.
    pub fn synthesized_default() -> Self {
        Self {
            network: NetworkPermission::CratesIoOnly,
            filesystem: vec![],
            env: vec![],
            devices: vec![],
            registry: true,
        }
    }
}

/// Devices the settings editor offers as checkboxes.
pub const KNOWN_DEVICES: &[&str] = &["dri", "input", "sound", "usb"];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn network_serializes_kebab_case() {
        assert_eq!(serde_json::to_string(&NetworkPermission::CratesIoOnly).unwrap(), "\"crates-io-only\"");
        assert_eq!(serde_json::to_string(&NetworkPermission::None).unwrap(), "\"none\"");
        assert_eq!(serde_json::to_string(&NetworkPermission::Full).unwrap(), "\"full\"");
    }

    #[test]
    fn fs_access_serializes_lowercase() {
        assert_eq!(serde_json::to_string(&FsAccess::Read).unwrap(), "\"read\"");
        assert_eq!(serde_json::to_string(&FsAccess::Write).unwrap(), "\"write\"");
    }

    #[test]
    fn permissions_toml_roundtrip() {
        let p = Permissions {
            network: NetworkPermission::CratesIoOnly,
            filesystem: vec![
                FilesystemPermission::read("home"),
                FilesystemPermission::write("~/docs"),
            ],
            env: vec!["RUSTPACK_APP_ID".into()],
            devices: vec!["dri".into()],
            registry: true,
        };
        let toml_text = toml::to_string(&p).unwrap();
        let back: Permissions = toml::from_str(&toml_text).unwrap();
        assert_eq!(p, back);
    }

    #[test]
    fn permissions_missing_fields_default() {
        // A flatpack.toml with only [permissions] network = "none" must parse.
        let p: Permissions = toml::from_str("network = \"none\"\n").unwrap();
        assert_eq!(p.network, NetworkPermission::None);
        assert!(p.filesystem.is_empty());
        assert!(p.env.is_empty());
        assert!(!p.registry);
    }

    #[test]
    fn synthesized_default_matches_rustpack() {
        let p = Permissions::synthesized_default();
        assert_eq!(p.network, NetworkPermission::CratesIoOnly);
        assert!(p.registry);
        assert!(p.filesystem.is_empty());
        assert!(p.env.is_empty());
        assert!(p.devices.is_empty());
    }
}
