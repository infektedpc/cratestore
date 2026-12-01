//! Integration tests driving cratestore-core against a fake `rustpack`
//! shim script that answers the CLI's `--json` commands with canned
//! JSON, plus one end-to-end test against the REAL rustpack binary
//! and a scratch store. No GUI involved.
//!
//! The shim answers: `search`/`info`/`list`/`permissions get` with
//! canned JSON files in its directory, `permissions set`/
//! `uninstall` by logging argv, `install` with progress lines, and
//! `run` by exec'ing `sleep 30` (so ProcessManager can launch/kill
//! it). Everything is logged to `argv.log`.

use cratestore_core::{
    crate_to_app_id, find_rustpack, install_args, list_args, run_args, uninstall_args,
    FsAccess, InstallState, NetworkPermission, Permissions, ProcessManager, RustpackCli,
    SortOrder,
};
use std::ffi::OsString;
use std::path::PathBuf;
use std::sync::Mutex;

/// The shim tests exec a just-written shell script. Under parallel
/// execution that flakes with ETXTBSY ("Text file busy") on the first
/// spawn — serial runs always pass. Whatever the exact kernel-level
/// interaction is, these tests share the exec-after-write pattern, so
/// they run under one lock; the rest of the suite stays parallel.
static SHIM_LOCK: Mutex<()> = Mutex::new(());

const SEARCH_JSON: &str = r#"{
    "api_version": 1, "query": "serde", "category": null, "sort": "downloads",
    "results": [
        {"name":"serde","newest_version":"1.0.229",
         "description":"A generic serialization/deserialization framework",
         "downloads":1756634681,"recent_downloads":454996916,
         "keywords":[],"license":null,"categories":[],
         "homepage":"https://serde.rs","documentation":"https://docs.rs/serde",
         "repository":"https://github.com/serde-rs/serde"},
        {"name":"tokio","newest_version":"1.48.0","description":null,
         "downloads":900,"recent_downloads":10,"keywords":["async"],
         "license":null,"categories":[],"homepage":null,
         "documentation":null,"repository":null}
    ]}"#;

const INFO_JSON: &str = r#"{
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
         "checksum":"aaa","created_at":"2024-01-02T03:04:05Z"}
    ],
    "dependency_count": 2}"#;

const LIST_JSON: &str = r#"{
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

const PERMISSIONS_JSON: &str = r#"{
    "api_version": 1, "app_id": "io.crates.serde",
    "network": "full",
    "filesystem": [{"path": "~/docs", "access": "write"}],
    "env": ["MY_VAR"], "devices": ["usb"], "registry": true}"#;

fn write_json_shim(dir: &std::path::Path) -> PathBuf {
    let path = dir.join("rustpack");
    let log = dir.join("argv.log");
    // Single atomic fs::write (open/write/close in one call) so the
    // file is never open for writing when a test execs it (ETXTBSY).
    let text = format!(
        r#"#!/bin/sh
echo "$@" >> {log}
case "$1" in
  search) cat "$0_DIR/search.json" || exit 1;;
  info) cat "$0_DIR/info.json" || exit 1;;
  list) cat "$0_DIR/list.json" || exit 1;;
  permissions)
    if [ "$2" = "get" ]; then cat "$0_DIR/permissions.json" || exit 1; else exit 0; fi;;
  install) echo "Installing fake..."; echo "fake done"; exit 0;;
  uninstall) exit 0;;
  run) exec sleep 30;;
  *) echo "unknown command: $@" >&2; exit 1;;
esac
"#,
        log = log.display()
    );
    let text = text.replace("$0_DIR", &dir.display().to_string());
    std::fs::write(&path, text).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    path
}

fn fixture_dir() -> tempfile::TempDir {
    let tmp = tempfile::tempdir().unwrap();
    std::fs::write(tmp.path().join("search.json"), SEARCH_JSON).unwrap();
    std::fs::write(tmp.path().join("info.json"), INFO_JSON).unwrap();
    std::fs::write(tmp.path().join("list.json"), LIST_JSON).unwrap();
    std::fs::write(tmp.path().join("permissions.json"), PERMISSIONS_JSON).unwrap();
    tmp
}

fn argv_log(dir: &std::path::Path) -> String {
    std::fs::read_to_string(dir.join("argv.log")).unwrap_or_default()
}

