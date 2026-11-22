//! The thin rustpack client: every operation the GUI performs goes
//! through the `rustpack` CLI as JSON, never through the store
//! directory, never through a manifest file, never through a
//! crates.io HTTP call of its own.
//!
//! The contract (see the rustpack README, `api_version: 1`):
//! - `rustpack search <q> --sort <s> --limit <n> --json`
//! - `rustpack search --category <slug> --sort <s> --limit <n> --json`
//! - `rustpack info <name-or-id> --json`
//! - `rustpack list --json`
//! - `rustpack permissions get <app-id> --json`
//! - `rustpack permissions set <app-id> --json '<json>'`
//! - `rustpack install <name>@<version>` (streaming, human output)
//! - `rustpack run <app-id>` / `rustpack uninstall <app-id>`
//!
//! Every `--json` document is checked for `"api_version": 1` before
//! it is trusted. A mismatch is an error, not a silent misread.
//!
//! Two honest consequences of the crates.io API, carried here:
//! - The *search* endpoint omits per-crate keywords, categories and
//!   license (they arrive as `[]`/`null`). Full label/link fields
//!   come from `info`. Category browsing therefore goes through the
//!   `--category` filter, and [`RustpackCli::search_category`]
//!   stamps the returned crates with the requested slug (the server
//!   filtered them, so the label is true) so the sidebar filter and
//!   the category sections keep working.
//! - `rustpack run` is a blocking CLI call; launching an app for the
//!   Launch/Close buttons is done by [`crate::process::ProcessManager`],
//!   which spawns `rustpack run` as a tracked child — still a CLI
//!   call, never a direct binary exec from the store.

use crate::catalog::{CrateDetail, CrateSummary, CrateVersion, SortOrder};
use crate::permissions::Permissions;
use serde::Deserialize;
use std::ffi::OsString;
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

pub type ClientError = String;

/// `metadata.json` for one installed app, as `rustpack list --json`
/// reports it (same fields, same names).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct AppMeta {
    pub app_id: String,
    pub name: String,
    pub version: String,
    pub toolchain: String,
    pub target: String,
    pub branch: String,
    pub binary_name: String,
    pub binary_sha256: String,
    pub installed_at_unix: u64,
}

/// An installed app as the GUI sees it: store metadata plus the
/// permissions the CLI reports for it. No paths: the GUI never needs
/// to know where the store lives.
#[derive(Debug, Clone)]
pub struct InstalledApp {
    pub meta: AppMeta,
    pub permissions: Permissions,
}

impl InstalledApp {
    pub fn sha_prefix(&self) -> String {
        self.meta.binary_sha256.chars().take(12).collect()
    }
}

/// Find the rustpack binary: PATH, then the debug build, then the
/// release build under ~/workspace/rustpack.
pub fn find_rustpack() -> Option<PathBuf> {
    if let Ok(paths) = std::env::var("PATH") {
        for dir in std::env::split_paths(&paths) {
            let cand = dir.join("rustpack");
            if cand.is_file() {
                return Some(cand);
            }
        }
    }
    if let Some(home) = std::env::var_os("HOME") {
        for sub in [
            "workspace/rustpack/target/debug/rustpack",
            "workspace/rustpack/target/release/rustpack",
        ] {
            let cand = PathBuf::from(&home).join(sub);
            if cand.is_file() {
                return Some(cand);
            }
        }
    }
    None
}

/// Argv for `rustpack install <name>@<version>`.
pub fn install_args(crate_name: &str, version: &str) -> Vec<String> {
    vec!["install".to_string(), format!("{crate_name}@{version}")]
}

/// Argv for `rustpack run <app-id> [-- args]`.
pub fn run_args(app_id: &str, extra_args: &[String]) -> Vec<String> {
    let mut v = vec!["run".to_string(), app_id.to_string()];
    if !extra_args.is_empty() {
        v.push("--".to_string());
        v.extend(extra_args.iter().cloned());
    }
    v
}

/// Argv for `rustpack uninstall <app-id>`.
pub fn uninstall_args(app_id: &str) -> Vec<String> {
    vec!["uninstall".to_string(), app_id.to_string()]
}

/// Argv for `rustpack list --json`.
pub fn list_args() -> Vec<String> {
    vec!["list".to_string(), "--json".to_string()]
}

