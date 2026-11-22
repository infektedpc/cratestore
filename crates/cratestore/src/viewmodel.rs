//! View-model logic for the libcosmic CrateStore UI: navigation,
//! category mapping, featured-crate selection, letter-tile colours,
//! and per-card install state. Pure functions over
//! [`cratestore_core`] types — no window, no libcosmic — so every
//! rule here is covered by headless unit tests in this file.
//!
//! The AppImagePool layout this drives:
//! - Header: search (left), Browse / Installed / Downloads tabs (center).
//! - Left sidebar: Explore + fixed crate categories (see [`Category`]).
//! - Browse: "Featured Crates" carousel, then one section per
//!   category with a "See all ›" link. Grid/List toggle.
//! - Detail: back arrow, big letter tile, Install (or Launch / Close /
//!   Settings / Uninstall when installed), description, License row,
//!   Documentation / Repository / Homepage link rows (only when the
//!   record actually has them — crates.io provides no Authors row).
//! - Downloads: installs in progress + completed history.

use cratestore_core::{CrateSummary, InstallState};

/// The fixed sidebar categories. `Explore` is the unfiltered Browse
/// view; `Others` is the fallback for crates whose crates.io category
/// slugs map nowhere else (or which have no categories at all).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Category {
    Explore,
    CommandLine,
    Development,
    Web,
    Games,
    Graphics,
    Audio,
    Science,
    Embedded,
    Cryptography,
    Databases,
    Networking,
    Async,
    Testing,
    Others,
}

impl Category {
    /// Sidebar order (Explore first, Others last).
    pub fn all() -> [Category; 15] {
        [
            Category::Explore,
            Category::CommandLine,
            Category::Development,
            Category::Web,
            Category::Games,
            Category::Graphics,
            Category::Audio,
            Category::Science,
            Category::Embedded,
            Category::Cryptography,
            Category::Databases,
            Category::Networking,
            Category::Async,
            Category::Testing,
            Category::Others,
        ]
    }

    /// Sidebar label.
    pub fn label(&self) -> &'static str {
        match self {
            Category::Explore => "Explore",
            Category::CommandLine => "Command Line",
            Category::Development => "Development",
            Category::Web => "Web",
            Category::Games => "Games",
            Category::Graphics => "Graphics",
            Category::Audio => "Audio",
            Category::Science => "Science",
            Category::Embedded => "Embedded",
            Category::Cryptography => "Cryptography",
            Category::Databases => "Databases",
            Category::Networking => "Networking",
            Category::Async => "Async",
            Category::Testing => "Testing",
            Category::Others => "Others",
        }
    }

    /// The crates.io `categories` slug this sidebar entry browses
    /// through (`rustpack search --category <slug>`). `None` for
    /// `Explore` (unfiltered browse-all) and `Others` (no single
    /// slug covers the fallback — it is filtered locally instead).
    /// The inverse of [`Category::from_slug`] for every real entry:
    /// `from_slug(slug()) == self`.
    pub fn slug(&self) -> Option<&'static str> {
        match self {
            Category::Explore => None,
            Category::CommandLine => Some("command-line-utilities"),
            Category::Development => Some("development-tools"),
            Category::Web => Some("web-programming"),
            Category::Games => Some("game-development"),
            Category::Graphics => Some("graphics"),
            Category::Audio => Some("audio"),
            Category::Science => Some("science"),
            Category::Embedded => Some("embedded"),
            Category::Cryptography => Some("cryptography"),
            Category::Databases => Some("database"),
            Category::Networking => Some("network-programming"),
            Category::Async => Some("asynchronous"),
            Category::Testing => Some("testing"),
            Category::Others => None,
        }
    }

    /// Map one crates.io `categories` slug onto a sidebar entry.
    /// Slugs are matched by prefix so sub-categories (e.g.
    /// `development-tools::ffi`) land with their parent. Unknown
    /// slugs fall back to [`Category::Others`].
    pub fn from_slug(slug: &str) -> Category {
        if slug.starts_with("command-line") {
            Category::CommandLine
        } else if slug.starts_with("development-tools") {
            Category::Development
        } else if matches!(slug, "web-programming" | "web-assembly" | "wasm") {
            Category::Web
        } else if slug.starts_with("game") {
            Category::Games
        } else if slug.starts_with("graphics") {
            Category::Graphics
        } else if slug.starts_with("audio") {
            Category::Audio
        } else if matches!(slug, "science" | "mathematics") {
            Category::Science
        } else if matches!(slug, "embedded" | "hardware-support" | "os") {
            Category::Embedded
        } else if slug.starts_with("cryptography") {
            Category::Cryptography
        } else if slug.starts_with("database") {
            Category::Databases
        } else if slug == "network-programming" {
            Category::Networking
        } else if matches!(slug, "asynchronous" | "concurrency") {
            Category::Async
        } else if slug == "testing" {
            Category::Testing
        } else {
            Category::Others
        }
    }

    /// The sidebar category a crate belongs to: the first of its
    /// crates.io slugs that maps to a real entry, else `Others`.
    /// `Explore` never comes out of this — it is the unfiltered view.
    pub fn for_crate(krate: &CrateSummary) -> Category {
        for slug in &krate.categories {
            let cat = Category::from_slug(slug);
            if cat != Category::Others {
                return cat;
            }
        }
        Category::Others
    }
}

