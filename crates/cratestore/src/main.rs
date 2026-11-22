//! cratestore: AppImagePool-style desktop store for rustpack.
//!
//! Thin frontend over the `rustpack` CLI: browse/search via
//! `rustpack search --json`, installed apps via `rustpack list
//! --json`, detail via `rustpack info --json`, install/uninstall via
//! the CLI, launch via `rustpack run`, permissions via
//! `rustpack permissions get/set --json`. The GUI is libcosmic
//! (COSMIC toolkit, dark theme); the headless `--smoke` flag is kept
//! for checks without a display.

mod app;
mod viewmodel;

use app::CrateStoreApp;
use cosmic::app::Settings;
use cosmic::iced::Size;
use cratestore_core::{curated_list, RustpackCli, SortOrder};

/// Headless `--smoke`: list installed apps through the CLI, attempt
/// a crates.io search through the CLI (offline fallback if it
/// fails), print counts, exit 0.
fn smoke() -> i32 {
    let Some(cli) = RustpackCli::from_find() else {
        println!("installed apps: ? (rustpack binary not found)");
        println!("online: false (rustpack binary not found)");
        println!("offline: true");
        println!("curated fallback crates: {}", curated_list().len());
        println!("rustpack binary: not found");
        return 0;
    };
    match cli.list_installed() {
        Ok(installed) => {
            println!("installed apps: {}", installed.len());
            for a in &installed {
                println!("  {} {}", a.meta.app_id, a.meta.version);
            }
        }
        Err(e) => println!("installed apps: ? (rustpack list failed: {e})"),
    }
    match cli.search("", SortOrder::Downloads) {
        Ok(crates) => {
            println!("online: crates.io returned {} crates", crates.len());
            println!("offline: false");
        }
        Err(e) => {
            let curated = curated_list();
            println!("online: false (crates.io unreachable: {e})");
            println!("offline: true");
            println!("curated fallback crates: {}", curated.len());
        }
    }
    println!("rustpack binary: {}", cli.binary().display());
    0
}

/// Ask wgpu itself whether a GL adapter exists (llvmpipe counts).
/// The sandbox's vendored Mesa EGL always offers one, so the probe
/// answers true here; on a machine with no GL adapter it answers
/// false and the Vulkan path is left alone.
fn gl_adapter_available() -> bool {
    let instance = wgpu::Instance::new(&wgpu::InstanceDescriptor {
        backends: wgpu::Backends::GL,
        ..Default::default()
    });
    !futures_executor::block_on(instance.enumerate_adapters(wgpu::Backends::GL)).is_empty()
}

/// Set `WGPU_BACKEND=gl` when the user has not set it and a GL
/// adapter exists. Returns true when the variable was set.
fn ensure_gl_backend_default() -> bool {
    if std::env::var_os("WGPU_BACKEND").is_some() {
        return false;
    }
    if gl_adapter_available() {
        std::env::set_var("WGPU_BACKEND", "gl");
        return true;
    }
    eprintln!("cratestore: no GL adapter found; using the default Vulkan path");
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gl_backend_default_respects_user_value() {
        // Save and restore: no other test touches WGPU_BACKEND.
        let saved = std::env::var_os("WGPU_BACKEND");
        std::env::set_var("WGPU_BACKEND", "vulkan");
        assert!(!ensure_gl_backend_default());
        assert_eq!(std::env::var("WGPU_BACKEND").as_deref(), Ok("vulkan"));
        match saved {
            Some(v) => std::env::set_var("WGPU_BACKEND", v),
            None => std::env::remove_var("WGPU_BACKEND"),
        }
    }
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args.iter().any(|a| a == "--smoke") {
        std::process::exit(smoke());
    }
    // GL backend default (Frost's probe, Round 16): without wgpu the
    // window cannot open at all on X11 setups whose server offers
    // depth-32 visuals (Xvfb included) — the tiny-skia fallback
    // surface rejects them. If a GL adapter exists, force wgpu onto
    // GL; otherwise leave the default Vulkan path alone.
    ensure_gl_backend_default();
    // AppImagePool-style dark store window. Frost hides the built-in
    // headerbar and draws its own chrome for the same reason we do:
    // the libcosmic headerbar renders a title but no window-control
    // buttons on this setup, so the app draws its own header row
    // (search + tabs) inside `view` instead.
    let settings = Settings::default()
        .size(Size::new(1100., 750.))
        .client_decorations(false)
        .theme(cosmic::Theme::dark());
    if let Err(e) = cosmic::app::run::<CrateStoreApp>(settings, ()) {
        eprintln!("CrateStore: cannot open a window: {e}");
        std::process::exit(1);
    }
}