/// The `rustpack` CLI, located once, invoked for everything. Extra
/// environment (e.g. a scratch `XDG_DATA_HOME` for tests) is passed
/// to every child process; the GUI passes none.
#[derive(Debug, Clone)]
pub struct RustpackCli {
    binary: PathBuf,
    env: Vec<(OsString, OsString)>,
}

impl RustpackCli {
    pub fn new(binary: PathBuf) -> Self {
        Self { binary, env: vec![] }
    }

    pub fn with_env(binary: PathBuf, env: Vec<(OsString, OsString)>) -> Self {
        Self { binary, env }
    }

    /// Locate the CLI the way the GUI does (see [`find_rustpack`]).
    pub fn from_find() -> Option<Self> {
        find_rustpack().map(Self::new)
    }

    pub fn binary(&self) -> &Path {
        &self.binary
    }

    fn command(&self, args: &[String]) -> Command {
        let mut cmd = Command::new(&self.binary);
        cmd.args(args);
        cmd.envs(self.env.iter().cloned());
        cmd
    }

    /// Run the CLI with `args`, capturing stdout+stderr combined.
    /// Returns (success, combined output).
    pub fn run(&self, args: &[String]) -> Result<(bool, String), ClientError> {
        let out = self
            .command(args)
            .output()
            .map_err(|e| format!("cannot run rustpack: {e}"))?;
        let mut combined = String::from_utf8_lossy(&out.stdout).to_string();
        let stderr = String::from_utf8_lossy(&out.stderr);
        if !stderr.is_empty() {
            if !combined.is_empty() {
                combined.push('\n');
            }
            combined.push_str(&stderr);
        }
        Ok((out.status.success(), combined))
    }

    /// Run the CLI with `args` and parse stdout as a JSON document.
    /// A non-zero exit is an error carrying the CLI's own output.
    pub fn run_json(&self, args: &[String]) -> Result<serde_json::Value, ClientError> {
        let out = self
            .command(args)
            .output()
            .map_err(|e| format!("cannot run rustpack: {e}"))?;
        let stdout = String::from_utf8_lossy(&out.stdout);
        if !out.status.success() {
            let stderr = String::from_utf8_lossy(&out.stderr);
            return Err(format!(
                "rustpack {} failed: {}{}",
                args.join(" "),
                stdout.trim(),
                if stderr.is_empty() { String::new() } else { format!("\n{stderr}") }
            ));
        }
        serde_json::from_str(&stdout)
            .map_err(|e| format!("rustpack {} returned invalid JSON: {e}", args.join(" ")))
    }