/// Which top-level tab is active in the header.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Tab {
    #[default]
    Browse,
    Installed,
    Downloads,
}

impl Tab {
    pub fn label(&self) -> &'static str {
        match self {
            Tab::Browse => "Browse",
            Tab::Installed => "Installed",
            Tab::Downloads => "Downloads",
        }
    }

    pub fn all() -> [Tab; 3] {
        [Tab::Browse, Tab::Installed, Tab::Downloads]
    }
}

/// The current page. Detail and Settings sit on top of their tab;
/// Back returns to the tab page.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Page {
    Browse,
    Installed,
    Downloads,
    Detail { name: String },
    Settings { app_id: String },
}

impl Page {
    /// The tab this page belongs under (Detail -> Browse,
    /// Settings -> Installed).
    pub fn tab(&self) -> Tab {
        match self {
            Page::Browse | Page::Detail { .. } => Tab::Browse,
            Page::Installed | Page::Settings { .. } => Tab::Installed,
            Page::Downloads => Tab::Downloads,
        }
    }
}

/// Navigation + browse-view state. The app owns one of these; every
/// transition is a method here so the rules are testable headless.
#[derive(Debug, Clone)]
pub struct Nav {
    pub page: Page,
    /// Sidebar category filter on the Browse page.
    pub category: Category,
    /// true = grid tiles, false = list rows.
    pub grid: bool,
    /// Index into the featured carousel.
    pub featured_idx: usize,
}

impl Default for Nav {
    fn default() -> Self {
        Self { page: Page::Browse, category: Category::Explore, grid: true, featured_idx: 0 }
    }
}

impl Nav {
    /// Switch top-level tab (resets any Detail/Settings page).
    pub fn select_tab(&mut self, tab: Tab) {
        self.page = match tab {
            Tab::Browse => Page::Browse,
            Tab::Installed => Page::Installed,
            Tab::Downloads => Page::Downloads,
        };
    }

    /// Pick a sidebar category; returns to the Browse page.
    pub fn select_category(&mut self, category: Category) {
        self.category = category;
        self.page = Page::Browse;
    }

    /// Open a crate's detail page.
    pub fn open_detail(&mut self, name: &str) {
        self.page = Page::Detail { name: name.to_string() };
    }

    /// Open the permissions editor for an installed app.
    pub fn open_settings(&mut self, app_id: &str) {
        self.page = Page::Settings { app_id: app_id.to_string() };
    }

    /// Back from Detail -> Browse, Settings -> Installed.
    /// Returns true when it moved somewhere.
    pub fn go_back(&mut self) -> bool {
        match &self.page {
            Page::Detail { .. } => {
                self.page = Page::Browse;
                true
            }
            Page::Settings { .. } => {
                self.page = Page::Installed;
                true
            }
            _ => false,
        }
    }