#[test]
fn shim_search_and_detail_via_cli() {
    let _guard = SHIM_LOCK.lock().unwrap();
    let tmp = fixture_dir();
    let cli = RustpackCli::new(write_json_shim(tmp.path()));

    let crates = cli.search("serde", SortOrder::Downloads).unwrap();
    assert_eq!(crates.len(), 2);
    assert_eq!(crates[0].name, "serde");
    assert_eq!(crates[0].version, "1.0.229");
    assert_eq!(crates[0].downloads, 1_756_634_681);
    assert_eq!(crates[1].description, ""); // null description -> ""
    assert_eq!(crates[1].keywords, vec!["async"]);
    // A plain search returns no categories/license (crates.io omits them).
    assert!(crates[0].categories.is_empty());
    assert!(crates[0].license.is_none());

    let detail = cli.fetch_detail("cowsay").unwrap();
    assert_eq!(detail.summary.name, "cowsay");
    assert_eq!(detail.summary.version, "0.14.0");
    assert_eq!(detail.summary.license.as_deref(), Some("MIT"));
    assert_eq!(detail.versions.len(), 1);
    assert_eq!(detail.versions[0].num, "0.14.0");
    assert_eq!(detail.dependency_count, Some(2));

    let log = argv_log(tmp.path());
    assert!(log.contains("search serde --sort downloads --limit 20 --json"), "{log}");
    assert!(log.contains("info cowsay --json"), "{log}");
}

#[test]
fn shim_category_search_stamps_slug() {
    let _guard = SHIM_LOCK.lock().unwrap();
    let tmp = fixture_dir();
    let cli = RustpackCli::new(write_json_shim(tmp.path()));

    let crates = cli
        .search_category("command-line-utilities", SortOrder::Downloads, 4)
        .unwrap();
    assert_eq!(crates.len(), 2);
    // The shim's canned results have no categories; the client stamps
    // the requested slug so the sidebar filter keeps working.
    for c in &crates {
        assert_eq!(c.categories, vec!["command-line-utilities"]);
    }
    let log = argv_log(tmp.path());
    assert!(
        log.contains("search  --sort downloads --limit 4 --json --category command-line-utilities"),
        "{log}"
    );
}

#[test]
fn shim_list_installed_joins_permissions() {
    let _guard = SHIM_LOCK.lock().unwrap();
    let tmp = fixture_dir();
    let cli = RustpackCli::new(write_json_shim(tmp.path()));

    let apps = cli.list_installed().unwrap();
    assert_eq!(apps.len(), 2);
    // Sorted by app id.
    assert_eq!(apps[0].meta.app_id, "io.crates.serde");
    assert_eq!(apps[0].meta.version, "1.0.229");
    assert_eq!(apps[0].sha_prefix().len(), 12);
    assert_eq!(apps[1].meta.app_id, "org.example.Hello");
    // Permissions come from `permissions get` per app.
    assert_eq!(apps[0].permissions.network, NetworkPermission::Full);
    assert_eq!(apps[0].permissions.filesystem.len(), 1);
    assert_eq!(apps[0].permissions.filesystem[0].path, "~/docs");
    assert_eq!(apps[0].permissions.filesystem[0].access, FsAccess::Write);
    assert_eq!(apps[0].permissions.env, vec!["MY_VAR"]);
    assert!(apps[0].permissions.registry);

    let log = argv_log(tmp.path());
    assert!(log.contains("list --json"), "{log}");
    assert!(log.contains("permissions get io.crates.serde --json"), "{log}");
}

#[test]
fn shim_permissions_set_sends_json() {
    let _guard = SHIM_LOCK.lock().unwrap();
    let tmp = fixture_dir();
    let cli = RustpackCli::new(write_json_shim(tmp.path()));

    let perms = Permissions {
        network: NetworkPermission::Full,
        filesystem: vec![cratestore_core::FilesystemPermission::write("~/docs")],
        env: vec!["MY_VAR".to_string()],
        devices: vec!["usb".to_string()],
        registry: true,
    };
    cli.set_permissions("io.crates.serde", &perms).unwrap();

    let log = argv_log(tmp.path());
    assert!(log.contains("permissions set io.crates.serde --json"), "{log}");
    // The JSON argument carries api_version 1 and the new values.
    assert!(log.contains("\"api_version\":1"), "{log}");
    assert!(log.contains("\"network\":\"full\""), "{log}");
    assert!(log.contains("~/docs"), "{log}");
}

