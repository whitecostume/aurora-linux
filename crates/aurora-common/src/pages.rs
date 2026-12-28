//! The Settings window's pages, shared with the launcher's global search.
//!
//! Two processes need this page registry: `aurora-settings` paints its nav from
//! the table, while `aurora-shell` turns a query like "wifi" into
//! `aurora-settings --network`. Keeping the identity and CLI flag table here
//! means a search result and the page it opens cannot drift apart. All
//! localized labels, group names, and per-language `.keywords` live in
//! `i18n/<lang>/common.ftl` and are queried through `aurora-i18n`.
//!
//! UF29 streamlined the sidebar from 22 pages into 5 groups / 12 canonical
//! pages so the entire navigation fits inside the 1120×720 reference window
//! without scrolling. Every legacy `PageId` variant and CLI flag (e.g.
//! `--wallpaper`, `--accounts`, `--keyboard`, `--printers`, `--input-method`,
//! `--defaults`, `--startup`, `--updates`, `--drivers`, `--storage`) stays
//! supported via [`resolve_flag`] and [`PageId::nav_parent`].

/// A page's stable identity, independent of its display label.
///
/// The 12 canonical pages appear in [`PAGES`]; the 10 legacy variants route to
/// their merged parent page's sub-tab or sub-view.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum PageId {
    Appearance,
    Wallpaper,
    Lock,
    Accounts,
    Display,
    Pointer,
    Keyboard,
    Sound,
    Power,
    Updates,
    Network,
    Bluetooth,
    Permissions,
    Defaults,
    About,
    Language,
    InputMethod,
    Accessibility,
    Drivers,
    Startup,
    Storage,
    Printers,
}

impl PageId {
    /// The canonical sidebar page that owns this route.
    pub const fn nav_parent(self) -> Self {
        match self {
            Self::Wallpaper => Self::Appearance,
            Self::Accounts => Self::Lock,
            Self::Keyboard => Self::Pointer,
            Self::Printers => Self::Bluetooth,
            Self::InputMethod => Self::Language,
            Self::Defaults | Self::Startup => Self::Permissions,
            Self::Updates | Self::Drivers | Self::Storage => Self::About,
            other => other,
        }
    }

    /// Merged sub-pages absorbed into this canonical sidebar page.
    pub const fn sub_pages(self) -> &'static [Self] {
        match self {
            Self::Appearance => &[Self::Wallpaper],
            Self::Lock => &[Self::Accounts],
            Self::Pointer => &[Self::Keyboard],
            Self::Bluetooth => &[Self::Printers],
            Self::Language => &[Self::InputMethod],
            Self::Permissions => &[Self::Defaults, Self::Startup],
            Self::About => &[Self::Updates, Self::Drivers, Self::Storage],
            _ => &[],
        }
    }

    /// The CLI flag (without leading `--`) for any canonical or legacy page.
    pub const fn flag(self) -> &'static str {
        match self {
            Self::Appearance => "appearance",
            Self::Wallpaper => "wallpaper",
            Self::Lock => "lock",
            Self::Accounts => "accounts",
            Self::Display => "display",
            Self::Pointer => "pointer",
            Self::Keyboard => "keyboard",
            Self::Sound => "sound",
            Self::Power => "power",
            Self::Updates => "updates",
            Self::Network => "network",
            Self::Bluetooth => "bluetooth",
            Self::Permissions => "permissions",
            Self::Defaults => "defaults",
            Self::About => "about",
            Self::Language => "language",
            Self::InputMethod => "input-method",
            Self::Accessibility => "accessibility",
            Self::Drivers => "drivers",
            Self::Startup => "startup",
            Self::Storage => "storage",
            Self::Printers => "printers",
        }
    }

    /// Canonical English label for matching across languages.
    pub const fn english(self) -> &'static str {
        match self {
            Self::Appearance => "Appearance & Wallpaper",
            Self::Wallpaper => "Wallpaper",
            Self::Lock => "Lock Screen & Accounts",
            Self::Accounts => "Accounts",
            Self::Display => "Display",
            Self::Pointer => "Keyboard & Mouse",
            Self::Keyboard => "Keyboard",
            Self::Sound => "Sound",
            Self::Power => "Power",
            Self::Updates => "Updates",
            Self::Network => "Network",
            Self::Bluetooth => "Bluetooth & Devices",
            Self::Permissions => "Apps & Permissions",
            Self::Defaults => "Defaults",
            Self::About => "About & Updates",
            Self::Language => "Language & Input",
            Self::InputMethod => "Input Method",
            Self::Accessibility => "Accessibility",
            Self::Drivers => "Drivers",
            Self::Startup => "Startup Apps",
            Self::Storage => "Storage",
            Self::Printers => "Printers",
        }
    }
}