    /// Advance the featured carousel, wrapping around `count` items.
    pub fn next_featured(&mut self, count: usize) {
        if count == 0 {
            self.featured_idx = 0;
            return;
        }
        self.featured_idx = (self.featured_idx + 1) % count;
    }

    /// Step the featured carousel back, wrapping around `count` items.
    pub fn prev_featured(&mut self, count: usize) {
        if count == 0 {
            self.featured_idx = 0;
            return;
        }
        self.featured_idx = (self.featured_idx + count - 1) % count;
    }
}

/// The "Featured Crates" carousel: the `n` most-downloaded crates,
/// most downloaded first. Empty input -> empty output, never a crash.
pub fn featured_crates<'a>(crates: &'a [CrateSummary], n: usize) -> Vec<&'a CrateSummary> {
    let mut sorted: Vec<&CrateSummary> = crates.iter().collect();
    sorted.sort_by(|a, b| b.downloads.cmp(&a.downloads));
    sorted.truncate(n);
    sorted
}

/// Browse results filtered to one sidebar category. `Explore` and
/// `Others` are special: Explore returns everything, Others returns
/// only crates whose category is Others.
pub fn filter_by_category<'a>(crates: &'a [CrateSummary], category: Category) -> Vec<&'a CrateSummary> {
    match category {
        Category::Explore => crates.iter().collect(),
        cat => crates.iter().filter(|c| Category::for_crate(c) == cat).collect(),
    }
}

/// Group Browse results into one section per sidebar category that
/// has at least one crate, in sidebar order. Used for the
/// category sections under the carousel.
pub fn group_by_category<'a>(
    crates: &'a [CrateSummary],
) -> Vec<(Category, Vec<&'a CrateSummary>)> {
    let mut out = vec![];
    for cat in Category::all() {
        if cat == Category::Explore {
            continue;
        }
        let members = filter_by_category(crates, cat);
        if !members.is_empty() {
            out.push((cat, members));
        }
    }
    out
}

/// What action a crate card offers. The UI must never show Install
/// for an installed crate or Launch for a missing one — this is the
/// single place that decision is made.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CardAction {
    Install,
    Installing { progress: String },
    Installed,
    Failed { message: String },
}

/// Decide a card's action from the installed set and the install
/// state machine. `state` is the live `InstallState` for the crate
/// when one exists (installing / failed); `installed` is whether
/// the store lists it.
pub fn card_action(
    installed: bool,
    state: Option<&InstallState>,
) -> CardAction {
    if let Some(s) = state {
        match s {
            InstallState::Installing { progress } => {
                return CardAction::Installing { progress: progress.clone() }
            }
            InstallState::Failed { message } => {
                return CardAction::Failed { message: message.clone() }
            }
            InstallState::Installed => return CardAction::Installed,
            InstallState::NotInstalled => {}
        }
    }
    if installed {
        CardAction::Installed
    } else {
        CardAction::Install
    }
}

/// A completed download, for the Downloads page history.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CompletedDownload {
    pub name: String,
    pub version: String,
    pub success: bool,
    pub message: String,
}

/// Letter-tile palette (AppImagePool-style): crates have no icons,
/// so each tile is the crate's first letter on a distinct colour.
/// Deterministic per name — the same crate always gets the same tile.
pub const TILE_COLORS: [(u8, u8, u8); 8] = [
    (46, 111, 214),  // blue
    (46, 160, 90),   // green
    (214, 124, 46),  // orange
    (124, 92, 214),  // purple
    (46, 160, 160),  // teal
    (201, 60, 60),   // red
    (201, 92, 140),  // pink
    (140, 110, 70),  // brown
];

/// Pick a tile colour for a crate name (simple stable hash).
pub fn tile_color(name: &str) -> (u8, u8, u8) {
    let mut h: u64 = 0;
    for b in name.bytes() {
        h = h.wrapping_mul(31).wrapping_add(b as u64);
    }
    TILE_COLORS[(h as usize) % TILE_COLORS.len()]
}

/// The letter shown on a crate's tile: first character, upper-cased.
/// Empty name -> "?" (never panics on an empty string).
pub fn tile_letter(name: &str) -> char {
    name.chars().next().map(|c| c.to_ascii_uppercase()).unwrap_or('?')
}

