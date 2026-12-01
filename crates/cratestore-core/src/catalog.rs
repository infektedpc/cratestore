//! Catalogue types: what a crate looks like to the GUI, plus the
//! offline curated fallback list.
//!
//! The data itself comes from rustpack, never from here: browse and
//! search go through `rustpack search --json`, detail through
//! `rustpack info --json` (see [`crate::client`]). This module only
//! defines the shapes the GUI renders and the sort orders it offers.
//! No HTTP, no store paths, no `flatpack.toml` — nothing in here
//! touches the network or the disk.

/// Sort orders the UI offers, mapped to the crates.io `sort` param
/// that `rustpack search` passes through.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SortOrder {
    /// `downloads` — most downloaded first.
    #[default]
    Downloads,
    /// `recent-downloads` — recently updated / trending.
    RecentlyUpdated,
    /// `relevance` — best match for the query.
    Relevance,
}

impl SortOrder {
    pub fn api_param(&self) -> &'static str {
        match self {
            SortOrder::Downloads => "downloads",
            SortOrder::RecentlyUpdated => "recent-downloads",
            SortOrder::Relevance => "relevance",
        }
    }

    pub fn label(&self) -> &'static str {
        match self {
            SortOrder::Downloads => "Most downloaded",
            SortOrder::RecentlyUpdated => "Recently updated",
            SortOrder::Relevance => "Relevance",
        }
    }

    pub fn all() -> [SortOrder; 3] {
        [
            SortOrder::Downloads,
            SortOrder::RecentlyUpdated,
            SortOrder::Relevance,
        ]
    }
}

/// One crate as shown in browse/search results. Built by
/// [`crate::client`] from a `rustpack search --json` document.
/// Field-for-field the same shape the old direct crates.io client
/// produced, so the view-model and GUI are unchanged.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CrateSummary {
    pub name: String,
    /// Newest version (`newest_version` in the JSON).
    pub version: String,
    pub description: String,
    pub downloads: u64,
    pub keywords: Vec<String>,
    pub homepage: Option<String>,
    pub documentation: Option<String>,
    pub repository: Option<String>,
    pub updated_at: Option<String>,
    /// SPDX license string from the record, when the API provides one.
    /// Note crates.io omits license on *search* responses — this is
    /// filled in from `info` (detail) instead.
    pub license: Option<String>,
    /// crates.io category slugs (e.g. `"command-line-utilities"`),
    /// used by the UI to file the crate under a sidebar category.
    /// The search endpoint omits them; a category-scoped search
    /// stamps them (see [`crate::client::RustpackCli::search_category`]).
    pub categories: Vec<String>,
}

impl CrateSummary {
    pub fn description_or_placeholder(&self) -> &str {
        if self.description.is_empty() {
            "(no description)"
        } else {
            &self.description
        }
    }
}

/// Detail view data: summary + recent versions + dependency count.
#[derive(Debug, Clone)]
pub struct CrateDetail {
    pub summary: CrateSummary,
    pub versions: Vec<CrateVersion>,
    pub dependency_count: Option<usize>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CrateVersion {
    pub num: String,
    pub created_at: Option<String>,
    pub downloads: u64,
}

/// Offline fallback: a small bundled curated list, shown with the
/// OFFLINE badge. Never empty, never a network call.
pub fn curated_list() -> Vec<CrateSummary> {
    let mk = |name: &str, version: &str, desc: &str, downloads: u64, keywords: &[&str]| {
        CrateSummary {
            name: name.to_string(),
            version: version.to_string(),
            description: desc.to_string(),
            downloads,
            keywords: keywords.iter().map(|k| k.to_string()).collect(),
            homepage: None,
            documentation: Some(format!("https://docs.rs/{name}")),
            repository: None,
            updated_at: None,
            license: None,
            categories: vec![],
        }
    };
    vec![
        mk("serde", "1.0.229", "A generic serialization/deserialization framework", 1_756_634_681, &["serialization", "serde"]),
        mk("tokio", "1.48.0", "An event-driven, non-blocking I/O platform for writing async applications", 900_000_000, &["async", "runtime"]),
        mk("clap", "4.5.0", "A simple to use, efficient, and full-featured Command Line Argument Parser", 700_000_000, &["cli", "args"]),
        mk("anyhow", "1.0.100", "Flexible concrete Error type built on std::error::Error", 600_000_000, &["error", "handling"]),
        mk("regex", "1.12.0", "An implementation of regular expressions for Rust", 500_000_000, &["regex", "pattern"]),
        mk("rand", "0.9.2", "Random number generators and other randomness functionality", 400_000_000, &["random", "rng"]),
        mk("tracing", "0.1.41", "Application-level tracing for Rust", 350_000_000, &["logging", "tracing"]),
        mk("reqwest", "0.12.0", "An easy and powerful Rust HTTP Client", 300_000_000, &["http", "client"]),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sort_order_labels_and_params() {
        assert_eq!(SortOrder::Downloads.api_param(), "downloads");
        assert_eq!(SortOrder::RecentlyUpdated.api_param(), "recent-downloads");
        assert_eq!(SortOrder::Relevance.api_param(), "relevance");
        assert_eq!(SortOrder::all().len(), 3);
        assert_eq!(SortOrder::default(), SortOrder::Downloads);
    }

    #[test]
    fn curated_list_has_required_crates() {
        let list = curated_list();
        assert_eq!(list.len(), 8);
        let names: Vec<&str> = list.iter().map(|c| c.name.as_str()).collect();
        for n in ["serde", "tokio", "clap", "anyhow", "regex", "rand", "tracing", "reqwest"] {
            assert!(names.contains(&n), "curated list missing {n}");
        }
        for c in &list {
            assert!(!c.description.is_empty(), "{} needs a summary", c.name);
            assert!(!c.version.is_empty());
        }
    }

    #[test]
    fn curated_list_documentation_links_and_distinct_names() {
        let list = curated_list();
        let mut names = std::collections::HashSet::new();
        for c in &list {
            assert!(names.insert(c.name.clone()), "duplicate curated name {}", c.name);
            assert!(
                c.documentation.as_deref().is_some_and(|d| d.starts_with("https://docs.rs/")),
                "{} should link to docs.rs",
                c.name
            );
        }
    }

    #[test]
    fn sort_order_params_are_distinct() {
        let params: Vec<&str> = SortOrder::all().iter().map(|s| s.api_param()).collect();
        assert_eq!(params, vec!["downloads", "recent-downloads", "relevance"]);
        let labels: Vec<&str> = SortOrder::all().iter().map(|s| s.label()).collect();
        assert_eq!(labels.len(), 3);
        assert_ne!(labels[0], labels[1]);
    }

    #[test]
    fn crate_version_equality() {
        let a = CrateVersion { num: "1.0.0".into(), created_at: None, downloads: 3 };
        let b = a.clone();
        assert_eq!(a, b);
        let c = CrateVersion { num: "1.0.1".into(), created_at: None, downloads: 3 };
        assert_ne!(a, c);
    }

    #[test]
    fn description_placeholder() {
        let mut c = curated_list().into_iter().next().unwrap();
        assert_eq!(c.description_or_placeholder(), c.description.clone());
        c.description.clear();
        assert_eq!(c.description_or_placeholder(), "(no description)");
    }
}
