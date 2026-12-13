//! The Settings window's pages, shared with the launcher's global search.
//!
//! Two processes need these strings: `aurora-settings` paints its nav from the
//! table and uses `keywords` for its own filter, while `aurora-shell` turns a
//! query like "wifi" into `aurora-settings --network`. Keeping the table here
//! means a search result and the page it opens cannot drift apart. The shell
//! does not link the settings binary (it is a separate process and would drag
//! in its D-Bus clients), so the alternative was a second copy of 14 labels.

/// A page's stable identity, independent of its display label.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum PageId {
    Appearance,
    Wallpaper,
    Lock,
    Accounts,
    Display,
    Pointer,
    Sound,
    Power,
    Updates,
    Network,
    Bluetooth,
    Permissions,
    Defaults,
    About,
    Language,
    Accessibility,
    Drivers,
    Startup,
    Storage,
    Printers,
}

/// One page of the Settings window.
pub struct Page {
    pub id: PageId,
    /// The design's Chinese label.
    pub label: &'static str,
    /// The English name the search also matches, so "wifi" finds 网络.
    pub english: &'static str,
    /// The settings binary's flag without the leading `--`.
    ///
    /// Every page has one; the shell uses it to open a search result directly
    /// on that page instead of the default Appearance page.
    pub flag: &'static str,
    /// Which of [`GROUPS`] this page belongs to.
    pub group: usize,
    /// Words a page answers to beyond its own name.
    pub keywords: &'static [&'static str],
}

impl Page {
    /// Whether a lower-cased query matches this page's label, English name,
    /// keywords, or its label and group in the current interface language.
    ///
    /// The Chinese label and English name alone made the Settings search
    /// unusable after switching to German or Japanese: typing the page name
    /// you can see on screen found nothing.
    pub fn matches(&self, needle: &str) -> bool {
        self.label.to_lowercase().contains(needle)
            || self.english.to_lowercase().contains(needle)
            || crate::i18n::page_label(self.id)
                .to_lowercase()
                .contains(needle)
            || crate::i18n::group_label(self.group)
                .to_lowercase()
                .contains(needle)
            || self
                .keywords
                .iter()
                .any(|word| word.to_lowercase().contains(needle))
    }
}

/// The five nav groups, in the design's order.
pub const GROUPS: [&str; 5] = ["个性化", "系统", "连接", "安全", "关于"];