    /// Run the CLI with `args`, streaming each stdout/stderr line to
    /// `on_line` as it arrives (live install progress), and return
    /// Ok(full output) on success or Err(full output) on failure.
    pub fn run_streaming<F: FnMut(&str)>(
        &self,
        args: &[String],
        mut on_line: F,
    ) -> Result<String, ClientError> {
        let mut child = self
            .command(args)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| format!("cannot run rustpack: {e}"))?;
        let mut output = String::new();
        if let Some(stdout) = child.stdout.take() {
            for line in BufReader::new(stdout).lines() {
                match line {
                    Ok(l) => {
                        on_line(&l);
                        output.push_str(&l);
                        output.push('\n');
                    }
                    Err(_) => break,
                }
            }
        }
        if let Some(stderr) = child.stderr.take() {
            for line in BufReader::new(stderr).lines() {
                match line {
                    Ok(l) => {
                        on_line(&l);
                        output.push_str(&l);
                        output.push('\n');
                    }
                    Err(_) => break,
                }
            }
        }
        let status = child.wait().map_err(|e| format!("cannot wait for rustpack: {e}"))?;
        if status.success() {
            Ok(output)
        } else {
            Err(output)
        }
    }

    /// Search crates.io through the CLI. Empty query = browse-all.
    /// Returns at most 20 results (the GUI page size).
    pub fn search(&self, query: &str, sort: SortOrder) -> Result<Vec<CrateSummary>, ClientError> {
        self.search_scoped(query, None, sort, 20)
    }

    /// List crates in one crates.io category through the CLI.
    /// The returned summaries are stamped with the requested slug
    /// (see the module docs: the server filtered them, so the label
    /// is true, and the sidebar filter needs it).
    pub fn search_category(
        &self,
        category_slug: &str,
        sort: SortOrder,
        limit: usize,
    ) -> Result<Vec<CrateSummary>, ClientError> {
        let mut out = self.search_scoped("", Some(category_slug), sort, limit)?;
        for c in &mut out {
            if c.categories.is_empty() {
                c.categories = vec![category_slug.to_string()];
            }
        }
        Ok(out)
    }

    fn search_scoped(
        &self,
        query: &str,
        category: Option<&str>,
        sort: SortOrder,
        limit: usize,
    ) -> Result<Vec<CrateSummary>, ClientError> {
        let mut args = vec![
            "search".to_string(),
            query.to_string(),
            "--sort".to_string(),
            sort.api_param().to_string(),
            "--limit".to_string(),
            limit.to_string(),
            "--json".to_string(),
        ];
        if let Some(cat) = category {
            args.push("--category".to_string());
            args.push(cat.to_string());
        }
        let doc = self.run_json(&args)?;
        parse_search_json(&serde_json::to_string(&doc).unwrap())
    }

    /// Full detail for one crate through `rustpack info --json`.
    pub fn fetch_detail(&self, name: &str) -> Result<CrateDetail, ClientError> {
        let doc = self.run_json(&["info".to_string(), name.to_string(), "--json".to_string()])?;
        match parse_info_json(&serde_json::to_string(&doc).unwrap())? {
            InfoDoc::Crate(detail) => Ok(detail),
            InfoDoc::Installed { meta, .. } => Err(format!(
                "{} is an installed app ({}), not a crate",
                name, meta.app_id
            )),
        }
    }

    /// Installed apps through `rustpack list --json`, each with its
    /// permissions from `rustpack permissions get --json`. An app
    /// whose permissions cannot be read is skipped (same rule the
    /// old direct store reader used for unreadable metadata).
    pub fn list_installed(&self) -> Result<Vec<InstalledApp>, ClientError> {
        let doc = self.run_json(&list_args())?;
        let metas = parse_list_json(&serde_json::to_string(&doc).unwrap())?;
        let mut out = vec![];
        for meta in metas {
            if let Ok(perms) = self.get_permissions(&meta.app_id) {
                out.push(InstalledApp { meta, permissions: perms });
            }
        }
        out.sort_by(|a, b| a.meta.app_id.cmp(&b.meta.app_id));
        Ok(out)
    }

    /// One app's permissions through
    /// `rustpack permissions get <app-id> --json`.
    pub fn get_permissions(&self, app_id: &str) -> Result<Permissions, ClientError> {
        let doc = self.run_json(&[
            "permissions".to_string(),
            "get".to_string(),
            app_id.to_string(),
            "--json".to_string(),
        ])?;
        let (_, perms) = parse_permissions_json(&serde_json::to_string(&doc).unwrap())?;
        Ok(perms)
    }

    /// Replace one app's permissions through
    /// `rustpack permissions set <app-id> --json '<json>'`. The CLI
    /// validates before writing; invalid values are refused and the
    /// stored permissions survive.
    pub fn set_permissions(&self, app_id: &str, perms: &Permissions) -> Result<(), ClientError> {
        let mut doc = serde_json::to_value(perms)
            .map_err(|e| format!("cannot serialize permissions: {e}"))?;
        doc["api_version"] = serde_json::json!(1);
        doc["app_id"] = serde_json::json!(app_id);
        let text = serde_json::to_string(&doc)
            .map_err(|e| format!("cannot serialize permissions: {e}"))?;
        let (ok, out) = self.run(&[
            "permissions".to_string(),
            "set".to_string(),
            app_id.to_string(),
            "--json".to_string(),
            text,
        ])?;
        if ok {
            Ok(())
        } else {
            Err(out.trim().to_string())
        }
    }

    /// Install `name@version` through the CLI, streaming progress
    /// lines to `on_line` (the Downloads page's live text).
    pub fn install_streaming<F: FnMut(&str)>(
        &self,
        name: &str,
        version: &str,
        on_line: F,
    ) -> Result<String, ClientError> {
        self.run_streaming(&install_args(name, version), on_line)
    }

    /// Uninstall through the CLI.
    pub fn uninstall(&self, app_id: &str) -> Result<(bool, String), ClientError> {
        self.run(&uninstall_args(app_id))
    }
}