#[test]
fn shim_category_search_keeps_existing_categories() {
    let _guard = SHIM_LOCK.lock().unwrap();
    let tmp = fixture_dir();
    // The canned results already carry a real category: the stamp
    // must fill in, never overwrite.
    std::fs::write(
        tmp.path().join("search.json"),
        r#"{"api_version":1,"query":"","category":"web-programming","sort":"downloads",
            "results":[{"name":"axum","newest_version":"0.7.0","description":"web",
            "downloads":100,"keywords":[],"license":null,
            "categories":["web-programming"]}]}"#,
    )
    .unwrap();
    let cli = RustpackCli::new(write_json_shim(tmp.path()));
    let crates = cli
        .search_category("command-line-utilities", SortOrder::Downloads, 4)
        .unwrap();
    assert_eq!(crates.len(), 1);
    assert_eq!(crates[0].categories, vec!["web-programming"]);
}

#[test]
fn shim_search_browse_all_empty_query() {
    let _guard = SHIM_LOCK.lock().unwrap();
    let tmp = fixture_dir();
    let cli = RustpackCli::new(write_json_shim(tmp.path()));
    let crates = cli.search("", SortOrder::Downloads).unwrap();
    assert_eq!(crates.len(), 2);
    let log = argv_log(tmp.path());
    assert!(log.contains("search  --sort downloads --limit 20 --json"), "{log}");
}

#[test]
fn shim_run_and_run_json_error_paths() {
    let _guard = SHIM_LOCK.lock().unwrap();
    let tmp = fixture_dir();
    let cli = RustpackCli::new(write_json_shim(tmp.path()));
    let (ok, out) = cli.run(&["bogus".to_string()]).unwrap();
    assert!(!ok);
    assert!(out.contains("unknown command"), "{out}");
    let err = cli.run_json(&["bogus".to_string()]).unwrap_err();
    assert!(err.contains("rustpack bogus failed"), "{err}");
}

#[test]
fn shim_missing_permissions_file_fails_cleanly() {
    let _guard = SHIM_LOCK.lock().unwrap();
    let tmp = fixture_dir();
    std::fs::remove_file(tmp.path().join("permissions.json")).unwrap();
    let cli = RustpackCli::new(write_json_shim(tmp.path()));
    let err = cli.get_permissions("io.crates.serde").unwrap_err();
    assert!(err.contains("permissions get"), "{err}");
    // ...but the search path is unaffected.
    assert_eq!(cli.search("serde", SortOrder::Downloads).unwrap().len(), 2);
}

#[test]
fn shim_install_streaming_and_uninstall() {
    let _guard = SHIM_LOCK.lock().unwrap();
    let tmp = fixture_dir();
    let shim = write_json_shim(tmp.path());
    let cli = RustpackCli::new(shim);

    assert_eq!(install_args("serde", "1.0.229"), vec!["install", "serde@1.0.229"]);
    assert_eq!(run_args("io.crates.serde", &[]), vec!["run", "io.crates.serde"]);
    assert_eq!(uninstall_args("io.crates.serde"), vec!["uninstall", "io.crates.serde"]);
    assert_eq!(list_args(), vec!["list", "--json"]);

    let mut state = InstallState::default();
    state.start_install().unwrap();
    let mut lines = vec![];
    let res = cli.install_streaming("serde", "1.0.229", |l| lines.push(l.to_string()));
    assert!(res.is_ok(), "install should succeed: {res:?}");
    assert!(lines.iter().any(|l| l.contains("fake done")), "{lines:?}");
    state.finish_install().unwrap();
    assert!(matches!(state, InstallState::Installed));

    let (ok, _out) = cli.uninstall("io.crates.serde").unwrap();
    assert!(ok);
    let log = argv_log(tmp.path());
    assert!(log.contains("install serde@1.0.229"), "{log}");
    assert!(log.contains("uninstall io.crates.serde"), "{log}");
}

#[test]
fn shim_process_manager_launch_via_cli() {
    let _guard = SHIM_LOCK.lock().unwrap();
    let tmp = fixture_dir();
    let shim = write_json_shim(tmp.path());

    let mut pm = ProcessManager::new();
    let pid = pm.launch(&shim, "io.crates.x").unwrap();
    assert!(pid > 0);
    assert!(pm.is_running("io.crates.x"));
    assert!(pm.kill("io.crates.x"));
    assert!(!pm.is_running("io.crates.x"));
    // The process must really be gone.
    let gone = unsafe { libc::kill(pid as i32, 0) != 0 };
    assert!(gone, "sleep process {pid} should be dead after kill");
}

#[test]
fn crate_to_app_id_mapping() {
    assert_eq!(crate_to_app_id("serde"), "io.crates.serde");
    assert_eq!(crate_to_app_id("my-cool-crate"), "io.crates.my_cool_crate");
}

