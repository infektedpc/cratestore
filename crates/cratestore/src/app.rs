//! libcosmic GUI for CrateStore — AppImagePool layout, dark theme.
//!
//! Thin frontend over the `rustpack` CLI: every operation that
//! touches crates.io, the store, or a deployed app goes through
//! [`cratestore_core::RustpackCli`] (`search`/`info`/`list`/
//! `permissions get|set`/`install`/`uninstall` as JSON, launch via
//! `rustpack run`). Nothing here reads the store directory or a
//! `flatpack.toml` directly.
//!
//! Header: search field (left), Browse / Installed / Downloads
//! segmented tabs (center). Left sidebar: Explore + crate categories.
//! Browse: "Featured Crates" carousel (auto-advances ~6 s, dots
//! underneath, click opens the crate), then one section per category
//! with a "See all ›" link. Grid/List toggle. Detail page: back
//! arrow, big letter tile, Install (or Launch / Close / Settings /
//! Uninstall when installed), description, License row, and link
//! rows for whatever the crates.io record has (Documentation /
//! Repository / Homepage — no Authors row, crates.io has none).
//! Downloads page: installs in progress + completed history.
//! Settings page: the permissions editor, same save/cancel/
//! validation behaviour as the old egui app.
//!
//! Crates have no icons: tiles are the crate's first letter on a
//! deterministic colour (see `viewmodel::tile_color`). Missing
//! description / keywords / license never crash — the core types
//! default them to empty / None and the view omits empty rows.

use std::collections::HashMap;
use std::sync::mpsc::{channel, Receiver, Sender};

use cosmic::app::{Core, Task};
use cosmic::iced::widget::container::Style as ContainerStyle;
use cosmic::iced::{Alignment, Background, Border, Color, Length, Subscription};
use cosmic::widget::{self, button, container, text, text_input};
use cosmic::{executor, iced, ApplicationExt, Element};
use cratestore_core::{
    crate_to_app_id, curated_list, validate_fs_entry, validate_permissions, CrateDetail,
    CrateSummary, FsAccess, InstallState, InstalledApp, NetworkPermission, Permissions,
    ProcessManager, RustpackCli, SortOrder, KNOWN_DEVICES,
};

use crate::viewmodel::{
    card_action, detail_links, featured_crates, filter_by_category, group_by_category,
    tile_color, tile_letter, CardAction, Category, CompletedDownload, Nav, Page, Tab,
};

/// How often the background-channel poll runs, and how often the
/// featured carousel auto-advances.
const TICK: std::time::Duration = std::time::Duration::from_millis(200);
const CAROUSEL_ADVANCE: std::time::Duration = std::time::Duration::from_secs(6);
/// How many crates the featured carousel cycles through.
const FEATURED_COUNT: usize = 5;
/// Tiles per row in grid mode.
const GRID_COLUMNS: usize = 4;
/// Crates shown per category section before "See all ›".
const SECTION_PREVIEW: usize = 4;

#[derive(Debug, Clone)]
pub enum Message {
    Tick,
    CarouselAdvance,
    SearchChanged(String),
    SearchSubmit,
    SortSelected(SortOrder),
    TabSelected(Tab),
    CategorySelected(Category),
    ToggleViewMode,
    FeaturedPrev,
    FeaturedNext,
    FeaturedDot(usize),
    OpenDetail(String),
    Back,
    Install(String, String),
    Uninstall(String),
    Launch(String),
    CloseApp(String),
    OpenSettings(String),
    SettingsNetwork(NetworkPermission),
    SettingsFsPathChanged(usize, String),
    SettingsFsAccessToggle(usize),
    SettingsFsRemove(usize),
    SettingsNewFsPathChanged(String),
    SettingsNewFsWrite(bool),
    SettingsAddFs,
    SettingsNewEnvChanged(String),
    SettingsAddEnv,
    SettingsEnvRemove(usize),
    SettingsDeviceToggle(String),
    SettingsRegistry(bool),
    SettingsSave,
    SettingsCancel,
    OpenLink(String),
}

/// Messages arriving from background threads (network, installs).
enum BgMsg {
    SearchDone(Result<Vec<CrateSummary>, String>),
    DetailDone(Result<CrateDetail, String>),
    /// One Explore category section, loaded by its own
    /// category-scoped search. `nonce` guards against stale loads
    /// from an earlier browse.
    SectionDone {
        category: Category,
        nonce: u64,
        result: Result<Vec<CrateSummary>, String>,
    },
    InstallLine { name: String, line: String },
    InstallDone { name: String, result: Result<String, String> },
    UninstallDone { app_id: String, result: Result<(bool, String), String> },
}

struct SettingsDraft {
    app_id: String,
    perms: Permissions,
    new_fs_path: String,
    new_fs_access_write: bool,
    new_env_name: String,
    error: Option<String>,
    saved_msg: Option<String>,
}

pub struct CrateStoreApp {
    core: Core,
    /// The rustpack CLI — every data operation goes through it.
    cli: Option<RustpackCli>,
    rustpack_bin: Option<std::path::PathBuf>,
    nav: Nav,
    query: String,
    sort: SortOrder,
    results: Vec<CrateSummary>,
    /// Explore category sections, one category-scoped search each.
    /// Empty (and the view falls back to grouping `results`) until
    /// the first browse-all search completes.
    sections: HashMap<Category, Vec<CrateSummary>>,
    /// Guard so stale section loads from an earlier browse are dropped.
    sections_nonce: u64,
    offline: bool,
    installed: Vec<InstalledApp>,
    states: HashMap<String, InstallState>,
    /// app_id -> currently running (refreshed on Tick).
    running: HashMap<String, bool>,
    detail: Option<CrateDetail>,
    detail_loading: bool,
    settings: Option<SettingsDraft>,
    downloads: Vec<CompletedDownload>,
    /// Whether the OS window title has been set (once, on first Tick).
    title_set: bool,
    tx: Sender<BgMsg>,
    rx: Receiver<BgMsg>,
    pm: ProcessManager,
    status: String,
    search_in_flight: bool,
}