/// The rows the detail page shows for a crate: label + URL, only for
/// links the crates.io record actually has. No Authors row —
/// crates.io provides none, so none is invented.
pub fn detail_links(krate: &CrateSummary) -> Vec<(&'static str, String)> {
    let mut out = vec![];
    if let Some(u) = &krate.documentation {
        out.push(("Documentation", u.clone()));
    }
    if let Some(u) = &krate.repository {
        out.push(("Repository", u.clone()));
    }
    if let Some(u) = &krate.homepage {
        out.push(("Homepage", u.clone()));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use cratestore_core::curated_list;

    fn summary(name: &str, downloads: u64, categories: &[&str]) -> CrateSummary {
        CrateSummary {
            name: name.to_string(),
            version: "1.0.0".to_string(),
            description: String::new(),
            downloads,
            keywords: vec![],
            homepage: None,
            documentation: None,
            repository: None,
            updated_at: None,
            license: None,
            categories: categories.iter().map(|s| s.to_string()).collect(),
        }
    }

    #[test]
    fn slug_mapping_covers_sidebar() {
        assert_eq!(Category::from_slug("command-line-utilities"), Category::CommandLine);
        assert_eq!(Category::from_slug("command-line-interface"), Category::CommandLine);
        assert_eq!(Category::from_slug("development-tools"), Category::Development);
        assert_eq!(Category::from_slug("development-tools::ffi"), Category::Development);
        assert_eq!(Category::from_slug("web-programming"), Category::Web);
        assert_eq!(Category::from_slug("web-assembly"), Category::Web);
        assert_eq!(Category::from_slug("game-engines"), Category::Games);
        assert_eq!(Category::from_slug("games"), Category::Games);
        assert_eq!(Category::from_slug("graphics"), Category::Graphics);
        assert_eq!(Category::from_slug("audio"), Category::Audio);
        assert_eq!(Category::from_slug("science"), Category::Science);
        assert_eq!(Category::from_slug("mathematics"), Category::Science);
        assert_eq!(Category::from_slug("embedded"), Category::Embedded);
        assert_eq!(Category::from_slug("hardware-support"), Category::Embedded);
        assert_eq!(Category::from_slug("cryptography"), Category::Cryptography);
        assert_eq!(Category::from_slug("database"), Category::Databases);
        assert_eq!(Category::from_slug("database-implementations"), Category::Databases);
        assert_eq!(Category::from_slug("network-programming"), Category::Networking);
        assert_eq!(Category::from_slug("asynchronous"), Category::Async);
        assert_eq!(Category::from_slug("concurrency"), Category::Async);
        assert_eq!(Category::from_slug("testing"), Category::Testing);
    }

    #[test]
    fn slug_mapping_unknown_falls_back_to_others() {
        assert_eq!(Category::from_slug("parsing"), Category::Others);
        assert_eq!(Category::from_slug(""), Category::Others);
        assert_eq!(Category::from_slug("template-engine"), Category::Others);
    }

    #[test]
    fn slug_round_trips_for_real_categories() {
        // Every category with a slug maps back to itself, so a
        // category-scoped search through the CLI lands in the same
        // sidebar entry the user clicked.
        for cat in Category::all() {
            match cat.slug() {
                Some(slug) => assert_eq!(Category::from_slug(slug), cat, "{slug}"),
                None => assert!(matches!(cat, Category::Explore | Category::Others)),
            }
        }
        assert_eq!(Category::CommandLine.slug(), Some("command-line-utilities"));
        assert_eq!(Category::Web.slug(), Some("web-programming"));
        assert_eq!(Category::Games.slug(), Some("game-development"));
        assert_eq!(Category::Explore.slug(), None);
        assert_eq!(Category::Others.slug(), None);
    }

    #[test]
    fn for_crate_prefers_first_real_category() {
        let c = summary("x", 0, &["parsing", "web-programming"]);
        assert_eq!(Category::for_crate(&c), Category::Web);
        let c = summary("y", 0, &["parsing"]);
        assert_eq!(Category::for_crate(&c), Category::Others);
        let c = summary("z", 0, &[]);
        assert_eq!(Category::for_crate(&c), Category::Others);
    }

    #[test]
    fn nav_browse_detail_back() {
        let mut nav = Nav::default();
        assert_eq!(nav.page, Page::Browse);
        nav.open_detail("serde");
        assert_eq!(nav.page, Page::Detail { name: "serde".into() });
        assert_eq!(nav.page.tab(), Tab::Browse);
        assert!(nav.go_back());
        assert_eq!(nav.page, Page::Browse);
        assert!(!nav.go_back());
    }

    #[test]
    fn nav_settings_back_goes_to_installed() {
        let mut nav = Nav::default();
        nav.open_settings("io.crates.serde");
        assert_eq!(nav.page.tab(), Tab::Installed);
        assert!(nav.go_back());
        assert_eq!(nav.page, Page::Installed);
    }

    #[test]
    fn nav_tab_switch_resets_detail() {
        let mut nav = Nav::default();
        nav.open_detail("tokio");
        nav.select_tab(Tab::Downloads);
        assert_eq!(nav.page, Page::Downloads);
        nav.select_tab(Tab::Browse);
        assert_eq!(nav.page, Page::Browse);
    }

    #[test]
    fn nav_category_select_returns_to_browse() {
        let mut nav = Nav::default();
        nav.open_detail("serde");
        nav.select_category(Category::Web);
        assert_eq!(nav.page, Page::Browse);
        assert_eq!(nav.category, Category::Web);
    }

    #[test]
    fn featured_picks_top_downloads_in_order() {
        let crates = vec![
            summary("a", 10, &[]),
            summary("b", 500, &[]),
            summary("c", 50, &[]),
            summary("d", 900, &[]),
        ];
        let top = featured_crates(&crates, 3);
        assert_eq!(top.len(), 3);
        assert_eq!(top[0].name, "d");
        assert_eq!(top[1].name, "b");
        assert_eq!(top[2].name, "c");
        // More requested than available: returns all, sorted.
        assert_eq!(featured_crates(&crates, 10).len(), 4);
        // Empty input: empty, no crash.
        assert!(featured_crates(&[], 5).is_empty());
        assert!(featured_crates(&crates, 0).is_empty());
    }

    #[test]
    fn featured_carousel_wraps() {
        let mut nav = Nav::default();
        nav.next_featured(3);
        assert_eq!(nav.featured_idx, 1);
        nav.next_featured(3);
        nav.next_featured(3);
        assert_eq!(nav.featured_idx, 0);
        nav.prev_featured(3);
        assert_eq!(nav.featured_idx, 2);
        nav.next_featured(0);
        assert_eq!(nav.featured_idx, 0);
        nav.prev_featured(0);
        assert_eq!(nav.featured_idx, 0);
    }

    #[test]
    fn group_by_category_uses_stamped_categories() {
        // The client stamps category-scoped search results with the
        // requested slug (the search endpoint omits categories); the
        // sections must land in the right sidebar entry.
        let crates = vec![
            summary("clap", 100, &["command-line-utilities"]),
            summary("axum", 90, &["web-programming"]),
            summary("bevy", 80, &["game-development"]),
        ];
        let sections = group_by_category(&crates);
        let labels: Vec<(&str, usize)> = sections
            .iter()
            .map(|(c, m)| (c.label(), m.len()))
            .collect();
        assert!(labels.contains(&("Command Line", 1)), "{labels:?}");
        assert!(labels.contains(&("Web", 1)), "{labels:?}");
        assert!(labels.contains(&("Games", 1)), "{labels:?}");
    }

    #[test]
    fn for_crate_uses_cli_stamped_slug() {
        // A crate stamped "command-line-utilities" by
        // search_category files under Command Line, not Others.
        let c = summary("ripgrep", 0, &["command-line-utilities"]);
        assert_eq!(Category::for_crate(&c), Category::CommandLine);
    }

    #[test]
    fn filter_by_category_explore_is_unfiltered() {
        let crates = vec![
            summary("a", 1, &["web-programming"]),
            summary("b", 1, &["games"]),
        ];
        assert_eq!(filter_by_category(&crates, Category::Explore).len(), 2);
        assert_eq!(filter_by_category(&crates, Category::Web).len(), 1);
        assert_eq!(filter_by_category(&crates, Category::Web)[0].name, "a");
        assert_eq!(filter_by_category(&crates, Category::Games).len(), 1);
        assert!(filter_by_category(&crates, Category::Audio).is_empty());
        // A crate with no categories lands in Others.
        let crates = vec![summary("c", 1, &[])];
        assert_eq!(filter_by_category(&crates, Category::Others).len(), 1);
    }

    #[test]
    fn group_by_category_skips_empty_sections() {
        let crates = vec![
            summary("a", 1, &["web-programming"]),
            summary("b", 1, &["web-programming"]),
            summary("c", 1, &["games"]),
        ];
        let groups = group_by_category(&crates);
        assert_eq!(groups.len(), 2);
        assert_eq!(groups[0].0, Category::Web);
        assert_eq!(groups[0].1.len(), 2);
        assert_eq!(groups[1].0, Category::Games);
        assert!(group_by_category(&[]).is_empty());
    }

    #[test]
    fn card_action_never_offers_install_for_installed() {
        assert_eq!(card_action(true, None), CardAction::Installed);
        assert_eq!(card_action(false, None), CardAction::Install);
        assert_eq!(
            card_action(true, Some(&InstallState::NotInstalled)),
            CardAction::Installed
        );
        assert_eq!(
            card_action(false, Some(&InstallState::NotInstalled)),
            CardAction::Install
        );
        assert_eq!(
            card_action(false, Some(&InstallState::Installing { progress: "x".into() })),
            CardAction::Installing { progress: "x".into() }
        );
        assert_eq!(
            card_action(false, Some(&InstallState::Failed { message: "boom".into() })),
            CardAction::Failed { message: "boom".into() }
        );
        assert_eq!(
            card_action(false, Some(&InstallState::Installed)),
            CardAction::Installed
        );
    }

    #[test]
    fn tile_color_is_stable_and_letter_is_first_char() {
        assert_eq!(tile_color("serde"), tile_color("serde"));
        assert_ne!(tile_color("serde"), tile_color("tokio"));
        assert!(TILE_COLORS.contains(&tile_color("serde")));
        assert_eq!(tile_letter("serde"), 'S');
        assert_eq!(tile_letter("my-crate"), 'M');
        assert_eq!(tile_letter(""), '?');
        assert_eq!(tile_letter("9lives"), '9');
    }

    #[test]
    fn detail_links_only_what_the_record_has() {
        let mut c = summary("x", 0, &[]);
        c.documentation = Some("https://docs.rs/x".into());
        c.homepage = Some("https://example.org".into());
        let links = detail_links(&c);
        assert_eq!(links.len(), 2);
        assert_eq!(links[0].0, "Documentation");
        assert_eq!(links[1].0, "Homepage");
        // No links at all -> empty, no invented rows.
        let c = summary("y", 0, &[]);
        assert!(detail_links(&c).is_empty());
        // Repository row appears when present.
        let mut c = summary("z", 0, &[]);
        c.repository = Some("https://github.com/example/z".into());
        assert_eq!(detail_links(&c).len(), 1);
        assert_eq!(detail_links(&c)[0].0, "Repository");
    }

    #[test]
    fn curated_list_survives_viewmodel() {
        // The offline fallback must still feed every view: featured,
        // grouping, tiles — nothing may crash on missing categories.
        let list = curated_list();
        assert!(!featured_crates(&list, 5).is_empty());
        assert_eq!(filter_by_category(&list, Category::Explore).len(), list.len());
        for c in &list {
            let _ = tile_color(&c.name);
            let _ = tile_letter(&c.name);
            let _ = detail_links(c);
        }
    }

    #[test]
    fn page_tab_mapping() {
        assert_eq!(Page::Browse.tab(), Tab::Browse);
        assert_eq!(Page::Detail { name: "x".into() }.tab(), Tab::Browse);
        assert_eq!(Page::Installed.tab(), Tab::Installed);
        assert_eq!(Page::Settings { app_id: "a".into() }.tab(), Tab::Installed);
        assert_eq!(Page::Downloads.tab(), Tab::Downloads);
    }
}