/// End-to-end proof against the REAL rustpack binary and a scratch
/// store: register the toolchain, install the demo app through the
/// GUI's code path (RustpackCli), and confirm the installed list the
/// GUI sees comes back through `rustpack list --json`.
///
/// Skipped (with a printed reason) when the real binary or the demo
/// app dir is missing — e.g. on a machine without the rustpack tree.
#[test]
fn real_binary_e2e_install_list_run_permissions_uninstall() {
    let _guard = SHIM_LOCK.lock().unwrap();
    let Some(binary) = find_rustpack() else {
        eprintln!("SKIP e2e: no rustpack binary found");
        return;
    };
    let home = std::env::var_os("HOME").expect("HOME must be set");
    let demo = PathBuf::from(&home).join("workspace/rustpack/examples/hello-rustpack");
    if !demo.join("flatpack.toml").is_file() {
        eprintln!("SKIP e2e: demo dir missing: {}", demo.display());
        return;
    }

    let scratch = tempfile::tempdir().unwrap();
    let env: Vec<(OsString, OsString)> = vec![(
        OsString::from("XDG_DATA_HOME"),
        scratch.path().as_os_str().to_os_string(),
    )];
    let cli = RustpackCli::with_env(binary, env);

    // 1. Register the toolchain in the scratch store.
    let (ok, out) = cli
        .run(&["toolchain".to_string(), "add".to_string(), "1.99.1".to_string()])
        .unwrap();
    assert!(ok, "toolchain add failed: {out}");

    // 2. Install the demo dir through the GUI's code path.
    let mut lines = vec![];
    let res = cli.run_streaming(
        &["install".to_string(), demo.display().to_string()],
        |l| lines.push(l.to_string()),
    );
    assert!(res.is_ok(), "demo install failed: {res:?}\n{lines:?}");

    // 3. The installed list the GUI sees comes back through list --json.
    let apps = cli.list_installed().unwrap();
    assert_eq!(apps.len(), 1, "{apps:?}");
    assert_eq!(apps[0].meta.app_id, "org.example.Hello");
    assert_eq!(apps[0].meta.version, "0.1.0");
    assert_eq!(apps[0].permissions.network, NetworkPermission::None);
    assert_eq!(apps[0].permissions.env, vec!["RUSTPACK_APP_ID", "RUSTUP_TOOLCHAIN"]);
    assert!(!apps[0].permissions.registry);

    // 4. Run it: the sandbox really ran (RUSTPACK_SANDBOX=1 in output).
    let (ok, out) = cli.run(&run_args("org.example.Hello", &[])).unwrap();
    assert!(ok, "demo run failed: {out}");
    assert!(out.contains("RUSTPACK_SANDBOX=1"), "{out}");

    // 5. Permissions round-trip through the CLI.
    let mut perms = apps[0].permissions.clone();
    perms.network = NetworkPermission::Full;
    perms.filesystem = vec![cratestore_core::FilesystemPermission::write("~/docs")];
    perms.env = vec!["MY_VAR".to_string()];
    perms.devices = vec!["usb".to_string()];
    perms.registry = true;
    cli.set_permissions("org.example.Hello", &perms).unwrap();
    let back = cli.get_permissions("org.example.Hello").unwrap();
    assert_eq!(back, perms);

    // 6. Uninstall through the CLI; the list is empty again.
    let (ok, _out) = cli.uninstall("org.example.Hello").unwrap();
    assert!(ok);
    assert!(cli.list_installed().unwrap().is_empty());

    // 7. Same code path, crates.io route: install cowsay@0.14.0
    // through the GUI's install_streaming (name@version, live
    // download + sandboxed build).
    let mut lines = vec![];
    let res = cli.install_streaming("cowsay", "0.14.0", |l| lines.push(l.to_string()));
    assert!(res.is_ok(), "cowsay install failed: {res:?}\n{lines:?}");
    let apps = cli.list_installed().unwrap();
    assert_eq!(apps.len(), 1, "{apps:?}");
    assert_eq!(apps[0].meta.app_id, "io.crates.cowsay");
    assert_eq!(apps[0].meta.version, "0.14.0");
    let (ok, out) = cli.run(&run_args("io.crates.cowsay", &[])).unwrap();
    assert!(ok, "cowsay run failed: {out}");
    assert!(out.to_lowercase().contains("moo"), "{out}");
    let (ok, _out) = cli.uninstall("io.crates.cowsay").unwrap();
    assert!(ok);
    assert!(cli.list_installed().unwrap().is_empty());
}