impl CrateStoreApp {
    /// Installed apps, through `rustpack list --json` (each with its
    /// permissions from `rustpack permissions get --json`). The GUI
    /// never reads the store directory itself.
    fn refresh_installed(&mut self) {
        self.installed = match &self.cli {
            Some(cli) => cli.list_installed().unwrap_or_default(),
            None => vec![],
        };
        for a in &self.installed {
            let name = a.meta.name.clone();
            self.states.insert(name, InstallState::Installed);
        }
    }

    fn is_installed_name(&self, name: &str) -> bool {
        self.installed.iter().any(|a| a.meta.name == name)
            || self.installed.iter().any(|a| a.meta.app_id == crate_to_app_id(name))
    }

    fn installed_app_for_name(&self, name: &str) -> Option<&InstalledApp> {
        self.installed.iter().find(|a| a.meta.name == name).or_else(|| {
            self.installed.iter().find(|a| a.meta.app_id == crate_to_app_id(name))
        })
    }

    /// Browse/search through `rustpack search --json`. With an empty
    /// query and a real sidebar category selected, the search is
    /// scoped to that category (`--category <slug>` — the search
    /// endpoint omits per-crate categories, so the filter has to
    /// happen server-side).
    fn start_search(&mut self, query: String, sort: SortOrder) {
        self.search_in_flight = true;
        self.query = query.clone();
        self.sort = sort;
        let category = self.nav.category;
        let Some(cli) = self.cli.clone() else {
            self.search_in_flight = false;
            self.offline = true;
            self.status = "rustpack binary not found — browse unavailable".into();
            self.results = curated_list();
            return;
        };
        let tx = self.tx.clone();
        std::thread::spawn(move || {
            let res = if query.trim().is_empty() {
                match category.slug() {
                    Some(slug) => cli.search_category(slug, sort, 20),
                    None => cli.search("", sort),
                }
            } else {
                cli.search(&query, sort)
            };
            let _ = tx.send(BgMsg::SearchDone(res));
        });
    }

    /// Load the Explore category sections: one category-scoped
    /// search per sidebar category (4 crates each). Called after a
    /// successful browse-all search; failures are silent (the view
    /// falls back to grouping `results`).
    fn start_section_loads(&mut self) {
        let Some(cli) = self.cli.clone() else {
            return;
        };
        self.sections_nonce += 1;
        let nonce = self.sections_nonce;
        let sort = self.sort;
        for cat in Category::all() {
            let Some(slug) = cat.slug() else {
                continue;
            };
            let tx = self.tx.clone();
            let cli2 = cli.clone();
            std::thread::spawn(move || {
                let res = cli2.search_category(slug, sort, SECTION_PREVIEW);
                let _ = tx.send(BgMsg::SectionDone {
                    category: cat,
                    nonce,
                    result: res,
                });
            });
        }
    }

    fn start_detail(&mut self, name: String) {
        self.nav.open_detail(&name);
        self.detail = None;
        self.detail_loading = true;
        let Some(cli) = self.cli.clone() else {
            self.detail_loading = false;
            self.status = "rustpack binary not found — detail unavailable".into();
            return;
        };
        let tx = self.tx.clone();
        std::thread::spawn(move || {
            let res = cli.fetch_detail(&name);
            let _ = tx.send(BgMsg::DetailDone(res));
        });
    }

    fn start_install(&mut self, name: String, version: String) {
        let Some(cli) = self.cli.clone() else {
            self.states.insert(
                name.clone(),
                InstallState::Failed {
                    message: "rustpack binary not found — install unavailable".into(),
                },
            );
            return;
        };
        if let Some(s) = self.states.entry(name.clone()).or_default().start_install().err() {
            self.status = s;
            return;
        }
        // The Downloads page lists it as in-progress from the state map.
        let tx = self.tx.clone();
        std::thread::spawn(move || {
            let tx2 = tx.clone();
            let name2 = name.clone();
            let result = cli.install_streaming(&name, &version, |line| {
                let _ = tx2.send(BgMsg::InstallLine { name: name2.clone(), line: line.to_string() });
            });
            let _ = tx.send(BgMsg::InstallDone { name, result });
        });
    }

    fn start_uninstall(&mut self, app_id: String) {
        let Some(cli) = self.cli.clone() else {
            self.status = "rustpack binary not found — uninstall unavailable".into();
            return;
        };
        let tx = self.tx.clone();
        std::thread::spawn(move || {
            let result = cli.uninstall(&app_id);
            let _ = tx.send(BgMsg::UninstallDone { app_id, result });
        });
    }

    fn launch(&mut self, app_id: &str) {
        let Some(bin) = self.rustpack_bin.clone() else {
            self.status = "rustpack binary not found — launch unavailable".into();
            return;
        };
        match self.pm.launch(&bin, app_id) {
            Ok(pid) => {
                self.status = format!("launched {app_id} (pid {pid})");
                self.running.insert(app_id.to_string(), true);
            }
            Err(e) => self.status = format!("launch failed: {e}"),
        }
    }

    fn open_settings(&mut self, app: &InstalledApp) {
        self.settings = Some(SettingsDraft {
            app_id: app.meta.app_id.clone(),
            perms: app.permissions.clone(),
            new_fs_path: String::new(),
            new_fs_access_write: false,
            new_env_name: String::new(),
            error: None,
            saved_msg: None,
        });
        self.nav.open_settings(&app.meta.app_id);
    }

