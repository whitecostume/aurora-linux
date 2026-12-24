//! The Settings window's pages, shared with the launcher's global search.
//!
//! Two processes need this page registry: `aurora-settings` paints its nav from
//! the table, while `aurora-shell` turns a query like "wifi" into
//! `aurora-settings --network`. Keeping the identity and CLI flag table here
//! means a search result and the page it opens cannot drift apart. All
//! localized labels, group names, and per-language `.keywords` live in
//! `i18n/<lang>/common.ftl` and are queried through `aurora-i18n`.

/// A page's stable identity, independent of its display label.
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

/// One page of the Settings window.
pub struct Page {
    pub id: PageId,
    /// Canonical English name (also matched by search across all languages).
    pub english: &'static str,
    /// The settings binary's flag without the leading `--`.
    ///
    /// Every page has one; the shell uses it to open a search result directly
    /// on that page instead of the default Appearance page.
    pub flag: &'static str,
    /// Which of [`GROUPS`] this page belongs to.
    pub group: usize,
}

impl Page {
    /// Whether a lower-cased query matches this page's canonical English name
    /// or CLI flag. For full localized matching (localized label, group, and
    /// `.keywords` attributes), use `aurora_i18n::page_matches`.
    pub fn matches(&self, needle: &str) -> bool {
        self.english.to_lowercase().contains(needle) || self.flag.contains(needle)
    }
}

/// Stable identifiers of the five nav groups, in the design's order.
/// Localized headings come from `aurora_i18n::group_label`.
pub const GROUPS: [&str; 5] = ["personal", "system", "connection", "security", "about"];

/// Every page, in nav order.
pub const PAGES: [Page; 22] = [
    Page {
        id: PageId::Appearance,
        english: "Appearance",
        flag: "appearance",
        group: 0,
    },
    Page {
        id: PageId::Wallpaper,
        english: "Wallpaper",
        flag: "wallpaper",
        group: 0,
    },
    Page {
        id: PageId::Lock,
        english: "Lock",
        flag: "lock",
        group: 0,
    },
    Page {
        id: PageId::Accounts,
        english: "Accounts",
        flag: "accounts",
        group: 1,
    },
    Page {
        id: PageId::Display,
        english: "Display",
        flag: "display",
        group: 1,
    },
    Page {
        id: PageId::Pointer,
        english: "Pointer",
        flag: "pointer",
        group: 1,
    },
    Page {
        id: PageId::Keyboard,
        english: "Keyboard",
        flag: "keyboard",
        group: 1,
    },
    Page {
        id: PageId::Sound,
        english: "Sound",
        flag: "sound",
        group: 1,
    },
    Page {
        id: PageId::Power,
        english: "Power",
        flag: "power",
        group: 1,
    },
    Page {
        id: PageId::Updates,
        english: "Updates",
        flag: "updates",
        group: 1,
    },
    Page {
        id: PageId::Language,
        english: "Language",
        flag: "language",
        group: 1,
    },
    Page {
        id: PageId::InputMethod,
        english: "Input Method",
        flag: "input-method",
        group: 1,
    },
    Page {
        id: PageId::Accessibility,
        english: "Accessibility",
        flag: "accessibility",
        group: 1,
    },
    Page {
        id: PageId::Drivers,
        english: "Drivers",
        flag: "drivers",
        group: 1,
    },
    Page {
        id: PageId::Startup,
        english: "Startup Apps",
        flag: "startup",
        group: 1,
    },
    Page {
        id: PageId::Storage,
        english: "Storage",
        flag: "storage",
        group: 1,
    },
    Page {
        id: PageId::Network,
        english: "Network",
        flag: "network",
        group: 2,
    },
    Page {
        id: PageId::Bluetooth,
        english: "Bluetooth",
        flag: "bluetooth",
        group: 2,
    },
    Page {
        id: PageId::Printers,
        english: "Printers",
        flag: "printers",
        group: 2,
    },
    Page {
        id: PageId::Permissions,
        english: "Permissions",
        flag: "permissions",
        group: 3,
    },
    Page {
        id: PageId::Defaults,
        english: "Defaults",
        flag: "defaults",
        group: 3,
    },
    Page {
        id: PageId::About,
        english: "About",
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
    fn accessibility_follows_language_in_the_system_group() {
        let system: Vec<PageId> = PAGES
            .iter()
            .filter(|page| page.group == 1)
            .map(|page| page.id)
            .collect();
        assert_eq!(
            system,
            vec![
                PageId::Accounts,
                PageId::Display,
                PageId::Pointer,
                PageId::Keyboard,
                PageId::Sound,
                PageId::Power,
                PageId::Updates,
                PageId::Language,
                PageId::InputMethod,
                PageId::Accessibility,
                PageId::Drivers,
                PageId::Startup,
                PageId::Storage,
            ]
        );
        let index = PAGES
            .iter()
            .position(|page| page.id == PageId::Language)
            .expect("language page");
        assert_eq!(index, 10, "Language is the eleventh page");
        assert_eq!(PAGES[index - 1].id, PageId::Updates);
        assert_eq!(PAGES[index + 1].id, PageId::InputMethod);
    }

    #[test]
    fn a_page_matches_its_english_name_and_flag() {
        let network = PAGES
            .iter()
            .find(|page| page.id == PageId::Network)
            .expect("network page");
        assert!(network.matches("network"));
        assert!(!network.matches("bluetooth"));
    }
}