/// What `rustpack info --json` returned: either a crate or an
/// installed app.
#[derive(Debug, Clone)]
pub enum InfoDoc {
    Crate(CrateDetail),
    Installed {
        meta: AppMeta,
        permissions: Permissions,
    },
}

fn check_api_version(doc: &serde_json::Value) -> Result<(), ClientError> {
    match doc.get("api_version").and_then(|v| v.as_u64()) {
        Some(1) => Ok(()),
        other => Err(format!(
            "rustpack JSON has api_version {other:?}, expected 1 — update the CLI or this client"
        )),
    }
}

fn json_str(v: &serde_json::Value, key: &str) -> Option<String> {
    v.get(key).and_then(|x| x.as_str()).map(|s| s.to_string())
}

fn json_u64(v: &serde_json::Value, key: &str) -> u64 {
    v.get(key).and_then(|x| x.as_u64()).unwrap_or(0)
}

fn json_word_list(v: &serde_json::Value, key: &str) -> Vec<String> {
    let mut out = vec![];
    if let Some(arr) = v.get(key).and_then(|x| x.as_array()) {
        for item in arr {
            if let Some(s) = item.as_str() {
                out.push(s.to_string());
            } else if let Some(s) = item.get("slug").and_then(|x| x.as_str()) {
                // crates.io category objects: {"slug": "command-line-utilities", ...}
                out.push(s.to_string());
            } else if let Some(s) = item.get("keyword").and_then(|x| x.as_str()) {
                // crates.io keyword objects: {"keyword": "serde", ...}
                out.push(s.to_string());
            } else if let Some(s) = item.get("id").and_then(|x| x.as_str()) {
                // Category objects also carry the slug as "id".
                out.push(s.to_string());
            } else if let Some(s) = item.get("category").and_then(|x| x.as_str()) {
                // Last resort: the display name ("Command Line Utilities").
                out.push(s.to_string());
            }
        }
    }
    out
}

fn summary_from_json(c: &serde_json::Value) -> Option<CrateSummary> {
    let name = json_str(c, "name")?;
    Some(CrateSummary {
        name,
        version: json_str(c, "newest_version")
            .or_else(|| json_str(c, "max_version"))
            .or_else(|| json_str(c, "default_version"))
            .unwrap_or_else(|| "0.0.0".to_string()),
        description: json_str(c, "description").unwrap_or_default(),
        downloads: json_u64(c, "downloads"),
        keywords: json_word_list(c, "keywords"),
        homepage: json_str(c, "homepage"),
        documentation: json_str(c, "documentation"),
        repository: json_str(c, "repository"),
        updated_at: json_str(c, "updated_at"),
        license: json_str(c, "license"),
        categories: json_word_list(c, "categories"),
    })
}

/// Parse a `rustpack search --json` document into summaries.
pub fn parse_search_json(text: &str) -> Result<Vec<CrateSummary>, ClientError> {
    let doc: serde_json::Value = serde_json::from_str(text)
        .map_err(|e| format!("cannot parse rustpack search JSON: {e}"))?;
    check_api_version(&doc)?;
    let mut out = vec![];
    if let Some(arr) = doc.get("results").and_then(|x| x.as_array()) {
        for c in arr {
            if let Some(s) = summary_from_json(c) {
                out.push(s);
            }
        }
    }
    Ok(out)
}