    /// Save the permissions draft through
    /// `rustpack permissions set --json` — the CLI validates and
    /// writes; the GUI never touches the deployed manifest itself.
    fn save_settings(&mut self) {
        let Some(draft) = &self.settings else { return };
        let problems = validate_permissions(&draft.perms);
        if !problems.is_empty() {
            if let Some(d) = &mut self.settings {
                d.error = Some(problems.join("; "));
                d.saved_msg = None;
            }
            return;
        }
        let (app_id, perms) = (draft.app_id.clone(), draft.perms.clone());
        let result = match &self.cli {
            Some(cli) => cli.set_permissions(&app_id, &perms),
            None => Err("rustpack binary not found — cannot save permissions".into()),
        };
        match result {
            Ok(()) => {
                if let Some(d) = &mut self.settings {
                    d.error = None;
                    d.saved_msg = Some("Permissions saved — next launch uses them.".into());
                }
                self.refresh_installed();
            }
            Err(e) => {
                if let Some(d) = &mut self.settings {
                    d.error = Some(e);
                }
            }
        }
    }

    /// Drain the background channel. Called on every Tick.
    fn poll_messages(&mut self) {
        while let Ok(msg) = self.rx.try_recv() {
            match msg {
                BgMsg::SearchDone(res) => {
                    self.search_in_flight = false;
                    match res {
                        Ok(crates) => {
                            self.offline = false;
                            self.results = crates;
                            // Browse-all on Explore: fill the category
                            // sections with their own scoped searches.
                            if self.query.trim().is_empty()
                                && self.nav.category == Category::Explore
                            {
                                self.start_section_loads();
                            }
                        }
                        Err(e) => {
                            self.offline = true;
                            self.status = format!("crates.io unreachable: {e}");
                            self.results = curated_list();
                        }
                    }
                }
                BgMsg::DetailDone(res) => {
                    self.detail_loading = false;
                    match res {
                        Ok(d) => self.detail = Some(d),
                        Err(e) => self.status = format!("detail fetch failed: {e}"),
                    }
                }
                BgMsg::SectionDone { category, nonce, result } => {
                    // Drop loads from an earlier browse.
                    if nonce == self.sections_nonce {
                        if let Ok(crates) = result {
                            self.sections.insert(category, crates);
                        }
                    }
                }
                BgMsg::InstallLine { name, line } => {
                    if let Some(s) = self.states.get_mut(&name) {
                        s.report_progress(&line);
                    }
                }
                BgMsg::InstallDone { name, result } => {
                    // The version shown on the card is the one we
                    // installed; keep it for the Downloads history.
                    let version = self
                        .results
                        .iter()
                        .find(|c| c.name == name)
                        .map(|c| c.version.clone())
                        .unwrap_or_default();
                    match result {
                        Ok(_) => {
                            if let Some(s) = self.states.get_mut(&name) {
                                let _ = s.finish_install();
                            }
                            self.downloads.push(CompletedDownload {
                                name: name.clone(),
                                version,
                                success: true,
                                message: "Installed".into(),
                            });
                            self.refresh_installed();
                        }
                        Err(out) => {
                            if let Some(s) = self.states.get_mut(&name) {
                                let _ = s.fail_install(out.clone());
                            }
                            self.downloads.push(CompletedDownload {
                                name: name.clone(),
                                version,
                                success: false,
                                message: out,
                            });
                        }
                    }
                }
                BgMsg::UninstallDone { app_id, result } => match result {
                    Ok((true, _)) => {
                        self.states.remove(&app_id);
                        self.refresh_installed();
                    }
                    Ok((false, out)) => {
                        self.status = format!("uninstall {app_id} failed: {out}");
                    }
                    Err(e) => self.status = format!("uninstall {app_id} failed: {e}"),
                },
            }
        }
        // Refresh the running cache so Launch flips to Close (and
        // back when the app exits on its own).
        let ids: Vec<String> = self.installed.iter().map(|a| a.meta.app_id.clone()).collect();
        for id in ids {
            let running = self.pm.is_running(&id);
            self.running.insert(id, running);
        }
    }
}

impl cosmic::Application for CrateStoreApp {
    type Executor = executor::Default;
    type Flags = ();
    type Message = Message;

    const APP_ID: &'static str = "org.rustpack.CrateStore";

    fn core(&self) -> &Core {
        &self.core
    }

    fn core_mut(&mut self) -> &mut Core {
        &mut self.core
    }

    fn init(mut core: Core, _flags: ()) -> (Self, Task<Message>) {
        // The built-in libcosmic headerbar renders a title but no
        // window-control buttons on this setup (same as Frost), so it
        // stays hidden and the app draws its own header row.
        core.window.show_headerbar = false;
        core.set_header_title("CrateStore".to_string());

        let (tx, rx) = channel();
        let cli = RustpackCli::from_find();
        let rustpack_bin = cli.as_ref().map(|c| c.binary().to_path_buf());
        let mut app = Self {
            core,
            cli,
            rustpack_bin,
            nav: Nav::default(),
            query: String::new(),
            sort: SortOrder::Downloads,
            results: vec![],
            sections: HashMap::new(),
            sections_nonce: 0,
            offline: false,
            installed: vec![],
            states: HashMap::new(),
            running: HashMap::new(),
            detail: None,
            detail_loading: false,
            settings: None,
            downloads: vec![],
            title_set: false,
            tx,
            rx,
            pm: ProcessManager::new(),
            status: String::new(),
            search_in_flight: false,
        };
        app.refresh_installed();
        app.start_search(String::new(), SortOrder::Downloads);
        (app, Task::none())
    }

    fn subscription(&self) -> Subscription<Message> {
        Subscription::batch(vec![
            iced::time::every(TICK).map(|_| Message::Tick),
            iced::time::every(CAROUSEL_ADVANCE).map(|_| Message::CarouselAdvance),
        ])
    }

