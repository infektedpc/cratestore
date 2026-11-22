//! CrateStore core: the GUI-side library for the CrateStore desktop
//! app.
//!
//! This crate is deliberately thin. It is a frontend over the
//! `rustpack` CLI — every operation that touches crates.io, the
//! store, or a deployed app goes through
//! [`client::RustpackCli`]:
//!
//! - browse / search: `rustpack search --json`
//!   (category-scoped: `rustpack search --category <slug> --json`)
//! - crate detail: `rustpack info --json`
//! - installed apps: `rustpack list --json`
//! - permissions: `rustpack permissions get/set --json`
//! - install / uninstall: `rustpack install` / `rustpack uninstall`
//! - launch: [`process::ProcessManager`] spawns `rustpack run`
//!
//! Nothing in here reads `~/.local/share/rustpack`, parses a
//! `rustpack.toml`, or calls crates.io directly. What stays here is
//! genuinely GUI-side: the catalogue types and the offline curated
//! fallback list ([`catalog`]), the permissions editor model
//! ([`permissions`]), the install-state machine ([`state`]), the
//! editor validation rules ([`validate`]), app-id helpers ([`ids`]),
//! and process tracking ([`process`]).

pub mod catalog;
pub mod client;
pub mod ids;
pub mod permissions;
pub mod process;
pub mod state;
pub mod validate;

pub use catalog::{curated_list, CrateDetail, CrateSummary, CrateVersion, SortOrder};
pub use client::{
    find_rustpack, install_args, list_args, run_args, uninstall_args, AppMeta, InstalledApp,
    RustpackCli,
};
pub use ids::{crate_to_app_id, validate_app_id};
pub use permissions::{FsAccess, FilesystemPermission, NetworkPermission, Permissions, KNOWN_DEVICES};
pub use process::ProcessManager;
pub use state::InstallState;
pub use validate::{valid_env_name, valid_fs_path, validate_fs_entry, validate_permissions};