/// Resolve any canonical or legacy settings CLI flag (without leading `--`).
pub fn resolve_flag(flag: &str) -> Option<PageId> {
    match flag {
        "appearance" => Some(PageId::Appearance),
        "wallpaper" => Some(PageId::Wallpaper),
        "lock" => Some(PageId::Lock),
        "accounts" => Some(PageId::Accounts),
        "display" => Some(PageId::Display),
        "sound" => Some(PageId::Sound),
        "pointer" => Some(PageId::Pointer),
        "keyboard" => Some(PageId::Keyboard),
        "bluetooth" => Some(PageId::Bluetooth),
        "printers" => Some(PageId::Printers),
        "power" => Some(PageId::Power),
        "network" => Some(PageId::Network),
        "language" => Some(PageId::Language),
        "input-method" => Some(PageId::InputMethod),
        "permissions" => Some(PageId::Permissions),
        "defaults" => Some(PageId::Defaults),
        "startup" => Some(PageId::Startup),
        "accessibility" => Some(PageId::Accessibility),
        "about" => Some(PageId::About),
        "updates" => Some(PageId::Updates),
        "drivers" => Some(PageId::Drivers),
        "storage" => Some(PageId::Storage),
        _ => None,
    }
}

/// One canonical page of the Settings window sidebar.
pub struct Page {
    pub id: PageId,
    /// Canonical English name (also matched by search across all languages).
    pub english: &'static str,
    /// The settings binary's flag without the leading `--`.
    pub flag: &'static str,
    /// Which of [`GROUPS`] this page belongs to.
    pub group: usize,
}

impl Page {
    /// Whether a lower-cased query matches this page's canonical English name,
    /// CLI flag, or any absorbed sub-page's English name or CLI flag.
    pub fn matches(&self, needle: &str) -> bool {
        if self.english.to_lowercase().contains(needle) || self.flag.contains(needle) {
            return true;
        }
        self.id
            .sub_pages()
            .iter()
            .any(|sub| sub.english().to_lowercase().contains(needle) || sub.flag().contains(needle))
    }
}

/// Stable identifiers of the five nav groups, in the UF29 order.
/// Localized headings come from `aurora_i18n::group_label`.
pub const GROUPS: [&str; 5] = ["personal", "hardware", "connection", "security", "system"];