    fn update(&mut self, message: Message) -> Task<Message> {
        let mut task = Task::none();
        match message {
            Message::Tick => {
                self.poll_messages();
                // The OS window title is set from here (Frost does the
                // same): `set_window_title` lives on ApplicationExt,
                // which needs the app instance, so init cannot do it.
                if !self.title_set {
                    self.title_set = true;
                    if let Some(id) = self.core().main_window_id() {
                        task = self.set_window_title("CrateStore — rustpack".to_string(), id);
                    }
                }
            }
            Message::CarouselAdvance => {
                // Only auto-advance on the Browse page with no query
                // and no category filter — the carousel is only
                // visible there.
                if self.nav.page == Page::Browse
                    && self.nav.category == Category::Explore
                    && self.query.trim().is_empty()
                {
                    let count = featured_crates(&self.results, FEATURED_COUNT).len();
                    self.nav.next_featured(count);
                }
            }
            Message::SearchChanged(q) => {
                self.query = q;
            }
            Message::SearchSubmit => {
                let q = self.query.clone();
                let s = self.sort;
                self.nav.page = Page::Browse;
                self.start_search(q, s);
            }
            Message::SortSelected(sort) => {
                if sort != self.sort {
                    let q = self.query.clone();
                    self.start_search(q, sort);
                }
            }
            Message::TabSelected(tab) => {
                self.nav.select_tab(tab);
            }
            Message::CategorySelected(cat) => {
                self.nav.select_category(cat);
                // With no query, the category page is its own
                // category-scoped search through the CLI; with a query
                // the search results stay as-is (search mode).
                if self.query.trim().is_empty() {
                    let q = self.query.clone();
                    let s = self.sort;
                    self.start_search(q, s);
                }
            }
            Message::ToggleViewMode => {
                self.nav.grid = !self.nav.grid;
            }
            Message::FeaturedPrev => {
                let count = featured_crates(&self.results, FEATURED_COUNT).len();
                self.nav.prev_featured(count);
            }
            Message::FeaturedNext => {
                let count = featured_crates(&self.results, FEATURED_COUNT).len();
                self.nav.next_featured(count);
            }
            Message::FeaturedDot(i) => {
                self.nav.featured_idx = i;
            }
            Message::OpenDetail(name) => {
                self.start_detail(name);
            }
            Message::Back => {
                if self.nav.go_back() {
                    // Leaving the settings page discards the draft.
                    if !matches!(self.nav.page, Page::Settings { .. }) {
                        self.settings = None;
                    }
                }
            }
            Message::Install(name, version) => {
                self.start_install(name, version);
            }
            Message::Uninstall(app_id) => {
                self.start_uninstall(app_id);
            }
            Message::Launch(app_id) => {
                self.launch(&app_id);
            }
            Message::CloseApp(app_id) => {
                self.pm.kill(&app_id);
                self.running.insert(app_id, false);
            }
            Message::OpenSettings(app_id) => {
                if let Some(app) = self.installed.iter().find(|a| a.meta.app_id == app_id).cloned()
                {
                    self.open_settings(&app);
                }
            }
            Message::SettingsNetwork(net) => {
                if let Some(d) = &mut self.settings {
                    d.perms.network = net;
                }
            }
            Message::SettingsFsPathChanged(i, path) => {
                if let Some(d) = &mut self.settings {
                    if let Some(fs) = d.perms.filesystem.get_mut(i) {
                        fs.path = path;
                    }
                }
            }
            Message::SettingsFsAccessToggle(i) => {
                if let Some(d) = &mut self.settings {
                    if let Some(fs) = d.perms.filesystem.get_mut(i) {
                        fs.access = match fs.access {
                            FsAccess::Read => FsAccess::Write,
                            FsAccess::Write => FsAccess::Read,
                        };
                    }
                }
            }
            Message::SettingsFsRemove(i) => {
                if let Some(d) = &mut self.settings {
                    if i < d.perms.filesystem.len() {
                        d.perms.filesystem.remove(i);
                    }
                }
            }
            Message::SettingsNewFsPathChanged(p) => {
                if let Some(d) = &mut self.settings {
                    d.new_fs_path = p;
                }
            }
            Message::SettingsNewFsWrite(w) => {
                if let Some(d) = &mut self.settings {
                    d.new_fs_access_write = w;
                }
            }
            Message::SettingsAddFs => {
                if let Some(d) = &mut self.settings {
                    match validate_fs_entry(&d.new_fs_path, &d.perms.filesystem) {
                        Ok(()) => {
                            let access = if d.new_fs_access_write {
                                FsAccess::Write
                            } else {
                                FsAccess::Read
                            };
                            d.perms.filesystem.push(cratestore_core::FilesystemPermission {
                                path: d.new_fs_path.trim().to_string(),
                                access,
                            });
                            d.new_fs_path.clear();
                            d.error = None;
                        }
                        Err(e) => d.error = Some(e),
                    }
                }
            }
            Message::SettingsNewEnvChanged(n) => {
                if let Some(d) = &mut self.settings {
                    d.new_env_name = n;
                }
            }
            Message::SettingsAddEnv => {
                if let Some(d) = &mut self.settings {
                    let name = d.new_env_name.trim().to_uppercase();
                    if cratestore_core::validate::valid_env_name(&name)
                        && !d.perms.env.contains(&name)
                    {
                        d.perms.env.push(name);
                        d.new_env_name.clear();
                        d.error = None;
                    } else {
                        d.error = Some(format!(
                            "env var name {name:?} is invalid or a duplicate (names only, [A-Z0-9_]+)"
                        ));
                    }
                }
            }
            Message::SettingsEnvRemove(i) => {
                if let Some(d) = &mut self.settings {
                    if i < d.perms.env.len() {
                        d.perms.env.remove(i);
                    }
                }
            }
            Message::SettingsDeviceToggle(dev) => {
                if let Some(d) = &mut self.settings {
                    if d.perms.devices.iter().any(|x| x == &dev) {
                        d.perms.devices.retain(|x| x != &dev);
                    } else {
                        d.perms.devices.push(dev);
                    }
                }
            }
            Message::SettingsRegistry(on) => {
                if let Some(d) = &mut self.settings {
                    d.perms.registry = on;
                }
            }
            Message::SettingsSave => {
                self.save_settings();
            }
            Message::SettingsCancel => {
                self.settings = None;
                self.nav.go_back();
            }
            Message::OpenLink(url) => {
                let _ = std::process::Command::new("xdg-open").arg(url).spawn();
            }
        }
        task
    }