/// Every page, in nav order.
pub const PAGES: [Page; 20] = [
    Page {
        id: PageId::Appearance,
        label: "外观",
        english: "Appearance",
        flag: "appearance",
        group: 0,
        keywords: &[
            "主题",
            "深色",
            "浅色",
            "强调色",
            "动效",
            "theme",
            "dark",
            "accent",
        ],
    },
    Page {
        id: PageId::Wallpaper,
        label: "壁纸",
        english: "Wallpaper",
        flag: "wallpaper",
        group: 0,
        keywords: &["背景", "background"],
    },
    Page {
        id: PageId::Lock,
        label: "锁屏",
        english: "Lock",
        flag: "lock",
        group: 0,
        keywords: &["解锁", "密码", "unlock", "password"],
    },
    Page {
        id: PageId::Accounts,
        label: "账户",
        english: "Accounts",
        flag: "accounts",
        group: 1,
        keywords: &[
            "用户",
            "密码",
            "管理员",
            "user",
            "password",
            "login",
            "administrator",
        ],
    },
    Page {
        id: PageId::Display,
        label: "显示",
        english: "Display",
        flag: "display",
        group: 1,
        keywords: &["分辨率", "缩放", "scale", "resolution"],
    },
    Page {
        id: PageId::Pointer,
        label: "指针",
        english: "Pointer",
        flag: "pointer",
        group: 1,
        keywords: &["鼠标", "触控板", "mouse", "touchpad", "speed"],
    },
    Page {
        id: PageId::Sound,
        label: "声音",
        english: "Sound",
        flag: "sound",
        group: 1,
        keywords: &["音量", "输出", "audio", "volume", "output"],
    },
    Page {
        id: PageId::Power,
        label: "电源",
        english: "Power",
        flag: "power",
        group: 1,
        keywords: &["休眠", "睡眠", "suspend", "sleep", "battery"],
    },
    Page {
        id: PageId::Updates,
        label: "更新",
        english: "Updates",
        flag: "updates",
        group: 1,
        keywords: &["升级", "系统", "upgrade", "system"],
    },
    Page {
        id: PageId::Language,
        label: "语言",
        english: "Language",
        flag: "language",
        group: 1,
        keywords: &["语言", "区域", "locale", "language", "中文", "英文"],
    },
    Page {
        id: PageId::Accessibility,
        label: "无障碍",
        english: "Accessibility",
        flag: "accessibility",
        group: 1,
        keywords: &[
            "高对比度",
            "文字大小",
            "大字号",
            "键盘",
            "contrast",
            "text size",
            "keyboard",
        ],
    },
    Page {
        id: PageId::Drivers,
        label: "驱动",
        english: "Drivers",
        flag: "drivers",
        group: 1,
        keywords: &["显卡", "gpu", "nvidia", "amd", "intel"],
    },
    Page {
        id: PageId::Startup,
        label: "开机启动项",
        english: "Startup Apps",
        flag: "startup",
        group: 1,
        keywords: &["自启动", "开机", "autostart", "login"],
    },
    Page {
        id: PageId::Storage,
        label: "存储空间",
        english: "Storage",
        flag: "storage",
        group: 1,
        keywords: &["磁盘", "disk", "capacity", "mount"],
    },
    Page {
        id: PageId::Network,
        label: "网络",
        english: "Network",
        flag: "network",
        group: 2,
        keywords: &["wifi", "wi-fi", "无线", "internet"],
    },
    Page {
        id: PageId::Bluetooth,
        label: "蓝牙",
        english: "Bluetooth",
        flag: "bluetooth",
        group: 2,
        keywords: &["蓝牙设备", "耳机", "headset", "pair"],
    },
    Page {
        id: PageId::Printers,
        label: "打印机",
        english: "Printers",
        flag: "printers",
        group: 2,
        keywords: &["打印", "ipp", "cups"],
    },
    Page {
        id: PageId::Permissions,
        label: "权限",
        english: "Permissions",
        flag: "permissions",
        group: 3,
        keywords: &["沙箱", "安全", "sandbox", "security"],
    },
    Page {
        id: PageId::Defaults,
        label: "默认应用",
        english: "Defaults",
        flag: "defaults",
        group: 3,
        keywords: &["打开方式", "文件", "open with", "file"],
    },
    Page {
        id: PageId::About,
        label: "关于",
        english: "About",
        flag: "about",
        group: 4,
        keywords: &["版本", "信息", "version", "info"],
    },
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_page_has_a_unique_identity_flag_and_label() {
        let mut ids = Vec::new();
        let mut flags = Vec::new();
        let mut labels = Vec::new();
        for page in PAGES {
            assert!(!ids.contains(&page.id), "duplicate id {:?}", page.id);
            ids.push(page.id);
            assert!(!page.flag.is_empty(), "{} has no CLI flag", page.label);
            assert!(!flags.contains(&page.flag), "duplicate flag {}", page.flag);
            flags.push(page.flag);
            assert!(!labels.contains(&page.label), "duplicate {}", page.label);
            labels.push(page.label);
            assert!(page.group < GROUPS.len(), "{} has no group", page.label);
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
                PageId::Sound,
                PageId::Power,
                PageId::Updates,
                PageId::Language,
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
        assert_eq!(index, 9, "语言 is the tenth page");
        assert_eq!(PAGES[index - 1].id, PageId::Updates);
        assert_eq!(PAGES[index + 1].id, PageId::Accessibility);
    }

    #[test]
    fn a_page_matches_its_label_in_each_interface_language() {
        let _guard = crate::i18n::TEST_LOCK
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let appearance = PAGES
            .iter()
            .find(|page| page.id == PageId::Appearance)
            .expect("appearance page");
        let language = PAGES
            .iter()
            .find(|page| page.id == PageId::Language)
            .expect("language page");
        crate::i18n::set_language(crate::i18n::Language::De);
        assert!(appearance.matches("darstellung"));
        assert!(language.matches("sprache"));
        crate::i18n::set_language(crate::i18n::Language::Ja);
        assert!(appearance.matches("外観"));
        assert!(language.matches("言語"));
        crate::i18n::set_language(crate::i18n::Language::Fr);
        assert!(appearance.matches("apparence"));
        crate::i18n::set_language(crate::i18n::Language::ZhCn);
    }

    #[test]
    fn a_page_matches_its_label_english_name_and_keywords() {
        let network = PAGES
            .iter()
            .find(|page| page.id == PageId::Network)
            .expect("network page");
        assert!(network.matches("网络"));
        assert!(network.matches("network"));
        assert!(network.matches("wifi"));
        assert!(!network.matches("bluetooth"));
    }
}