/// Every canonical sidebar page, in nav order (5 groups, 12 pages).
pub const PAGES: [Page; 12] = [
    // Group 0: Appearance & Personalization (外观与个性)
    Page {
        id: PageId::Appearance,
        english: "Appearance & Wallpaper",
        flag: "appearance",
        group: 0,
    },
    Page {
        id: PageId::Lock,
        english: "Lock Screen & Accounts",
        flag: "lock",
        group: 0,
    },
    // Group 1: Hardware & Audio (硬件与视听)
    Page {
        id: PageId::Display,
        english: "Display",
        flag: "display",
        group: 1,
    },
    Page {
        id: PageId::Sound,
        english: "Sound",
        flag: "sound",
        group: 1,
    },
    Page {
        id: PageId::Pointer,
        english: "Keyboard & Mouse",
        flag: "pointer",
        group: 1,
    },
    Page {
        id: PageId::Bluetooth,
        english: "Bluetooth & Devices",
        flag: "bluetooth",
        group: 1,
    },
    Page {
        id: PageId::Power,
        english: "Power",
        flag: "power",
        group: 1,
    },
    // Group 2: Connection & Input (连接与输入)
    Page {
        id: PageId::Network,
        english: "Network",
        flag: "network",
        group: 2,
    },
    Page {
        id: PageId::Language,
        english: "Language & Input",
        flag: "language",
        group: 2,
    },
    // Group 3: Apps & Security (应用与安全)
    Page {
        id: PageId::Permissions,
        english: "Apps & Permissions",
        flag: "permissions",
        group: 3,
    },
    Page {
        id: PageId::Accessibility,
        english: "Accessibility",
        flag: "accessibility",
        group: 3,
    },
    // Group 4: System (系统)
    Page {
        id: PageId::About,
        english: "About & Updates",
        flag: "about",
        group: 4,
    },
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_page_has_a_unique_identity_flag_and_english_name() {
        let mut ids = Vec::new();
        let mut flags = Vec::new();
        let mut names = Vec::new();
        for page in PAGES {
            assert!(!ids.contains(&page.id), "duplicate id {:?}", page.id);
            ids.push(page.id);
            assert!(!page.flag.is_empty(), "{} has no CLI flag", page.english);
            assert!(!flags.contains(&page.flag), "duplicate flag {}", page.flag);
            flags.push(page.flag);
            assert!(!names.contains(&page.english), "duplicate {}", page.english);
            names.push(page.english);
            assert!(page.group < GROUPS.len(), "{} has no group", page.english);
        }
        assert_eq!(PAGES.len(), 12);
    }

    #[test]
    fn every_group_has_at_least_one_page() {
        for group in 0..GROUPS.len() {
            assert!(
                PAGES.iter().any(|page| page.group == group),
                "group {group} is empty"
            );
        }
    }

    #[test]
    fn legacy_cli_flags_resolve_and_map_to_canonical_parents() {
        let legacy = [
            ("wallpaper", PageId::Wallpaper, PageId::Appearance),
            ("accounts", PageId::Accounts, PageId::Lock),
            ("keyboard", PageId::Keyboard, PageId::Pointer),
            ("printers", PageId::Printers, PageId::Bluetooth),
            ("input-method", PageId::InputMethod, PageId::Language),
            ("defaults", PageId::Defaults, PageId::Permissions),
            ("startup", PageId::Startup, PageId::Permissions),
            ("updates", PageId::Updates, PageId::About),
            ("drivers", PageId::Drivers, PageId::About),
            ("storage", PageId::Storage, PageId::About),
        ];
        for (flag, expected_id, expected_parent) in legacy {
            let resolved = resolve_flag(flag).expect(flag);
            assert_eq!(resolved, expected_id);
            assert_eq!(resolved.nav_parent(), expected_parent);
            assert!(
                PAGES.iter().any(|p| p.id == expected_parent),
                "parent {expected_parent:?} missing from PAGES"
            );
        }
        for page in PAGES {
            assert_eq!(resolve_flag(page.flag), Some(page.id));
            assert_eq!(page.id.nav_parent(), page.id);
        }
    }

    #[test]
    fn a_page_matches_its_english_name_flag_and_sub_pages() {
        let network = PAGES
            .iter()
            .find(|page| page.id == PageId::Network)
            .expect("network page");
        assert!(network.matches("network"));
        assert!(!network.matches("bluetooth"));

        let about = PAGES
            .iter()
            .find(|page| page.id == PageId::About)
            .expect("about page");
        assert!(about.matches("updates"));
        assert!(about.matches("drivers"));
        assert!(about.matches("storage"));

        let perms = PAGES
            .iter()
            .find(|page| page.id == PageId::Permissions)
            .expect("permissions page");
        assert!(perms.matches("defaults"));
        assert!(perms.matches("startup"));
    }
}