    fn view(&self) -> Element<'_, Message> {
        let content: Element<'_, Message> = match &self.nav.page {
            Page::Browse | Page::Detail { .. } => match &self.nav.page {
                Page::Detail { .. } => self.view_detail(),
                _ => self.view_browse(),
            },
            Page::Installed => self.view_installed(),
            Page::Downloads => self.view_downloads(),
            Page::Settings { .. } => self.view_settings(),
        };
        let body: Element<'_, Message> = if self.nav.page.tab() == Tab::Browse {
            widget::Row::new()
                .push(self.view_sidebar())
                .push(
                    widget::scrollable(content)
                        .width(Length::Fill)
                        .height(Length::Fill),
                )
                .height(Length::Fill)
                .into()
        } else {
            widget::scrollable(content)
                .width(Length::Fill)
                .height(Length::Fill)
                .into()
        };
        let mut root = widget::Column::new()
            .push(self.view_header())
            .push(body)
            .width(Length::Fill)
            .height(Length::Fill);
        if !self.status.is_empty() {
            root = root.push(
                widget::Row::new()
                    .padding(4)
                    .push(text(&self.status).size(12.0)),
            );
        }
        root.into()
    }
}

/// A drawn initial-letter tile: crates have no icons, so the tile is
/// the crate's first letter on its deterministic colour.
fn letter_tile(name: &str, size: f32) -> Element<'_, Message> {
    let (r, g, b) = tile_color(name);
    let letter = tile_letter(name).to_string();
    container(
        text(letter)
            .size(size * 0.5)
            .class(Color::WHITE),
    )
    .width(Length::Fixed(size))
    .height(Length::Fixed(size))
    .align_x(Alignment::Center)
    .align_y(Alignment::Center)
    .style(move |_theme: &cosmic::Theme| ContainerStyle {
        background: Some(Background::Color(Color::from_rgb8(r, g, b))),
        border: Border { radius: (size * 0.18).into(), ..Default::default() },
        ..Default::default()
    })
    .into()
}