/// Parse a `rustpack info --json` document (crate or installed app).
pub fn parse_info_json(text: &str) -> Result<InfoDoc, ClientError> {
    let doc: serde_json::Value = serde_json::from_str(text)
        .map_err(|e| format!("cannot parse rustpack info JSON: {e}"))?;
    check_api_version(&doc)?;
    match doc.get("kind").and_then(|x| x.as_str()) {
        Some("crate") => {
            let summary = summary_from_json(&doc)
                .ok_or_else(|| "info JSON (crate) has no name".to_string())?;
            let mut versions = vec![];
            if let Some(arr) = doc.get("versions").and_then(|x| x.as_array()) {
                for v in arr {
                    if let Some(num) = json_str(v, "version") {
                        versions.push(CrateVersion {
                            num,
                            created_at: json_str(v, "created_at"),
                            downloads: json_u64(v, "downloads"),
                        });
                    }
                }
            }
            Ok(InfoDoc::Crate(CrateDetail {
                summary,
                versions,
                dependency_count: doc
                    .get("dependency_count")
                    .and_then(|x| x.as_u64())
                    .map(|n| n as usize),
            }))
        }
        Some("installed_app") => {
            // Note: this document uses "binary" (not "binary_name")
            // and "ref" = "app_id/target/branch", so build AppMeta
            // by hand rather than deserializing it.
            let ref_parts: Vec<String> = json_str(&doc, "ref")
                .map(|r| r.split('/').map(|s| s.to_string()).collect())
                .unwrap_or_default();
            let meta = AppMeta {
                app_id: json_str(&doc, "app_id")
                    .ok_or_else(|| "info JSON (installed) has no app_id".to_string())?,
                name: json_str(&doc, "name").unwrap_or_default(),
                version: json_str(&doc, "version").unwrap_or_default(),
                toolchain: json_str(&doc, "toolchain").unwrap_or_default(),
                target: ref_parts.get(1).cloned().unwrap_or_default(),
                branch: ref_parts.get(2).cloned().unwrap_or_default(),
                binary_name: json_str(&doc, "binary").unwrap_or_default(),
                binary_sha256: json_str(&doc, "binary_sha256").unwrap_or_default(),
                installed_at_unix: json_u64(&doc, "installed_at_unix"),
            };
            // Permissions ride on the same document (network /
            // filesystem / env / devices / registry).
            let perms: Permissions = serde_json::from_value(doc)
                .map_err(|e| format!("cannot parse installed-app permissions: {e}"))?;
            Ok(InfoDoc::Installed { meta, permissions: perms })
        }
        other => Err(format!("rustpack info JSON has unexpected kind {other:?}")),
    }
}

/// Parse a `rustpack list --json` document into installed-app
/// metadata (permissions are fetched separately, see
/// [`RustpackCli::list_installed`]).
pub fn parse_list_json(text: &str) -> Result<Vec<AppMeta>, ClientError> {
    let doc: serde_json::Value = serde_json::from_str(text)
        .map_err(|e| format!("cannot parse rustpack list JSON: {e}"))?;
    check_api_version(&doc)?;
    let mut out = vec![];
    if let Some(arr) = doc.get("apps").and_then(|x| x.as_array()) {
        for a in arr {
            let meta: AppMeta = serde_json::from_value(a.clone())
                .map_err(|e| format!("cannot parse installed-app entry: {e}"))?;
            out.push(meta);
        }
    }
    Ok(out)
}