impl CrateStoreApp {
    fn view_header(&self) -> Element<'_, Message> {
        let search = text_input::search_input("Search crates…", &self.query)
            .on_input(Message::SearchChanged)
            .on_submit(|_| Message::SearchSubmit)
            .width(Length::Fixed(320.0));
        let mut tabs = widget::Row::new().spacing(4);
        for tab in Tab::all() {
            let btn = if tab == self.nav.page.tab() {
                button::suggested(tab.label())
            } else {
                button::standard(tab.label())
            };
            tabs = tabs.push(btn.on_press(Message::TabSelected(tab)));
        }
        let badge = if self.offline {
            text("● OFFLINE").class(Color::from_rgb8(220, 140, 40))
        } else {
            text("● online").class(Color::from_rgb8(60, 180, 110))
        };
        widget::Row::new()
            .spacing(16)
            .padding(8)
            .align_y(Alignment::Center)
            .push(search)
            .push(widget::space().width(Length::Fill))
            .push(tabs)
            .push(widget::space().width(Length::Fill))
            .push(badge)
            .into()
    }

    fn view_sidebar(&self) -> Element<'_, Message> {
        let mut col = widget::Column::new()
            .spacing(4)
            .padding(8)
            .width(Length::Fixed(200.0));
        col = col.push(text::heading("Categories"));
        for cat in Category::all() {
            let btn = if cat == self.nav.category {
                button::suggested(cat.label())
            } else {
                button::standard(cat.label())
            };
            col = col.push(
                btn.width(Length::Fill)
                    .on_press(Message::CategorySelected(cat)),
            );
        }
        col.into()
    }

    /// The Launch / Close / Settings / Uninstall button row for an
    /// installed app (used on the detail and installed pages).
    fn installed_buttons(&self, app: &InstalledApp) -> Element<'_, Message> {
        let running = self.running.get(&app.meta.app_id).copied().unwrap_or(false);
        let mut row = widget::Row::new().spacing(8).align_y(Alignment::Center);
        if running {
            row = row.push(
                button::standard("Close ■").on_press(Message::CloseApp(app.meta.app_id.clone())),
            );
        } else {
            row = row.push(
                button::suggested("Launch ▶")
                    .on_press(Message::Launch(app.meta.app_id.clone())),
            );
        }
        row = row.push(
            button::standard("⚙ Settings")
                .on_press(Message::OpenSettings(app.meta.app_id.clone())),
        );
        row = row.push(
            button::destructive("Uninstall")
                .on_press(Message::Uninstall(app.meta.app_id.clone())),
        );
        row.into()
    }

    /// The action area for a browse/detail card, decided by
    /// [`card_action`] — Install for a missing crate, progress while
    /// installing, Launch/Close/Settings/Uninstall once installed.
    fn card_actions(&self, name: &str, version: &str) -> Element<'_, Message> {
        let installed = self.is_installed_name(name);
        let action = card_action(installed, self.states.get(name));
        match action {
            CardAction::Install => button::suggested("Install")
                .on_press(Message::Install(name.to_string(), version.to_string()))
                .into(),
            CardAction::Installing { progress } => {
                text(format!("Installing… {progress}")).size(13.0).into()
            }
            CardAction::Installed => {
                if let Some(app) = self.installed_app_for_name(name) {
                    self.installed_buttons(app)
                } else {
                    text("Installed").size(13.0).into()
                }
            }
            CardAction::Failed { message } => widget::Column::new()
                .spacing(4)
                .push(text(format!("Install failed: {message}")).size(13.0))
                .push(
                    button::standard("Retry install")
                        .on_press(Message::Install(name.to_string(), version.to_string())),
                )
                .into(),
        }
    }

    fn crate_tile<'a>(&self, krate: &'a CrateSummary) -> Element<'a, Message> {
        let installed = self.is_installed_name(&krate.name);
        let status_label = match card_action(installed, self.states.get(&krate.name)) {
            CardAction::Installed => "installed",
            CardAction::Installing { .. } => "installing…",
            CardAction::Failed { .. } => "install failed",
            CardAction::Install => "",
        };
        let mut inner = widget::Column::new()
            .spacing(6)
            .align_x(Alignment::Center)
            .push(letter_tile(&krate.name, 72.0))
            .push(text(&krate.name).size(14.0))
            .push(text(format!("v{}", krate.version)).size(12.0));
        if !status_label.is_empty() {
            inner = inner.push(text(status_label).size(12.0));
        }
        button::custom(inner)
            .width(Length::Fixed(150.0))
            .on_press(Message::OpenDetail(krate.name.clone()))
            .into()
    }

    fn crate_list_row<'a>(&self, krate: &'a CrateSummary) -> Element<'a, Message> {
        let installed = self.is_installed_name(&krate.name);
        let status_label = match card_action(installed, self.states.get(&krate.name)) {
            CardAction::Installed => "installed",
            CardAction::Installing { .. } => "installing…",
            CardAction::Failed { .. } => "install failed",
            CardAction::Install => "",
        };
        button::custom(
            widget::Row::new()
                .spacing(12)
                .align_y(Alignment::Center)
                .push(letter_tile(&krate.name, 48.0))
                .push(
                    widget::Column::new()
                        .spacing(2)
                        .push(text(&krate.name).size(15.0))
                        .push(text(krate.description_or_placeholder()).size(13.0)),
                )
                .push(widget::space().width(Length::Fill))
                .push(text(status_label).size(12.0)),
        )
        .width(Length::Fill)
        .on_press(Message::OpenDetail(krate.name.clone()))
        .into()
    }

    fn crates_grid<'a, 'b>(&self, crates: &'b [&'a CrateSummary]) -> Element<'a, Message> {
        let mut col = widget::Column::new().spacing(12);
        for chunk in crates.chunks(GRID_COLUMNS) {
            let mut row = widget::Row::new().spacing(12);
            for krate in chunk {
                row = row.push(self.crate_tile(krate));
            }
            col = col.push(row);
        }
        col.into()
    }

    fn crates_list<'a, 'b>(&self, crates: &'b [&'a CrateSummary]) -> Element<'a, Message> {
        let mut col = widget::Column::new().spacing(8);
        for krate in crates {
            col = col.push(self.crate_list_row(krate));
        }
        col.into()
    }

    fn crates_view<'a, 'b>(&self, crates: &'b [&'a CrateSummary]) -> Element<'a, Message> {
        if self.nav.grid {
            self.crates_grid(crates)
        } else {
            self.crates_list(crates)
        }
    }

    fn view_carousel<'a, 'b>(&self, featured: &'b [&'a CrateSummary]) -> Element<'a, Message> {
        if featured.is_empty() {
            return widget::Column::new().into();
        }
        let idx = self.nav.featured_idx.min(featured.len() - 1);
        let krate = featured[idx];
        let content = button::custom(
            widget::Row::new()
                .spacing(16)
                .align_y(Alignment::Center)
                .push(letter_tile(&krate.name, 96.0))
                .push(
                    widget::Column::new()
                        .spacing(4)
                        .push(text::heading(&krate.name))
                        .push(text(krate.description_or_placeholder()).size(14.0))
                        .push(
                            text(format!("⬇ {} downloads · v{}", krate.downloads, krate.version))
                                .size(12.0),
                        ),
                ),
        )
        .on_press(Message::OpenDetail(krate.name.clone()));
        let mut dots = widget::Row::new().spacing(4);
        for i in 0..featured.len() {
            dots = dots.push(
                button::standard(if i == idx { "●" } else { "○" })
                    .on_press(Message::FeaturedDot(i)),
            );
        }
        widget::Column::new()
            .spacing(8)
            .push(text::heading("Featured Crates"))
            .push(
                widget::Row::new()
                    .spacing(8)
                    .align_y(Alignment::Center)
                    .push(button::standard("‹").on_press(Message::FeaturedPrev))
                    .push(content)
                    .push(button::standard("›").on_press(Message::FeaturedNext)),
            )
            .push(container(dots).width(Length::Fill).align_x(Alignment::Center))
            .into()
    }

    fn view_browse(&self) -> Element<'_, Message> {
        let mut col = widget::Column::new().spacing(16).padding(16);
        let mut top = widget::Row::new().spacing(8).align_y(Alignment::Center);
        top = top.push(text("Sort:"));
        for s in SortOrder::all() {
            let b = if s == self.sort {
                button::suggested(s.label())
            } else {
                button::standard(s.label())
            };
            top = top.push(b.on_press(Message::SortSelected(s)));
        }
        top = top.push(widget::space().width(Length::Fill));
        top = top.push(
            button::standard(if self.nav.grid { "☰ List" } else { "▦ Grid" })
                .on_press(Message::ToggleViewMode),
        );
        col = col.push(top);
        if self.search_in_flight {
            col = col.push(text("Searching…"));
        }

        if !self.query.trim().is_empty() {
            // Search mode: flat results, no carousel or sections.
            col = col.push(text::heading("Search results"));
            if self.results.is_empty() && !self.search_in_flight {
                col = col.push(text("No crates found."));
            }
            let results: Vec<&CrateSummary> = self.results.iter().collect();
            col = col.push(self.crates_view(&results));
            return col.into();
        }
        if self.nav.category != Category::Explore {
            let cat = self.nav.category;
            col = col.push(text::heading(cat.label()));
            let filtered = filter_by_category(&self.results, cat);
            if filtered.is_empty() {
                col = col.push(text("No crates in this category yet."));
            } else {
                col = col.push(self.crates_view(&filtered));
            }
            return col.into();
        }

        // Explore: featured carousel, then one section per category.
        // Sections come from their own category-scoped searches when
        // available; until they land, group the browse-all results.
        let featured = featured_crates(&self.results, FEATURED_COUNT);
        col = col.push(self.view_carousel(&featured));
        let sections: Vec<(Category, Vec<&CrateSummary>)> = if self.sections.is_empty() {
            group_by_category(&self.results)
        } else {
            Category::all()
                .into_iter()
                .filter_map(|cat| {
                    self.sections
                        .get(&cat)
                        .map(|members| (cat, members.iter().collect::<Vec<&CrateSummary>>()))
                })
                .collect()
        };
        for (cat, members) in sections {
            let mut sec = widget::Column::new().spacing(8);
            let head = widget::Row::new()
                .spacing(8)
                .align_y(Alignment::Center)
                .push(text::heading(cat.label()))
                .push(widget::space().width(Length::Fill))
                .push(button::standard("See all ›").on_press(Message::CategorySelected(cat)));
            sec = sec.push(head);
            let preview: Vec<&CrateSummary> =
                members.iter().take(SECTION_PREVIEW).copied().collect();
            sec = sec.push(self.crates_view(&preview));
            col = col.push(sec);
        }
        if self.results.is_empty() && !self.search_in_flight {
            col = col.push(text("No crates found."));
        }
        col.into()
    }

    fn view_detail(&self) -> Element<'_, Message> {
        let mut col = widget::Column::new().spacing(12).padding(16);
        col = col.push(button::standard("← Back").on_press(Message::Back));
        if self.detail_loading {
            col = col.push(text("Loading details…"));
            return col.into();
        }
        let Some(detail) = &self.detail else {
            col = col.push(text("Could not load details for this crate."));
            return col.into();
        };
        let summary = &detail.summary;
        // Title centered, AppImagePool-style.
        col = col.push(
            widget::Row::new()
                .push(widget::space().width(Length::Fill))
                .push(text::heading(&summary.name))
                .push(widget::space().width(Length::Fill)),
        );
        let cat = Category::for_crate(&summary);
        col = col.push(
            widget::Row::new()
                .spacing(16)
                .align_y(Alignment::Center)
                .push(letter_tile(&summary.name, 96.0))
                .push(
                    widget::Column::new()
                        .spacing(4)
                        .push(text(&summary.name).size(20.0))
                        .push(text(format!("{} · v{}", cat.label(), summary.version)).size(14.0))
                        .push(
                            text(format!("⬇ {} downloads", summary.downloads)).size(13.0),
                        ),
                )
                .push(widget::space().width(Length::Fill))
                .push(self.card_actions(&summary.name, &summary.version)),
        );
        col = col.push(text(summary.description_or_placeholder()).width(Length::Fill));
        if let Some(license) = &summary.license {
            col = col.push(
                widget::Row::new()
                    .spacing(8)
                    .push(text("License:").size(14.0))
                    .push(text(license).size(14.0)),
            );
        }
        for (label, url) in detail_links(&summary) {
            let url2 = url.clone();
            col = col.push(
                widget::Row::new()
                    .spacing(8)
                    .align_y(Alignment::Center)
                    .push(text(label).size(14.0))
                    .push(button::link(url).on_press(Message::OpenLink(url2))),
            );
        }
        if let Some(n) = detail.dependency_count {
            col = col.push(text(format!("Dependencies: {n}")).size(13.0));
        }
        if !detail.versions.is_empty() {
            col = col.push(text("Recent versions:").size(14.0));
            for v in &detail.versions {
                col = col.push(
                    text(format!(
                        "  {}  {}  ({} downloads)",
                        v.num,
                        v.created_at.as_deref().unwrap_or(""),
                        v.downloads
                    ))
                    .size(13.0),
                );
            }
        }
        col.into()
    }

    fn view_installed(&self) -> Element<'_, Message> {
        let mut col = widget::Column::new().spacing(12).padding(16);
        col = col.push(text::heading(format!("Installed ({})", self.installed.len())));
        if self.installed.is_empty() {
            col = col.push(text("Nothing installed yet — install a crate from Browse."));
        }
        for app in &self.installed {
            let card = widget::Row::new()
                .spacing(12)
                .align_y(Alignment::Center)
                .push(letter_tile(&app.meta.name, 56.0))
                .push(
                    widget::Column::new()
                        .spacing(2)
                        .push(text(&app.meta.name).size(15.0))
                        .push(text(format!("v{} · {}", app.meta.version, app.meta.app_id)).size(13.0))
                        .push(
                            text(format!(
                                "toolchain {} · target {} · sha256 {}…",
                                app.meta.toolchain,
                                app.meta.target,
                                app.sha_prefix()
                            ))
                            .size(12.0),
                        ),
                )
                .push(widget::space().width(Length::Fill))
                .push(self.installed_buttons(app));
            col = col.push(card);
        }
        if self.rustpack_bin.is_none() {
            col = col.push(
                text("rustpack binary not found — install unavailable").class(Color::from_rgb8(220, 80, 80)),
            );
        }
        col.into()
    }

    fn view_downloads(&self) -> Element<'_, Message> {
        let mut col = widget::Column::new().spacing(12).padding(16);
        col = col.push(text::heading("Downloads"));
        let mut any_active = false;
        for (name, state) in &self.states {
            if let InstallState::Installing { progress } = state {
                any_active = true;
                col = col.push(
                    widget::Row::new()
                        .spacing(8)
                        .push(letter_tile(name, 40.0))
                        .push(text(name).size(14.0))
                        .push(text(format!("Installing… {progress}")).size(13.0)),
                );
            }
        }
        if !any_active {
            col = col.push(text("No installs in progress."));
        }
        col = col.push(text::heading("History"));
        if self.downloads.is_empty() {
            col = col.push(text("No completed downloads yet."));
        }
        for d in &self.downloads {
            let mark = if d.success { "✓" } else { "✗" };
            col = col.push(
                widget::Row::new()
                    .spacing(8)
                    .push(text(format!("{mark} {} v{}", d.name, d.version)).size(13.0))
                    .push(text(&d.message).size(13.0)),
            );
        }
        col.into()
    }

    fn view_settings(&self) -> Element<'_, Message> {
        let mut col = widget::Column::new().spacing(12).padding(16);
        let Some(draft) = &self.settings else {
            col = col.push(text("No app selected."));
            return col.into();
        };
        let app_id = draft.app_id.clone();
        col = col.push(
            widget::Row::new()
                .spacing(8)
                .push(button::standard("← Back").on_press(Message::Back))
                .push(text::heading(format!("Settings — {app_id}"))),
        );
        if let Some(app) = self.installed.iter().find(|a| a.meta.app_id == app_id) {
            col = col.push(text(format!(
                "version {} · toolchain {} · target {} · binary sha256 {}…",
                app.meta.version, app.meta.toolchain, app.meta.target, app.sha_prefix()
            )));
        }
        col = col.push(text("Network:").size(14.0));
        let mut net_row = widget::Row::new().spacing(8);
        for net in NetworkPermission::all() {
            let b = if net == draft.perms.network {
                button::suggested(net.as_str())
            } else {
                button::standard(net.as_str())
            };
            net_row = net_row.push(b.on_press(Message::SettingsNetwork(net)));
        }
        col = col.push(net_row);
        col = col.push(text("Filesystem:").size(14.0));
        for (i, fs) in draft.perms.filesystem.iter().enumerate() {
            let access_label = fs.access.to_string();
            col = col.push(
                widget::Row::new()
                    .spacing(8)
                    .align_y(Alignment::Center)
                    .push(
                        text_input::text_input("", &fs.path)
                            .on_input(move |s| Message::SettingsFsPathChanged(i, s))
                            .width(Length::Fixed(320.0)),
                    )
                    .push(
                        button::standard(access_label)
                            .on_press(Message::SettingsFsAccessToggle(i)),
                    )
                    .push(button::standard("✕").on_press(Message::SettingsFsRemove(i))),
            );
        }
        let new_fs_write = draft.new_fs_access_write;
        col = col.push(
            widget::Row::new()
                .spacing(8)
                .align_y(Alignment::Center)
                .push(
                    text_input::text_input("home, host, ~/..., or an absolute path", &draft.new_fs_path)
                        .on_input(Message::SettingsNewFsPathChanged)
                        .width(Length::Fixed(320.0)),
                )
                .push(
                    widget::checkbox(new_fs_write)
                        .label("write")
                        .on_toggle(Message::SettingsNewFsWrite),
                )
                .push(button::standard("Add path").on_press(Message::SettingsAddFs)),
        );
        col = col.push(text("Environment variables (names only, [A-Z0-9_]+):").size(14.0));
        for (i, name) in draft.perms.env.iter().enumerate() {
            let name = name.clone();
            col = col.push(
                widget::Row::new()
                    .spacing(8)
                    .push(text(name))
                    .push(button::standard("✕").on_press(Message::SettingsEnvRemove(i))),
            );
        }
        col = col.push(
            widget::Row::new()
                .spacing(8)
                .push(
                    text_input::text_input("VAR_NAME", &draft.new_env_name)
                        .on_input(Message::SettingsNewEnvChanged)
                        .width(Length::Fixed(200.0)),
                )
                .push(button::standard("Add var").on_press(Message::SettingsAddEnv)),
        );
        col = col.push(text("Devices:").size(14.0));
        let mut dev_row = widget::Row::new().spacing(16);
        for dev in KNOWN_DEVICES {
            let dev = *dev;
            let on = draft.perms.devices.iter().any(|d| d == dev);
            dev_row = dev_row.push(
                widget::checkbox(on)
                    .label(dev)
                    .on_toggle(move |_| Message::SettingsDeviceToggle(dev.to_string())),
            );
        }
        col = col.push(dev_row);
        let registry = draft.perms.registry;
        col = col.push(
            widget::checkbox(registry)
                .label("Registry access (read local cargo registry cache)")
                .on_toggle(Message::SettingsRegistry),
        );
        if let Some(e) = &draft.error {
            col = col.push(text(e).class(Color::from_rgb8(220, 80, 80)));
        }
        if let Some(m) = &draft.saved_msg {
            col = col.push(text(m).class(Color::from_rgb8(60, 180, 110)));
        }
        col = col.push(
            widget::Row::new()
                .spacing(8)
                .push(button::suggested("Save permissions").on_press(Message::SettingsSave))
                .push(button::standard("Cancel").on_press(Message::SettingsCancel)),
        );
        col.into()
    }
}