/// Parse a `rustpack permissions get --json` document into
/// `(app_id, Permissions)`.
pub fn parse_permissions_json(text: &str) -> Result<(String, Permissions), ClientError> {
    let doc: serde_json::Value = serde_json::from_str(text)
        .map_err(|e| format!("cannot parse permissions JSON: {e}"))?;
    check_api_version(&doc)?;
    let app_id = json_str(&doc, "app_id")
        .ok_or_else(|| "permissions JSON has no \"app_id\"".to_string())?;
    let perms: Permissions = serde_json::from_value(doc)
        .map_err(|e| format!("cannot parse permissions object: {e}"))?;
    Ok((app_id, perms))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::permissions::{FsAccess, NetworkPermission};

    pub const SEARCH_JSON: &str = r#"{
        "api_version": 1, "query": "serde", "category": null, "sort": "downloads",
        "results": [
            {"name":"serde","newest_version":"1.0.229",
             "description":"A generic serialization/deserialization framework",
             "downloads":1756634681,"recent_downloads":454996916,
             "keywords":[],"license":"MIT","categories":["data-structures"],
             "homepage":"https://serde.rs","documentation":"https://docs.rs/serde",
             "repository":"https://github.com/serde-rs/serde"},
            {"name":"tokio","newest_version":"1.48.0","description":null,
             "downloads":900,"recent_downloads":10,"keywords":["async"],
             "license":null,"categories":[],"homepage":null,
             "documentation":null,"repository":null}
        ]}"#;

    pub const INFO_CRATE_JSON: &str = r#"{
        "api_version": 1, "kind": "crate", "name": "cowsay",
        "description": "cowsay is a program.",
        "downloads": 12904, "recent_downloads": 2828,
        "newest_version": "0.14.0",
        "homepage": null, "documentation": null,
        "repository": "https://github.com/prabirshrestha/cowsay.rs",
        "license": "MIT", "keywords": ["ascii"],
        "categories": ["command-line-utilities"],
        "versions": [
            {"version":"0.14.0","downloads":6504,"yanked":false,"license":"MIT",
             "checksum":"aaa","created_at":"2024-01-02T03:04:05Z"},
            {"version":"0.10.0","downloads":100,"yanked":true,"license":null,
             "checksum":"bbb","created_at":null}
        ],
        "dependency_count": 2}"#;

    pub const INFO_INSTALLED_JSON: &str = r#"{
        "api_version": 1, "kind": "installed_app",
        "app_id": "org.example.Hello", "name": "hello-rustpack",
        "version": "0.1.0", "ref": "org.example.Hello/x86_64-unknown-linux-gnu/stable",
        "toolchain": "stable-1.99.1", "binary": "hello-rustpack",
        "binary_sha256": "867f71a0",
        "installed_at_unix": 1795302416,
        "network": "none", "filesystem": [],
        "env": ["RUSTPACK_APP_ID"], "devices": [], "registry": false}"#;

    pub const LIST_JSON: &str = r#"{
        "api_version": 1,
        "apps": [
            {"app_id":"io.crates.serde","name":"serde","version":"1.0.229",
             "toolchain":"stable-1.99.1","target":"x86_64-unknown-linux-gnu",
             "branch":"stable","binary_name":"serde",
             "binary_sha256":"ab00000000000000000000000000000000000000000000000000000000000000",
             "installed_at_unix": 1764000000},
            {"app_id":"org.example.Hello","name":"hello-rustpack","version":"0.1.0",
             "toolchain":"stable-1.99.1","target":"x86_64-unknown-linux-gnu",
             "branch":"stable","binary_name":"hello-rustpack",
             "binary_sha256":"cd00000000000000000000000000000000000000000000000000000000000000",
             "installed_at_unix": 1764000001}
        ],
        "runtimes": []}"#;

    pub const PERMISSIONS_JSON: &str = r#"{
        "api_version": 1, "app_id": "io.crates.serde",
        "network": "crates-io-only",
        "filesystem": [{"path": "~/docs", "access": "write"}],
        "env": ["MY_VAR"], "devices": ["usb"], "registry": true}"#;

    #[test]
    fn parse_search_object_forms_for_keywords_and_categories() {
        // The crates.io detail endpoint returns categories as
        // objects ({"category": ..., "slug": ...}) and keywords as
        // objects ({"keyword": ...}); the parser accepts both that
        // and plain strings.
        let doc = r#"{"api_version":1,"results":[
            {"name":"x","newest_version":"1.0.0","description":"d","downloads":5,
             "keywords":[{"keyword":"serde"},{"keyword":"json"}],
             "categories":[{"category":"Command Line Utilities","slug":"command-line-utilities"}]}
        ]}"#;
        let crates = parse_search_json(doc).unwrap();
        assert_eq!(crates[0].keywords, vec!["serde", "json"]);
        assert_eq!(crates[0].categories, vec!["command-line-utilities"]);
    }

    #[test]
    fn parse_search_missing_results_is_empty() {
        assert!(parse_search_json(r#"{"api_version":1}"#).unwrap().is_empty());
        assert!(parse_search_json(r#"{"api_version":1,"results":null}"#).unwrap().is_empty());
    }

    #[test]
    fn parse_search_version_fallbacks() {
        let doc = r#"{"api_version":1,"results":[
            {"name":"a","max_version":"2.0.0"},
            {"name":"b"}
        ]}"#;
        let crates = parse_search_json(doc).unwrap();
        assert_eq!(crates[0].version, "2.0.0");
        assert_eq!(crates[1].version, "0.0.0");
    }

    #[test]
    fn summary_skips_entries_without_name() {
        let doc = r#"{"api_version":1,"results":[
            {"description":"no name here"},
            {"name":"ok","newest_version":"1.0.0"}
        ]}"#;
        let crates = parse_search_json(doc).unwrap();
        assert_eq!(crates.len(), 1);
        assert_eq!(crates[0].name, "ok");
    }

    #[test]
    fn parse_info_crate_minimal_defaults() {
        let doc = r#"{"api_version":1,"kind":"crate","name":"tiny",
            "newest_version":"0.1.0"}"#;
        let InfoDoc::Crate(d) = parse_info_json(doc).unwrap() else {
            panic!("expected crate detail")
        };
        assert!(d.versions.is_empty());
        assert_eq!(d.dependency_count, None);
        assert_eq!(d.summary.description, "");
    }

    #[test]
    fn parse_info_crate_keeps_yanked_versions() {
        // Yanked versions still show in the detail page's version list.
        let doc = r#"{"api_version":1,"kind":"crate","name":"y",
            "newest_version":"1.0.0",
            "versions":[{"version":"0.9.0","downloads":3,"yanked":true}]}"#;
        let InfoDoc::Crate(d) = parse_info_json(doc).unwrap() else {
            panic!("expected crate detail")
        };
        assert_eq!(d.versions.len(), 1);
        assert_eq!(d.versions[0].num, "0.9.0");
    }

    #[test]
    fn parse_info_installed_ref_parsing() {
        let InfoDoc::Installed { meta, .. } = parse_info_json(INFO_INSTALLED_JSON).unwrap()
        else {
            panic!("expected installed app")
        };
        assert_eq!(meta.target, "x86_64-unknown-linux-gnu");
        assert_eq!(meta.branch, "stable");
        assert_eq!(meta.binary_name, "hello-rustpack");
    }

    #[test]
    fn parse_list_rejects_malformed_app_entry() {
        let doc = r#"{"api_version":1,"apps":[{"app_id":"io.crates.x"}]}"#;
        assert!(parse_list_json(doc).is_err());
    }

    #[test]
    fn parse_list_no_apps_key_is_empty() {
        assert!(parse_list_json(r#"{"api_version":1,"runtimes":[]}"#).unwrap().is_empty());
    }

    #[test]
    fn parse_permissions_missing_app_id_errors() {
        assert!(parse_permissions_json(r#"{"api_version":1,"network":"none"}"#).is_err());
    }

    #[test]
    fn parse_permissions_extra_fields_ignored() {
        // Future CLI fields must not break this client.
        let doc = r#"{"api_version":1,"app_id":"io.crates.serde","network":"none",
            "future_field":{"nested":true},"another":42}"#;
        let (id, perms) = parse_permissions_json(doc).unwrap();
        assert_eq!(id, "io.crates.serde");
        assert_eq!(perms.network, NetworkPermission::None);
    }

    #[test]
    fn parse_search_full_and_nulls() {
        let crates = parse_search_json(SEARCH_JSON).unwrap();
        assert_eq!(crates.len(), 2);
        let s = &crates[0];
        assert_eq!(s.name, "serde");
        assert_eq!(s.version, "1.0.229");
        assert_eq!(s.description, "A generic serialization/deserialization framework");
        assert_eq!(s.downloads, 1_756_634_681);
        assert_eq!(s.license.as_deref(), Some("MIT"));
        assert_eq!(s.categories, vec!["data-structures"]);
        assert_eq!(s.homepage.as_deref(), Some("https://serde.rs"));
        // Nulls become empty / None, never a crash.
        let t = &crates[1];
        assert_eq!(t.description, "");
        assert_eq!(t.description_or_placeholder(), "(no description)");
        assert_eq!(t.keywords, vec!["async"]);
        assert!(t.license.is_none());
        assert!(t.categories.is_empty());
    }

    #[test]
    fn parse_search_rejects_wrong_api_version_and_bad_json() {
        assert!(parse_search_json(r#"{"api_version":2,"results":[]}"#).is_err());
        assert!(parse_search_json(r#"{"results":[]}"#).is_err());
        assert!(parse_search_json("not json").is_err());
        assert!(parse_search_json(r#"{"api_version":1,"results":[]}"#).unwrap().is_empty());
    }

    #[test]
    fn parse_info_crate() {
        let doc = parse_info_json(INFO_CRATE_JSON).unwrap();
        let InfoDoc::Crate(d) = doc else { panic!("expected crate detail") };
        assert_eq!(d.summary.name, "cowsay");
        assert_eq!(d.summary.version, "0.14.0");
        assert_eq!(d.summary.license.as_deref(), Some("MIT"));
        assert_eq!(d.summary.categories, vec!["command-line-utilities"]);
        assert_eq!(d.dependency_count, Some(2));
        assert_eq!(d.versions.len(), 2);
        assert_eq!(d.versions[0].num, "0.14.0");
        assert_eq!(d.versions[0].created_at.as_deref(), Some("2024-01-02T03:04:05Z"));
        assert_eq!(d.versions[1].created_at, None);
    }

    #[test]
    fn parse_info_installed() {
        let doc = parse_info_json(INFO_INSTALLED_JSON).unwrap();
        let InfoDoc::Installed { meta, permissions } = doc else {
            panic!("expected installed app")
        };
        assert_eq!(meta.app_id, "org.example.Hello");
        assert_eq!(meta.binary_sha256, "867f71a0");
        assert_eq!(permissions.network, NetworkPermission::None);
        assert_eq!(permissions.env, vec!["RUSTPACK_APP_ID"]);
        assert!(!permissions.registry);
    }

    #[test]
    fn parse_info_rejects_unknown_kind() {
        assert!(parse_info_json(r#"{"api_version":1,"kind":"weird"}"#).is_err());
        assert!(parse_info_json(r#"{"api_version":1}"#).is_err());
    }

    #[test]
    fn parse_list_entries() {
        let apps = parse_list_json(LIST_JSON).unwrap();
        assert_eq!(apps.len(), 2);
        assert_eq!(apps[0].app_id, "io.crates.serde");
        assert_eq!(apps[0].version, "1.0.229");
        assert_eq!(apps[1].app_id, "org.example.Hello");
        assert!(parse_list_json(r#"{"api_version":1,"apps":[]}"#).unwrap().is_empty());
        assert!(parse_list_json(r#"{"api_version":1}"#).unwrap().is_empty());
    }

    #[test]
    fn parse_permissions_roundtrip() {
        let (id, perms) = parse_permissions_json(PERMISSIONS_JSON).unwrap();
        assert_eq!(id, "io.crates.serde");
        assert_eq!(perms.network, NetworkPermission::CratesIoOnly);
        assert_eq!(perms.filesystem.len(), 1);
        assert_eq!(perms.filesystem[0].path, "~/docs");
        assert_eq!(perms.filesystem[0].access, FsAccess::Write);
        assert_eq!(perms.env, vec!["MY_VAR"]);
        assert_eq!(perms.devices, vec!["usb"]);
        assert!(perms.registry);
        // Missing fields default; wrong version refused.
        let minimal = r#"{"api_version":1,"app_id":"org.example.Hello","network":"full"}"#;
        let (_, back) = parse_permissions_json(minimal).unwrap();
        assert_eq!(back.network, NetworkPermission::Full);
        assert!(back.filesystem.is_empty());
        assert!(!back.registry);
        assert!(parse_permissions_json(r#"{"api_version":9,"app_id":"x"}"#).is_err());
    }

    #[test]
    fn arg_builders() {
        assert_eq!(
            install_args("serde", "1.0.229"),
            vec!["install", "serde@1.0.229"]
        );
        assert_eq!(run_args("io.crates.serde", &[]), vec!["run", "io.crates.serde"]);
        assert_eq!(
            run_args("io.crates.serde", &["--flag".to_string(), "x".to_string()]),
            vec!["run", "io.crates.serde", "--", "--flag", "x"]
        );
        assert_eq!(uninstall_args("io.crates.serde"), vec!["uninstall", "io.crates.serde"]);
        assert_eq!(list_args(), vec!["list", "--json"]);
    }

    #[test]
    fn find_rustpack_returns_option() {
        let _ = find_rustpack();
    }

    #[test]
    fn installed_app_sha_prefix() {
        let app = InstalledApp {
            meta: AppMeta {
                app_id: "io.crates.serde".into(),
                name: "serde".into(),
                version: "1.0.229".into(),
                toolchain: "stable-1.99.1".into(),
                target: "x86_64-unknown-linux-gnu".into(),
                branch: "stable".into(),
                binary_name: "serde".into(),
                binary_sha256: "ab".repeat(32),
                installed_at_unix: 1_764_000_000,
            },
            permissions: Permissions::default(),
        };
        assert_eq!(app.sha_prefix().len(), 12);
        assert!(app.meta.binary_sha256.starts_with(&app.sha_prefix()));
    }
}
