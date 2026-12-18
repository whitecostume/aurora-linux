//! Interface languages and the shared string catalogue.
//!
//! The desktop is Chinese-first but not Chinese-only: the user picks a
//! language in Settings and every first-party surface follows the same
//! `settings.json` field. The catalogue is compiled in rather than read from
//! `.mo` files: there is no translation tooling in the image, and a missing key
//! must be a build/test failure rather than a runtime lookup.
//!
//! Migration is surface by surface. A string that has not been moved here yet
//! stays Chinese; it is never rendered as a key. The plan tracks the remaining
//! surfaces, and `scripts/test-i18n.sh` covers the first one.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::{Mutex, OnceLock};

use serde::{Deserialize, Serialize};

/// The interface language. The wire/file spelling is the BCP-47 tag.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Language {
    #[default]
    #[serde(rename = "zh-CN")]
    ZhCn,
    #[serde(rename = "en")]
    En,
    #[serde(rename = "ja")]
    Ja,
    #[serde(rename = "it")]
    It,
    #[serde(rename = "de")]
    De,
    #[serde(rename = "fr")]
    Fr,
    #[serde(rename = "es")]
    Es,
    #[serde(rename = "ru")]
    Ru,
    #[serde(rename = "pt-BR")]
    PtBr,
}

impl Language {
    /// Every language the picker offers, in its display order.
    pub const ALL: [Language; 9] = [
        Self::ZhCn,
        Self::En,
        Self::Ja,
        Self::It,
        Self::De,
        Self::Fr,
        Self::Es,
        Self::Ru,
        Self::PtBr,
    ];

    /// The language's own name, as a language picker shows it.
    pub fn label(self) -> &'static str {
        match self {
            Self::ZhCn => "简体中文",
            Self::En => "English",
            Self::Ja => "日本語",
            Self::It => "Italiano",
            Self::De => "Deutsch",
            Self::Fr => "Français",
            Self::Es => "Español",
            Self::Ru => "Русский",
            Self::PtBr => "Português (Brasil)",
        }
    }

    pub fn code(self) -> &'static str {
        match self {
            Self::ZhCn => "zh-CN",
            Self::En => "en",
            Self::Ja => "ja",
            Self::It => "it",
            Self::De => "de",
            Self::Fr => "fr",
            Self::Es => "es",
            Self::Ru => "ru",
            Self::PtBr => "pt-BR",
        }
    }

    /// The index in [`Self::ALL`], used by the settings picker and the atomic.
    pub fn index(self) -> usize {
        Self::ALL
            .iter()
            .position(|candidate| *candidate == self)
            .unwrap_or(0)
    }

    /// The language for a BCP-47 tag or a locale (`zh_CN.UTF-8`).
    ///
    /// Regional variants share the interface language; an unknown locale
    /// falls back to English so a non-Chinese user is not dropped into a
    /// language they may not read.
    pub fn from_locale(locale: &str) -> Self {
        let locale = locale.to_lowercase();
        if locale.starts_with("zh") {
            Self::ZhCn
        } else if locale.starts_with("ja") {
            Self::Ja
        } else if locale.starts_with("it") {
            Self::It
        } else if locale.starts_with("de") {
            Self::De
        } else if locale.starts_with("fr") {
            Self::Fr
        } else if locale.starts_with("es") {
            Self::Es
        } else if locale.starts_with("ru") {
            Self::Ru
        } else if locale.starts_with("pt") {
            Self::PtBr
        } else {
            Self::En
        }
    }
}

/// Every translated string the current migration covers.
///
/// Variants are grouped by surface; the `Page*` variants mirror
/// [`crate::pages::PageId`], so a new settings page has to add both or the
/// catalogue test fails.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum TextKey {
    GroupPersonal,
    GroupSystem,
    GroupConnection,
    GroupSecurity,
    GroupAbout,

    PageAppearanceLabel,
    PageWallpaperLabel,
    PageLockLabel,
    PageDisplayLabel,
    PagePointerLabel,
    PageSoundLabel,
    PagePowerLabel,
    PageUpdatesLabel,
    PageNetworkLabel,
    PageBluetoothLabel,
    PagePermissionsLabel,
    PageDefaultsLabel,
    PageAboutLabel,
    PageLanguageLabel,

    PageAppearanceTitle,
    PageAppearanceSubtitle,
    PageWallpaperTitle,
    PageWallpaperSubtitle,
    PageLockTitle,
    PageLockSubtitle,
    PageDisplayTitle,
    PageDisplaySubtitle,
    PagePointerTitle,
    PagePointerSubtitle,
    PageSoundTitle,
    PageSoundSubtitle,
    PagePowerTitle,
    PagePowerSubtitle,
    PageUpdatesTitle,
    PageUpdatesSubtitle,
    PageNetworkTitle,
    PageNetworkSubtitle,
    PageBluetoothTitle,
    PageBluetoothSubtitle,
    PagePermissionsTitle,
    PagePermissionsSubtitle,
    PageDefaultsTitle,
    PageDefaultsSubtitle,
    PageAboutTitle,
    PageAboutSubtitle,
    PageLanguageTitle,
    PageLanguageSubtitle,

    LanguageCardTitle,
    LanguageCardDetail,
    LanguageNote,
    LanguageRestartNote,
    SettingsTitle,
    NavSearch,
    NavNoMatches,

    // Shell: launcher and shared chips.
    ImeUnavailable,
    CategoryAll,
    CategoryFrequent,
    CategoryProductivity,
    CategoryCreative,
    CategorySystem,
    SourceApps,
    SourceSettings,
    SourceFiles,
    Today,
    On,
    Off,
    NotConnected,
    Brightness,
    Volume,
    Muted,
    WifiOffline,
    Connected,
    Fullscreen,
    ExitFullscreen,
    DockSettings,
    DockTrash,
    DockLauncher,
    AppMenuOpen,
    AppMenuForceClose,
    AppMenuRemove,
    AppMenuDevelop,
    AppMenuPin,
    AppMenuUnpin,
    LauncherTitle,
    LauncherSearch,
    LauncherRecent,
    LauncherRecentNote,
    LauncherAllApps,
    LauncherAppCount,
    LauncherHintGrid,
    LauncherHintSearch,
    LauncherMoreResults,
    LauncherSources,
    LauncherNatural,
    LauncherClose,
    LauncherAskAi,
    LauncherAskAiQuery,
    LauncherAiPreview,

    // Shell: clipboard.
    ClipboardTitle,
    ClipboardNote,
    ClipboardClear,
    ClipboardEmpty,
    ClipboardPrivacy,
    ClipboardCopying,
    ClipboardCopyFailed,
    ClipboardUnavailable,
    ClipboardCopied,
    SwitcherTitle,
    SwitcherRelease,
    SwitcherCancel,
    ClipboardEnable,
    ClipboardDisable,
    ClipboardOff,
    ClipImage,
    ClipText,
    ClipLink,
    ClipCommand,
    ClipPath,

    // Shell: calendar.
    CalendarOpen,

    // Shell: drawer chrome.
    DrawerTitle,
    DrawerSubtitle,
    DrawerNotifications,
    DrawerQuick,
    DrawerConnections,
    DrawerStable,
    NoBluetoothDevice,

    // Shell: AI pane.
    AiGreeting,
    AiQuestion,
    AiPlaceholder,
    AiPreviewNote,
    AiErrorHeading,
    AiRunning,
    AiStepsDone,
    AiRecent,
    AiEmpty,
    AiContext,
    AiDesktop,
    AiNoFocusedWindow,
    AiShowHistory,
    AiHideHistory,
    /// The progress card's "已移动 N / M 个文件" count for file plans.
    AiMoveCount,
    /// The current action line, "正在移动 <file>".
    AiMoving,
    /// The current action line for a rename, "正在重命名 <file>".
    AiRenaming,
    /// The progress card's rollback button (design: 撤销).
    AiUndo,
    /// The progress card's dismiss-and-keep-running button (design: 后台运行).
    AiRunBackground,
    /// The permission modal's footer for plans that move or rename real files.
    AiModalScopeFiles,
    /// The toast after a completed plan was reversed.
    AiUndoCompleted,
    AiSuggestionArchive,
    AiSuggestionDisplay,
    AiSuggestionScreenshot,
    AiSuggestionSummarize,
    AiSuggestionDuplicates,
    AiSuggestionOrganize,

    // Shell: notification pane.
    NotificationsDnd,
    NotificationsDndDetail,
    NotificationsSettings,
    NotificationsClearAll,
    NotificationsEmpty,
    NotificationsEmptyDetail,
    NotificationsCount,
    NotificationsEarlier,
    NotificationsUnread,
    NotificationsMarkRead,

    // Shell: quick settings.
    QuickBluetooth,
    QuickDnd,
    QuickMediaEmpty,
    QuickDark,
    QuickCast,
    QuickPowerSaving,
    QuickAllSettings,
    QuickLock,

    // Shell: AI service errors and the approval modal.
    AiServiceUnavailable,
    AiHistoryReadFailed,
    AiNotRunning,
    AiPlanFailed,
    AiDisconnected,
    AiApprovalFailed,
    AiExecFailed,
    AiPreparing,
    AiCompleted,
    AiExecuting,
    AiModalTitle,
    AiModalSubtitle,
    AiModalScope,
    AiAllow,
    AiCancel,

    // Lock screen.
    Locked,
    LockLocalAccount,
    LockSwitchUser,
    LockBack,
    LockAccounts,
    LockSwitching,
    LockSigningIn,
    LockLoginFailed,
    LockSwitchFailed,
    LockNoAccounts,
    LockPasswordPrompt,
    LockEnterToUnlock,
    LockCapsOn,
    LockNoMedia,
    LockNoPlayer,
    LockNotificationsAfterUnlock,
    LockWrongPassword,

    // AI service planner, executor and history text.
    AiKeyDark,
    AiKeyReduceMotion,
    AiKeyReduceTransparency,
    AiEmptyPrompt,
    AiExpired,
    AiPromptTooLong,
    AiNoSuchApp,
    AiNoSearchDirs,
    AiUnsupported,
    AiTurnOn,
    AiTurnOff,
    AiScopeWriteSettings,
    AiOpenSummary,
    AiLaunchStep,
    AiScopeLaunch,
    AiSearchSummary,
    AiSearchStep,
    AiScopeReadOnly,
    AiPlanGone,
    AiPlanRunning,
    AiPlanVerifyFailed,
    AiPlanFinished,
    AiToggleOnDetail,
    AiToggleOffDetail,
    AiLaunched,
    AiNoFilesFound,
    AiFilesFound,
    AiActionNotWired,
    AiRequestTooLong,
    AiParseFailed,
    AiAuditFailed,
    AiAppGone,
    AiListSeparator,
    AiListMore,
    AiArchiveFolder,
    AiTidySummary,
    AiTidyScanStep,
    AiTidyArchiveStep,
    AiTidySkipStep,
    AiTidyAuditStep,
    AiTidyNothing,
    AiTidyDetail,
    AiScopeWriteFiles,
    AiScopeDisplay,
    AiMoveProgress,
    AiNoSuchFile,
    AiPathOutside,
    AiMoveSummary,
    AiMoveStep,
    AiRenameSummary,
    AiRenameStep,
    AiRenameInvalid,
    AiRenameExists,
    AiRenamedDetail,
    AiMoveFailed,
    AiScreenshotSummary,
    AiScreenshotStep,
    AiScreenshotDetail,
    AiScreenshotAnnotateNote,
    AiScreenshotMissing,
    AiScreenshotFailed,
    AiDisplayOne,
    AiDisplayDetail,
    AiDisplayFailed,
    AiUndoHint,
    AiUndoUnavailable,
    AiUndoPartial,
    AiRollbackFailed,
    AiCancelRestored,
    AiControlUnavailable,
    AiControlRejected,
    AiCancelRequested,
    AiUndoRestored,
}

/// Every key, for the catalogue-coverage test.
pub const ALL_KEYS: &[TextKey] = &[
    TextKey::GroupPersonal,
    TextKey::GroupSystem,
    TextKey::GroupConnection,
    TextKey::GroupSecurity,
    TextKey::GroupAbout,
    TextKey::PageAppearanceLabel,
    TextKey::PageWallpaperLabel,
    TextKey::PageLockLabel,
    TextKey::PageDisplayLabel,
    TextKey::PagePointerLabel,
    TextKey::PageSoundLabel,
    TextKey::PagePowerLabel,
    TextKey::PageUpdatesLabel,
    TextKey::PageNetworkLabel,
    TextKey::PageBluetoothLabel,
    TextKey::PagePermissionsLabel,
    TextKey::PageDefaultsLabel,
    TextKey::PageAboutLabel,
    TextKey::PageLanguageLabel,
    TextKey::PageAppearanceTitle,
    TextKey::PageAppearanceSubtitle,
    TextKey::PageWallpaperTitle,
    TextKey::PageWallpaperSubtitle,
    TextKey::PageLockTitle,
    TextKey::PageLockSubtitle,
    TextKey::PageDisplayTitle,
    TextKey::PageDisplaySubtitle,
    TextKey::PagePointerTitle,
    TextKey::PagePointerSubtitle,
    TextKey::PageSoundTitle,
    TextKey::PageSoundSubtitle,
    TextKey::PagePowerTitle,
    TextKey::PagePowerSubtitle,
    TextKey::PageUpdatesTitle,
    TextKey::PageUpdatesSubtitle,
    TextKey::PageNetworkTitle,
    TextKey::PageNetworkSubtitle,
    TextKey::PageBluetoothTitle,
    TextKey::PageBluetoothSubtitle,
    TextKey::PagePermissionsTitle,
    TextKey::PagePermissionsSubtitle,
    TextKey::PageDefaultsTitle,
    TextKey::PageDefaultsSubtitle,
    TextKey::PageAboutTitle,
    TextKey::PageAboutSubtitle,
    TextKey::PageLanguageTitle,
    TextKey::PageLanguageSubtitle,
    TextKey::LanguageCardTitle,
    TextKey::LanguageCardDetail,
    TextKey::LanguageNote,
    TextKey::LanguageRestartNote,
    TextKey::SettingsTitle,
    TextKey::NavSearch,
    TextKey::NavNoMatches,
    TextKey::ImeUnavailable,
    TextKey::CategoryAll,
    TextKey::CategoryFrequent,
    TextKey::CategoryProductivity,
    TextKey::CategoryCreative,
    TextKey::CategorySystem,
    TextKey::SourceApps,
    TextKey::SourceSettings,
    TextKey::SourceFiles,
    TextKey::Today,
    TextKey::On,
    TextKey::Off,
    TextKey::NotConnected,
    TextKey::Brightness,
    TextKey::Volume,
    TextKey::Muted,
    TextKey::WifiOffline,
    TextKey::Connected,
    TextKey::Fullscreen,
    TextKey::ExitFullscreen,
    TextKey::DockSettings,
    TextKey::DockTrash,
    TextKey::DockLauncher,
    TextKey::AppMenuOpen,
    TextKey::AppMenuForceClose,
    TextKey::AppMenuRemove,
    TextKey::AppMenuDevelop,
    TextKey::AppMenuPin,
    TextKey::AppMenuUnpin,
    TextKey::LauncherTitle,
    TextKey::LauncherSearch,
    TextKey::LauncherRecent,
    TextKey::LauncherRecentNote,
    TextKey::LauncherAllApps,
    TextKey::LauncherAppCount,
    TextKey::LauncherHintGrid,
    TextKey::LauncherHintSearch,
    TextKey::LauncherMoreResults,
    TextKey::LauncherSources,
    TextKey::LauncherNatural,
    TextKey::LauncherClose,
    TextKey::LauncherAskAi,
    TextKey::LauncherAskAiQuery,
    TextKey::LauncherAiPreview,
    TextKey::ClipboardTitle,
    TextKey::ClipboardNote,
    TextKey::ClipboardClear,
    TextKey::ClipboardEmpty,
    TextKey::ClipboardPrivacy,
    TextKey::ClipboardCopying,
    TextKey::ClipboardCopyFailed,
    TextKey::ClipboardUnavailable,
    TextKey::ClipboardCopied,
    TextKey::SwitcherTitle,
    TextKey::SwitcherRelease,
    TextKey::SwitcherCancel,
    TextKey::ClipboardEnable,
    TextKey::ClipboardDisable,
    TextKey::ClipboardOff,
    TextKey::ClipImage,
    TextKey::ClipText,
    TextKey::ClipLink,
    TextKey::ClipCommand,
    TextKey::ClipPath,
    TextKey::CalendarOpen,
    TextKey::DrawerTitle,
    TextKey::DrawerSubtitle,
    TextKey::DrawerNotifications,
    TextKey::DrawerQuick,
    TextKey::DrawerConnections,
    TextKey::DrawerStable,
    TextKey::NoBluetoothDevice,
    TextKey::AiGreeting,
    TextKey::AiQuestion,
    TextKey::AiPlaceholder,
    TextKey::AiPreviewNote,
    TextKey::AiErrorHeading,
    TextKey::AiRunning,
    TextKey::AiStepsDone,
    TextKey::AiRecent,
    TextKey::AiEmpty,
    TextKey::AiContext,
    TextKey::AiDesktop,
    TextKey::AiNoFocusedWindow,
    TextKey::AiShowHistory,
    TextKey::AiHideHistory,
    TextKey::AiMoveCount,
    TextKey::AiMoving,
    TextKey::AiRenaming,
    TextKey::AiUndo,
    TextKey::AiRunBackground,
    TextKey::AiModalScopeFiles,
    TextKey::AiUndoCompleted,
    TextKey::AiSuggestionArchive,
    TextKey::AiSuggestionDisplay,
    TextKey::AiSuggestionScreenshot,
    TextKey::AiSuggestionSummarize,
    TextKey::AiSuggestionDuplicates,
    TextKey::AiSuggestionOrganize,
    TextKey::NotificationsDnd,
    TextKey::NotificationsDndDetail,
    TextKey::NotificationsSettings,
    TextKey::NotificationsClearAll,
    TextKey::NotificationsEmpty,
    TextKey::NotificationsEmptyDetail,
    TextKey::NotificationsCount,
    TextKey::NotificationsEarlier,
    TextKey::NotificationsUnread,
    TextKey::NotificationsMarkRead,
    TextKey::QuickBluetooth,
    TextKey::QuickDnd,
    TextKey::QuickMediaEmpty,
    TextKey::QuickDark,
    TextKey::QuickCast,
    TextKey::QuickPowerSaving,
    TextKey::QuickAllSettings,
    TextKey::QuickLock,
    TextKey::AiServiceUnavailable,
    TextKey::AiHistoryReadFailed,
    TextKey::AiNotRunning,
    TextKey::AiPlanFailed,
    TextKey::AiDisconnected,
    TextKey::AiApprovalFailed,
    TextKey::AiExecFailed,
    TextKey::AiPreparing,
    TextKey::AiCompleted,
    TextKey::AiExecuting,
    TextKey::AiModalTitle,
    TextKey::AiModalSubtitle,
    TextKey::AiModalScope,
    TextKey::AiAllow,
    TextKey::AiCancel,
    TextKey::Locked,
    TextKey::LockLocalAccount,
    TextKey::LockSwitchUser,
    TextKey::LockBack,
    TextKey::LockAccounts,
    TextKey::LockSwitching,
    TextKey::LockSigningIn,
    TextKey::LockLoginFailed,
    TextKey::LockSwitchFailed,
    TextKey::LockNoAccounts,
    TextKey::LockPasswordPrompt,
    TextKey::LockEnterToUnlock,
    TextKey::LockCapsOn,
    TextKey::LockNoMedia,
    TextKey::LockNoPlayer,
    TextKey::LockNotificationsAfterUnlock,
    TextKey::LockWrongPassword,
    TextKey::AiKeyDark,
    TextKey::AiKeyReduceMotion,
    TextKey::AiKeyReduceTransparency,
    TextKey::AiEmptyPrompt,
    TextKey::AiExpired,
    TextKey::AiPromptTooLong,
    TextKey::AiNoSuchApp,
    TextKey::AiNoSearchDirs,
    TextKey::AiUnsupported,
    TextKey::AiTurnOn,
    TextKey::AiTurnOff,
    TextKey::AiScopeWriteSettings,
    TextKey::AiOpenSummary,
    TextKey::AiLaunchStep,
    TextKey::AiScopeLaunch,
    TextKey::AiSearchSummary,
    TextKey::AiSearchStep,
    TextKey::AiScopeReadOnly,
    TextKey::AiPlanGone,
    TextKey::AiPlanRunning,
    TextKey::AiPlanVerifyFailed,
    TextKey::AiPlanFinished,
    TextKey::AiToggleOnDetail,
    TextKey::AiToggleOffDetail,
    TextKey::AiLaunched,
    TextKey::AiNoFilesFound,
    TextKey::AiFilesFound,
    TextKey::AiActionNotWired,
    TextKey::AiRequestTooLong,
    TextKey::AiParseFailed,
    TextKey::AiAuditFailed,
    TextKey::AiAppGone,
    TextKey::AiListSeparator,
    TextKey::AiListMore,
    TextKey::AiArchiveFolder,
    TextKey::AiTidySummary,
    TextKey::AiTidyScanStep,
    TextKey::AiTidyArchiveStep,
    TextKey::AiTidySkipStep,
    TextKey::AiTidyAuditStep,
    TextKey::AiTidyNothing,
    TextKey::AiTidyDetail,
    TextKey::AiScopeWriteFiles,
    TextKey::AiScopeDisplay,
    TextKey::AiMoveProgress,
    TextKey::AiNoSuchFile,
    TextKey::AiPathOutside,
    TextKey::AiMoveSummary,
    TextKey::AiMoveStep,
    TextKey::AiRenameSummary,
    TextKey::AiRenameStep,
    TextKey::AiRenameInvalid,
    TextKey::AiRenameExists,
    TextKey::AiRenamedDetail,
    TextKey::AiMoveFailed,
    TextKey::AiScreenshotSummary,
    TextKey::AiScreenshotStep,
    TextKey::AiScreenshotDetail,
    TextKey::AiScreenshotAnnotateNote,
    TextKey::AiScreenshotMissing,
    TextKey::AiScreenshotFailed,
    TextKey::AiDisplayOne,
    TextKey::AiDisplayDetail,
    TextKey::AiDisplayFailed,
    TextKey::AiUndoHint,
    TextKey::AiUndoUnavailable,
    TextKey::AiUndoPartial,
    TextKey::AiRollbackFailed,
    TextKey::AiCancelRestored,
    TextKey::AiControlUnavailable,
    TextKey::AiControlRejected,
    TextKey::AiCancelRequested,
    TextKey::AiUndoRestored,
];

/// The Chinese and English pair for `key`.
///
/// Both arms are exhaustive: adding a key without both languages is a compile
/// error, which is stronger than the runtime coverage test.
pub fn pair(key: TextKey) -> (&'static str, &'static str) {
    match key {
        TextKey::GroupPersonal => ("个性化", "PERSONAL"),
        TextKey::GroupSystem => ("系统", "SYSTEM"),
        TextKey::GroupConnection => ("连接", "CONNECTIVITY"),
        TextKey::GroupSecurity => ("安全", "SECURITY"),
        TextKey::GroupAbout => ("关于", "ABOUT"),

        TextKey::PageAppearanceLabel => ("外观", "Appearance"),
        TextKey::PageWallpaperLabel => ("壁纸", "Wallpaper"),
        TextKey::PageLockLabel => ("锁屏", "Lock Screen"),
        TextKey::PageDisplayLabel => ("显示", "Display"),
        TextKey::PagePointerLabel => ("指针", "Pointer"),
        TextKey::PageSoundLabel => ("声音", "Sound"),
        TextKey::PagePowerLabel => ("电源", "Power"),
        TextKey::PageUpdatesLabel => ("更新", "Updates"),
        TextKey::PageNetworkLabel => ("网络", "Network"),
        TextKey::PageBluetoothLabel => ("蓝牙", "Bluetooth"),
        TextKey::PagePermissionsLabel => ("权限", "Permissions"),
        TextKey::PageDefaultsLabel => ("默认应用", "Default Apps"),
        TextKey::PageAboutLabel => ("关于", "About"),
        TextKey::PageLanguageLabel => ("语言", "Language"),

        TextKey::PageAppearanceTitle => ("外观", "Appearance"),
        TextKey::PageAppearanceSubtitle => (
            "主题、强调色、动效与透明度偏好。",
            "Theme, accent colour, motion and transparency.",
        ),
        TextKey::PageWallpaperTitle => ("壁纸", "Wallpaper"),
        TextKey::PageWallpaperSubtitle => (
            "桌面与锁屏的背景；建议跟随主题。",
            "Desktop and lock backgrounds; following the theme is recommended.",
        ),
        TextKey::PageLockTitle => ("锁屏", "Lock Screen"),
        TextKey::PageLockSubtitle => (
            "锁定后的媒体、通知与解锁行为。",
            "Media, notifications and unlocking after the session locks.",
        ),
        TextKey::PageDisplayTitle => ("显示", "Display"),
        TextKey::PageDisplaySubtitle => (
            "缩放立即生效；排列在启动时固定。",
            "Scale applies immediately; arrangement is fixed at startup.",
        ),
        TextKey::PagePointerTitle => ("指针", "Pointer"),
        TextKey::PagePointerSubtitle => (
            "鼠标与触控板速度，通过 libinput 即时生效。",
            "Mouse and touchpad speed, applied through libinput.",
        ),
        TextKey::PageSoundTitle => ("声音", "Sound"),
        TextKey::PageSoundSubtitle => (
            "音频设备与默认输出。",
            "Audio devices and the default output.",
        ),
        TextKey::PagePowerTitle => ("电源", "Power"),
        TextKey::PagePowerSubtitle => (
            "何时关闭屏幕、何时睡眠。Aurora 只睡眠，不休眠。",
            "When to blank the screen and sleep. Aurora sleeps, never hibernates.",
        ),
        TextKey::PageUpdatesTitle => ("更新", "Updates"),
        TextKey::PageUpdatesSubtitle => (
            "原子系统更新。镜像带签名，验证通过前不会暂存。",
            "Atomic system updates. Images are signed and staged only after verification.",
        ),
        TextKey::PageNetworkTitle => ("网络", "Network"),
        TextKey::PageNetworkSubtitle => (
            "来自 NetworkManager 的设备与 Wi-Fi。按应用的访问在权限页。",
            "Devices and Wi-Fi from NetworkManager. Per-app access is on Permissions.",
        ),
        TextKey::PageBluetoothTitle => ("蓝牙", "Bluetooth"),
        TextKey::PageBluetoothSubtitle => (
            "来自 BlueZ 的适配器和设备。配对后会记住设备。",
            "Adapters and devices from BlueZ; paired devices are remembered.",
        ),
        TextKey::PagePermissionsTitle => ("权限", "Permissions"),
        TextKey::PagePermissionsSubtitle => (
            "Aurora 如何区分信任层级与应用存储。",
            "How Aurora separates trust tiers and application storage.",
        ),
        TextKey::PageDefaultsTitle => ("默认应用", "Default Apps"),
        TextKey::PageDefaultsSubtitle => (
            "每类文件由哪个应用打开。选择写入 mimeapps.list。",
            "Which app opens each file type. Choices are written to mimeapps.list.",
        ),
        TextKey::PageAboutTitle => ("关于", "About"),
        TextKey::PageAboutSubtitle => ("版本与运行时信息。", "Version and runtime information."),
        TextKey::PageLanguageTitle => ("语言", "Language"),
        TextKey::PageLanguageSubtitle => (
            "界面文字与新建应用默认使用的语言。",
            "The language for interface text and newly started applications.",
        ),

        TextKey::LanguageCardTitle => ("系统语言", "System language"),
        TextKey::LanguageCardDetail => (
            "切换后立即生效；已运行的应用在下次启动时使用。",
            "Applies immediately here; running apps use it the next time they start.",
        ),
        TextKey::LanguageNote => (
            "不会改变终端里已运行程序的输出。",
            "This does not change output from programs already running in a terminal.",
        ),
        TextKey::LanguageRestartNote => (
            "桌面与锁屏在下一次绘制时更新。",
            "The desktop and lock screen update on their next paint.",
        ),
        TextKey::SettingsTitle => ("设置", "Settings"),
        TextKey::NavSearch => ("搜索设置", "Search settings"),
        TextKey::NavNoMatches => ("没有匹配的设置", "No matching settings"),

        TextKey::ImeUnavailable => (
            "输入法无响应，已切换为直接输入",
            "Input method not responding. Switched to direct input.",
        ),
        TextKey::CategoryAll => ("全部", "All"),
        TextKey::CategoryFrequent => ("常用", "Frequent"),
        TextKey::CategoryProductivity => ("效率", "Work"),
        TextKey::CategoryCreative => ("创作", "Creative"),
        TextKey::CategorySystem => ("系统", "System"),
        TextKey::SourceApps => ("应用", "Apps"),
        TextKey::SourceSettings => ("设置", "Settings"),
        TextKey::SourceFiles => ("文件", "Files"),
        TextKey::Today => ("今天", "Today"),
        TextKey::On => ("开启", "On"),
        TextKey::Off => ("关闭", "Off"),
        TextKey::NotConnected => ("未连接", "Not connected"),
        TextKey::Brightness => ("亮度", "Brightness"),
        TextKey::Volume => ("音量", "Volume"),
        TextKey::Muted => ("静音", "Muted"),
        TextKey::WifiOffline => ("离线 · 无网络连接", "Offline · no network"),
        TextKey::Connected => ("{} · 已连接", "{} · connected"),
        TextKey::Fullscreen => ("全屏", "Fullscreen"),
        TextKey::ExitFullscreen => ("退出全屏", "Exit fullscreen"),
        TextKey::DockSettings => ("设置", "Settings"),
        TextKey::DockTrash => ("回收站", "Trash"),
        TextKey::DockLauncher => ("启动器 · Ctrl K", "Launcher · Ctrl K"),
        TextKey::AppMenuOpen => ("打开", "Open"),
        TextKey::AppMenuForceClose => ("强制关闭", "Force Close"),
        TextKey::AppMenuRemove => ("卸载…", "Uninstall…"),
        TextKey::AppMenuDevelop => ("以开发模式打开", "Open in Developer Mode"),
        TextKey::AppMenuPin => ("固定到 Dock", "Pin to Dock"),
        TextKey::AppMenuUnpin => ("取消固定到 Dock", "Unpin from Dock"),
        TextKey::LauncherTitle => ("应用程序", "Applications"),
        TextKey::LauncherSearch => (
            "搜索应用、文件、设置，或向 Aurora AI 提问…",
            "Search apps, files, settings, or ask Aurora AI…",
        ),
        TextKey::LauncherRecent => ("最近使用", "Recent"),
        TextKey::LauncherRecentNote => ("最近 7 天", "Last 7 days"),
        TextKey::LauncherAllApps => ("全部应用", "All apps"),
        TextKey::LauncherAppCount => ("共 {} 个", "{} apps"),
        TextKey::LauncherHintGrid => (
            "↑↓ 选择 · Enter 打开 · 输入即搜索",
            "↑↓ select · Enter open · type to search",
        ),
        TextKey::LauncherHintSearch => (
            "↑↓ 选择 · Enter 打开 · Esc 关闭",
            "↑↓ select · Enter open · Esc close",
        ),
        TextKey::LauncherMoreResults => ("还有 {} 个结果", "{} more results"),
        TextKey::LauncherSources => ("应用 · 设置 · 文件", "Apps · Settings · Files"),
        TextKey::LauncherNatural => (
            "支持应用、文件、设置与自然语言",
            "Apps, files, settings and natural language",
        ),
        TextKey::LauncherClose => ("关闭", "Close"),
        TextKey::LauncherAskAi => ("向 Aurora AI 提问", "Ask Aurora AI"),
        TextKey::LauncherAskAiQuery => ("把「{}」交给 Aurora AI", "Ask Aurora AI about “{}”"),
        TextKey::LauncherAiPreview => (
            "AI 将先预览操作并请求确认",
            "AI previews every action before asking",
        ),
        TextKey::ClipboardTitle => ("剪贴板历史", "Clipboard history"),
        TextKey::ClipboardNote => ("保留最近 7 天 · 仅本机", "Last 7 days · this device only"),
        TextKey::ClipboardClear => ("清空", "Clear"),
        TextKey::ClipboardEmpty => ("剪贴板为空", "Clipboard is empty"),
        TextKey::ClipboardCopying => ("正在复制…", "Copying…"),
        TextKey::ClipboardCopyFailed => ("复制失败，请重试。", "Could not copy. Try again."),
        TextKey::ClipboardUnavailable => ("当前无法写入剪贴板。", "The clipboard is unavailable."),
        TextKey::ClipboardCopied => ("已复制", "Copied"),
        TextKey::SwitcherTitle => ("切换窗口", "Switch windows"),
        TextKey::SwitcherRelease => ("松开 Alt 切换", "Release Alt to switch"),
        TextKey::SwitcherCancel => ("取消", "Cancel"),
        TextKey::ClipboardEnable => ("启用历史", "Enable history"),
        TextKey::ClipboardDisable => ("关闭并清空", "Turn off & clear"),
        TextKey::ClipboardOff => (
            "剪贴板历史已关闭。启用后记录新的复制内容。",
            "Clipboard history is off. Enable it to save new copies.",
        ),
        TextKey::ClipImage => ("图片", "Image"),
        TextKey::ClipboardPrivacy => (
            "剪贴板内容不会上传到云端，AI 读取前会单独请求许可。",
            "Clips stay on this device; AI reading needs separate approval.",
        ),
        TextKey::ClipText => ("文本", "Text"),
        TextKey::ClipLink => ("链接", "Link"),
        TextKey::ClipCommand => ("命令", "Command"),
        TextKey::ClipPath => ("路径", "Path"),
        TextKey::CalendarOpen => ("打开日历 →", "Open calendar →"),
        TextKey::DrawerTitle => ("Aurora 智能中心", "Aurora Smart Centre"),
        TextKey::DrawerSubtitle => (
            "本地 + 云端 · 操作需确认",
            "Local + cloud · actions need approval",
        ),
        TextKey::DrawerNotifications => ("通知", "Notifications"),
        TextKey::DrawerQuick => ("快捷设置", "Quick settings"),
        TextKey::DrawerConnections => ("连接", "Connections"),
        TextKey::DrawerStable => ("稳定", "Stable"),
        TextKey::NoBluetoothDevice => ("未连接设备", "No device connected"),
        TextKey::AiGreeting => ("你好，aurora", "Hello, aurora"),
        TextKey::AiQuestion => ("需要我做什么？", "What should I do?"),
        TextKey::AiPlaceholder => (
            "描述任务，或按住空格说话",
            "Describe a task, or hold Space to talk",
        ),
        TextKey::AiPreviewNote => (
            "所有系统操作会先预览，经你同意后执行",
            "Every action is previewed and runs only after you agree",
        ),
        TextKey::AiErrorHeading => ("执行失败", "Execution failed"),
        TextKey::AiRunning => ("正在执行 · {}", "Running · {}"),
        TextKey::AiStepsDone => ("已完成 {} / {} 步 · {}", "{} of {} steps done · {}"),
        TextKey::AiRecent => ("最近由 AI 完成", "Recently completed by AI"),
        TextKey::AiEmpty => ("还没有由 AI 完成的操作", "No AI actions yet"),
        TextKey::AiContext => ("上下文", "Context"),
        TextKey::AiDesktop => ("桌面", "Desktop"),
        TextKey::AiNoFocusedWindow => ("当前没有聚焦窗口", "No focused window"),
        TextKey::AiShowHistory => ("查看完整对话记录", "Show full history"),
        TextKey::AiHideHistory => ("收起完整对话记录", "Hide full history"),
        TextKey::AiMoveCount => ("已移动 {} / {} 个文件", "Moved {} of {} files"),
        TextKey::AiMoving => ("正在移动 {}", "Moving {}"),
        TextKey::AiRenaming => ("正在重命名 {}", "Renaming {}"),
        TextKey::AiUndo => ("撤销", "Undo"),
        TextKey::AiRunBackground => ("后台运行", "Run in background"),
        TextKey::AiModalScopeFiles => (
            "只会在你批准的文件夹内移动/重命名这些项目；每一步都会写入审计日志。",
            "These items are only moved or renamed inside folders you approve; every step is written to the audit log.",
        ),
        TextKey::AiUndoCompleted => ("已撤销 · {}", "Undone · {}"),
        TextKey::AiSuggestionArchive => ("整理下载文件夹，按项目归档", "Tidy Downloads"),
        TextKey::AiSuggestionDisplay => ("连接第二块屏幕", "Second display"),
        TextKey::AiSuggestionScreenshot => ("截屏并标注重点", "Screenshot"),
        TextKey::AiSuggestionSummarize => ("总结这个文件夹的内容", "Summarize folder"),
        TextKey::AiSuggestionDuplicates => ("找出文稿中的重复文件", "Find duplicates"),
        TextKey::AiSuggestionOrganize => ("按类型整理文稿文件夹", "Organize by type"),
        TextKey::NotificationsDnd => ("勿扰模式", "Do Not Disturb"),
        TextKey::NotificationsDndDetail => (
            "静音通知，保留在通知中心",
            "Silence alerts, keep them in the centre",
        ),
        TextKey::NotificationsSettings => ("通知设置", "Notification settings"),
        TextKey::NotificationsClearAll => ("全部清除", "Clear all"),
        TextKey::NotificationsEmpty => ("没有通知", "No notifications"),
        TextKey::NotificationsEmptyDetail => {
            ("新通知会出现在这里。", "New notifications appear here.")
        }
        TextKey::NotificationsCount => ("{} 条", "{} items"),
        TextKey::NotificationsEarlier => ("更早", "Earlier"),
        TextKey::NotificationsUnread => ("{} 条未读", "{} unread"),
        TextKey::NotificationsMarkRead => ("全部标为已读", "Mark all read"),
        TextKey::QuickBluetooth => ("蓝牙", "Bluetooth"),
        TextKey::QuickDnd => ("勿扰", "Do Not Disturb"),
        TextKey::QuickMediaEmpty => ("无媒体播放", "No media playing"),
        TextKey::QuickDark => ("深色", "Dark"),
        TextKey::QuickCast => ("投屏", "Cast"),
        TextKey::QuickPowerSaving => ("节能", "Power saving"),
        TextKey::QuickAllSettings => ("全部设置", "All settings"),
        TextKey::QuickLock => ("锁定", "Lock"),
        TextKey::AiServiceUnavailable => ("AI 服务不可用", "AI service unavailable"),
        TextKey::AiHistoryReadFailed => ("无法读取 AI 历史", "Could not read AI history"),
        TextKey::AiNotRunning => ("AI 服务未运行", "The AI service is not running"),
        TextKey::AiPlanFailed => ("无法请求 AI 计划", "Could not request an AI plan"),
        TextKey::AiDisconnected => ("AI 服务已断开", "The AI service disconnected"),
        TextKey::AiApprovalFailed => ("无法打开权限确认", "Could not open the approval prompt"),
        TextKey::AiExecFailed => ("无法执行计划", "Could not execute the plan"),
        TextKey::AiPreparing => ("正在准备", "Preparing"),
        TextKey::AiCompleted => ("已完成 · {}", "Done · {}"),
        TextKey::AiExecuting => ("正在执行", "Running"),
        TextKey::AiModalTitle => ("Aurora AI 请求执行操作", "Aurora AI wants to run an action"),
        TextKey::AiModalSubtitle => (
            "需要你的确认 · 可随时取消",
            "Needs your approval · cancel any time",
        ),
        TextKey::AiModalScope => (
            "只会影响你的 App Space；每一步都会写入审计日志。",
            "Only affects your App Space; every step is written to the audit log.",
        ),
        TextKey::AiAllow => ("允许并执行", "Allow and run"),
        TextKey::AiCancel => ("取消", "Cancel"),

        TextKey::Locked => ("已锁定", "Locked"),
        TextKey::LockLocalAccount => ("本地账户 · 已锁定", "Local account · Locked"),
        TextKey::LockSwitchUser => ("切换用户", "Switch user"),
        TextKey::LockBack => ("返回锁屏", "Back to lock screen"),
        TextKey::LockAccounts => ("本地账户", "Local accounts"),
        TextKey::LockSwitching => ("正在切换用户…", "Switching user…"),
        TextKey::LockSigningIn => ("正在登录…", "Signing in…"),
        TextKey::LockLoginFailed => (
            "无法登录，请检查密码后重试",
            "Could not sign in. Check your password and try again.",
        ),
        TextKey::LockSwitchFailed => ("无法切换用户，请重试", "Could not switch users. Try again."),
        TextKey::LockNoAccounts => ("没有可用的本地账户", "No local accounts available"),
        TextKey::LockPasswordPrompt => ("输入密码", "Enter password"),
        TextKey::LockEnterToUnlock => ("按 Enter 解锁", "Press Enter to unlock"),
        TextKey::LockCapsOn => ("大写锁定已开启", "Caps Lock is on"),
        TextKey::LockNoMedia => ("无媒体播放", "No media playing"),
        TextKey::LockNoPlayer => ("没有正在播放的播放器", "No player is playing"),
        TextKey::LockNotificationsAfterUnlock => ("解锁后查看通知", "Notifications after unlock"),
        TextKey::LockWrongPassword => ("密码不正确", "Incorrect password"),

        TextKey::AiKeyDark => ("深色主题", "Dark theme"),
        TextKey::AiKeyReduceMotion => ("减少动效", "Reduce motion"),
        TextKey::AiKeyReduceTransparency => ("减少透明度", "Reduce transparency"),
        TextKey::AiEmptyPrompt => ("请先描述你想完成的事", "Describe what you want to do first"),
        TextKey::AiExpired => (
            "这个计划已经过期，请重新发起",
            "This plan has expired; start again",
        ),
        TextKey::AiPromptTooLong => (
            "描述太长了；请用一句话说明要完成的事",
            "That is too long; describe it in one sentence",
        ),
        TextKey::AiNoSuchApp => ("没有找到应用「{}」", "No app named “{}”"),
        TextKey::AiNoSearchDirs => (
            "没有可搜索的文档目录；请先在设置里创建桌面、文档或下载目录",
            "No searchable document folders; create Desktop, Documents or Downloads first",
        ),
        TextKey::AiUnsupported => (
            "本地助手目前可以打开应用、搜索文件、切换显示设置；还没有接入「{}」。",
            "The local assistant can open apps, search files and change display settings; “{}” is not wired yet.",
        ),
        TextKey::AiTurnOn => ("将「{}」开启", "Turn on {}"),
        TextKey::AiTurnOff => ("将「{}」关闭", "Turn off {}"),
        TextKey::AiScopeWriteSettings => ("写入设置", "Write settings"),
        TextKey::AiOpenSummary => ("打开 {}", "Open {}"),
        TextKey::AiLaunchStep => ("启动「{}」", "Launch {}"),
        TextKey::AiScopeLaunch => ("启动应用", "Launch app"),
        TextKey::AiSearchSummary => ("搜索「{}」", "Search for “{}”"),
        TextKey::AiSearchStep => ("读取与「{}」匹配的文件", "Read files matching “{}”"),
        TextKey::AiScopeReadOnly => ("只读", "Read-only"),
        TextKey::AiPlanGone => ("计划不存在或已经被清理", "The plan no longer exists"),
        TextKey::AiPlanRunning => (
            "这个计划已经在执行或已经结束",
            "This plan is already running or finished",
        ),
        TextKey::AiPlanVerifyFailed => (
            "计划校验失败，请重新发起",
            "Plan verification failed; start again",
        ),
        TextKey::AiPlanFinished => ("计划已经结束", "The plan has finished"),
        TextKey::AiToggleOnDetail => ("已开启「{}」", "Turned on {}"),
        TextKey::AiToggleOffDetail => ("已关闭「{}」", "Turned off {}"),
        TextKey::AiLaunched => ("已启动「{}」 pid={}", "Launched {} pid={}"),
        TextKey::AiNoFilesFound => ("没有找到与「{}」匹配的文件", "No files match “{}”"),
        TextKey::AiFilesFound => ("找到 {} 个文件：{}", "Found {} files: {}"),
        TextKey::AiActionNotWired => (
            "这个动作还没有接入本地执行器",
            "This action is not wired to the local executor yet",
        ),
        TextKey::AiRequestTooLong => ("请求太长", "Request too long"),
        TextKey::AiParseFailed => ("无法解析请求", "Could not parse the request"),
        TextKey::AiAuditFailed => ("无法写入审计日志", "Could not write the audit log"),
        TextKey::AiAppGone => (
            "应用「{}」已经不在注册表中",
            "The app “{}” is no longer in the registry",
        ),
        TextKey::AiListSeparator => ("、", ", "),
        TextKey::AiListMore => ("等", "…"),
        TextKey::AiArchiveFolder => ("项目", "Projects"),
        TextKey::AiTidySummary => ("整理下载文件夹", "Tidy Downloads"),
        TextKey::AiTidyScanStep => ("扫描 {} 中 {} 个文件", "Scan {} for {} files"),
        TextKey::AiTidyArchiveStep => ("按项目名归档到 {}", "Archive by project into {}"),
        TextKey::AiTidySkipStep => (
            "跳过未完成的下载（.part）",
            "Skip unfinished downloads (.part)",
        ),
        TextKey::AiTidyAuditStep => (
            "写入审计日志并生成撤销点",
            "Write the audit log and create an undo point",
        ),
        TextKey::AiTidyNothing => (
            "下载文件夹里没有需要整理的文件",
            "There is nothing in Downloads to tidy",
        ),
        TextKey::AiTidyDetail => ("已移动 {} 个文件到「{}」", "Moved {} files to {}"),
        TextKey::AiScopeWriteFiles => ("写入文件", "Write files"),
        TextKey::AiScopeDisplay => ("显示设置", "Display settings"),
        TextKey::AiMoveProgress => ("{} → {}", "{} → {}"),
        TextKey::AiNoSuchFile => ("没有找到「{}」", "No file named “{}”"),
        TextKey::AiPathOutside => (
            "只能整理下载或文稿目录里的文件",
            "Only files in Downloads or Documents can be used",
        ),
        TextKey::AiMoveSummary => ("把「{}」移动到「{}」", "Move “{}” to “{}”"),
        TextKey::AiMoveStep => ("移动「{}」", "Move {}"),
        TextKey::AiRenameSummary => ("将「{}」重命名为「{}」", "Rename “{}” to “{}”"),
        TextKey::AiRenameStep => ("重命名「{}」", "Rename {}"),
        TextKey::AiRenameInvalid => (
            "文件名不能为空，也不能包含 /、NUL 或 ..",
            "A file name cannot be empty or contain /, NUL or ..",
        ),
        TextKey::AiRenameExists => ("「{}」已经存在", "“{}” already exists"),
        TextKey::AiRenamedDetail => ("已重命名为「{}」", "Renamed to {}"),
        TextKey::AiMoveFailed => ("无法移动「{}」：{}", "Could not move {}: {}"),
        TextKey::AiScreenshotSummary => ("截取全屏截图", "Capture the full screen"),
        TextKey::AiScreenshotStep => ("保存截图到 {}", "Save the screenshot to {}"),
        TextKey::AiScreenshotDetail => ("已保存截图 {}", "Saved screenshot {}"),
        TextKey::AiScreenshotAnnotateNote => (
            "标注需要图像编辑器，本次只保存原图",
            "Annotation needs an image editor; only the unannotated capture was saved",
        ),
        TextKey::AiScreenshotMissing => ("截图文件没有写入", "The screenshot file was not written"),
        TextKey::AiScreenshotFailed => ("截图失败：{}", "Screenshot failed: {}"),
        TextKey::AiDisplayOne => (
            "只连接了一块屏幕，没有第二块可以启用",
            "Only one display is connected; there is no second one to enable",
        ),
        TextKey::AiDisplayDetail => ("{} · {}×{}", "{} · {}×{}"),
        TextKey::AiDisplayFailed => (
            "无法切换第二块屏幕：{}",
            "Could not switch the second display: {}",
        ),
        TextKey::AiUndoHint => ("可以撤销本次操作", "This action can be undone"),
        TextKey::AiUndoUnavailable => (
            "没有可以撤销的记录，或记录已经过期",
            "Nothing can be undone; the record is missing or expired",
        ),
        TextKey::AiUndoPartial => ("撤销未完成：{}", "Undo did not finish: {}"),
        TextKey::AiRollbackFailed => ("取消时无法恢复：{}", "Could not restore during cancel: {}"),
        TextKey::AiCancelRestored => (
            "已取消，并恢复了 {} 项操作",
            "Cancelled; restored {} actions",
        ),
        TextKey::AiControlUnavailable => (
            "无法连接桌面控制服务",
            "Could not reach the desktop control service",
        ),
        TextKey::AiControlRejected => (
            "桌面控制服务拒绝了请求：{}",
            "The desktop control service refused: {}",
        ),
        TextKey::AiCancelRequested => ("已请求取消", "Cancellation requested"),
        TextKey::AiUndoRestored => ("已恢复 {} 项操作", "Restored {} actions"),
    }
}

/// The pair for `key`, choosing the language at compile-free runtime.
/// `[ja, ko, de, fr, es, ru, pt-BR]` in the order [`extra`] expects.
macro_rules! t7 {
    ($ja:expr, $ko:expr, $de:expr, $fr:expr, $es:expr, $ru:expr, $pt:expr) => {
        [
            Some($ja),
            Some($ko),
            Some($de),
            Some($fr),
            Some($es),
            Some($ru),
            Some($pt),
        ]
    };
}

/// Translations for the seven languages beyond Chinese and English.
///
/// The array order is `[ja, it, de, fr, es, ru, pt-BR]`. A `None` falls back
/// to English, so a key may be added before every language is translated; the
/// QA phase turns the remaining `None`s into a test failure.
fn extra(key: TextKey) -> [Option<&'static str>; 7] {
    match key {
        TextKey::GroupPersonal => t7!(
            "パーソナル",
            "Personale",
            "Persönlich",
            "Personnel",
            "Personal",
            "Персонализация",
            "Pessoal"
        ),
        TextKey::GroupSystem => t7!(
            "システム",
            "Sistema",
            "System",
            "Système",
            "Sistema",
            "Система",
            "Sistema"
        ),
        TextKey::GroupConnection => t7!(
            "接続",
            "Connessioni",
            "Verbindung",
            "Connexion",
            "Conectividad",
            "Подключения",
            "Conectividade"
        ),
        TextKey::GroupSecurity => t7!(
            "セキュリティ",
            "Sicurezza",
            "Sicherheit",
            "Sécurité",
            "Seguridad",
            "Безопасность",
            "Segurança"
        ),
        TextKey::GroupAbout => t7!(
            "情報",
            "Informazioni",
            "Info",
            "À propos",
            "Acerca de",
            "О системе",
            "Sobre"
        ),
        TextKey::PageAppearanceLabel => t7!(
            "外観",
            "Aspetto",
            "Darstellung",
            "Apparence",
            "Apariencia",
            "Оформление",
            "Aparência"
        ),
        TextKey::PageWallpaperLabel => t7!(
            "壁紙",
            "Sfondo",
            "Hintergrund",
            "Fond d’écran",
            "Fondo de pantalla",
            "Обои",
            "Papel de parede"
        ),
        TextKey::PageLockLabel => t7!(
            "ロック画面",
            "Schermata di blocco",
            "Sperrbildschirm",
            "Écran de verrouillage",
            "Pantalla de bloqueo",
            "Экран блокировки",
            "Tela de bloqueio"
        ),
        TextKey::PageDisplayLabel => t7!(
            "ディスプレイ",
            "Schermo",
            "Anzeige",
            "Affichage",
            "Pantalla",
            "Дисплей",
            "Tela"
        ),
        TextKey::PagePointerLabel => t7!(
            "ポインター",
            "Puntatore",
            "Zeiger",
            "Pointeur",
            "Puntero",
            "Указатель",
            "Ponteiro"
        ),
        TextKey::PageSoundLabel => t7!("サウンド", "Audio", "Ton", "Son", "Sonido", "Звук", "Som"),
        TextKey::PagePowerLabel => t7!(
            "電源",
            "Alimentazione",
            "Energie",
            "Alimentation",
            "Energía",
            "Питание",
            "Energia"
        ),
        TextKey::PageUpdatesLabel => t7!(
            "更新",
            "Aggiornamenti",
            "Updates",
            "Mises à jour",
            "Actualizaciones",
            "Обновления",
            "Atualizações"
        ),
        TextKey::PageNetworkLabel => t7!(
            "ネットワーク",
            "Rete",
            "Netzwerk",
            "Réseau",
            "Red",
            "Сеть",
            "Rede"
        ),
        TextKey::PageBluetoothLabel => t7!(
            "Bluetooth",
            "Bluetooth",
            "Bluetooth",
            "Bluetooth",
            "Bluetooth",
            "Bluetooth",
            "Bluetooth"
        ),
        TextKey::PagePermissionsLabel => t7!(
            "権限",
            "Autorizzazioni",
            "Berechtigungen",
            "Autorisations",
            "Permisos",
            "Разрешения",
            "Permissões"
        ),
        TextKey::PageDefaultsLabel => t7!(
            "既定のアプリ",
            "App predefinite",
            "Standard-Apps",
            "Applications par défaut",
            "Aplicaciones predeterminadas",
            "Приложения по умолчанию",
            "Aplicativos padrão"
        ),
        TextKey::PageAboutLabel => t7!(
            "このシステムについて",
            "Informazioni",
            "Info",
            "À propos",
            "Acerca de",
            "О системе",
            "Sobre"
        ),
        TextKey::PageLanguageLabel => t7!(
            "言語", "Lingua", "Sprache", "Langue", "Idioma", "Язык", "Idioma"
        ),
        TextKey::PageAppearanceTitle => t7!(
            "外観",
            "Aspetto",
            "Darstellung",
            "Apparence",
            "Apariencia",
            "Оформление",
            "Aparência"
        ),
        TextKey::PageWallpaperTitle => t7!(
            "壁紙",
            "Sfondo",
            "Hintergrund",
            "Fond d’écran",
            "Fondo de pantalla",
            "Обои",
            "Papel de parede"
        ),
        TextKey::PageLockTitle => t7!(
            "ロック画面",
            "Schermata di blocco",
            "Sperrbildschirm",
            "Écran de verrouillage",
            "Pantalla de bloqueo",
            "Экран блокировки",
            "Tela de bloqueio"
        ),
        TextKey::PageDisplayTitle => t7!(
            "ディスプレイ",
            "Schermo",
            "Anzeige",
            "Affichage",
            "Pantalla",
            "Дисплей",
            "Tela"
        ),
        TextKey::PagePointerTitle => t7!(
            "ポインター",
            "Puntatore",
            "Zeiger",
            "Pointeur",
            "Puntero",
            "Указатель",
            "Ponteiro"
        ),
        TextKey::PageSoundTitle => t7!("サウンド", "Audio", "Ton", "Son", "Sonido", "Звук", "Som"),
        TextKey::PagePowerTitle => t7!(
            "電源",
            "Alimentazione",
            "Energie",
            "Alimentation",
            "Energía",
            "Питание",
            "Energia"
        ),
        TextKey::PageUpdatesTitle => t7!(
            "更新",
            "Aggiornamenti",
            "Updates",
            "Mises à jour",
            "Actualizaciones",
            "Обновления",
            "Atualizações"
        ),
        TextKey::PageNetworkTitle => t7!(
            "ネットワーク",
            "Rete",
            "Netzwerk",
            "Réseau",
            "Red",
            "Сеть",
            "Rede"
        ),
        TextKey::PageBluetoothTitle => t7!(
            "Bluetooth",
            "Bluetooth",
            "Bluetooth",
            "Bluetooth",
            "Bluetooth",
            "Bluetooth",
            "Bluetooth"
        ),
        TextKey::PagePermissionsTitle => t7!(
            "権限",
            "Autorizzazioni",
            "Berechtigungen",
            "Autorisations",
            "Permisos",
            "Разрешения",
            "Permissões"
        ),
        TextKey::PageDefaultsTitle => t7!(
            "既定のアプリ",
            "App predefinite",
            "Standard-Apps",
            "Applications par défaut",
            "Aplicaciones predeterminadas",
            "Приложения по умолчанию",
            "Aplicativos padrão"
        ),
        TextKey::PageAboutTitle => t7!(
            "このシステムについて",
            "Informazioni",
            "Info",
            "À propos",
            "Acerca de",
            "О системе",
            "Sobre"
        ),
        TextKey::PageLanguageTitle => t7!(
            "言語", "Lingua", "Sprache", "Langue", "Idioma", "Язык", "Idioma"
        ),
        TextKey::LanguageCardTitle => t7!(
            "システム言語",
            "Lingua di sistema",
            "Systemsprache",
            "Langue du système",
            "Idioma del sistema",
            "Системный язык",
            "Idioma do sistema"
        ),
        TextKey::LanguageCardDetail => t7!(
            "ここで即時に反映されます。実行中のアプリは次回起動時に使います。",
            "Qui si applica subito; le app in esecuzione lo useranno al prossimo avvio.",
            "Gilt hier sofort; laufende Apps übernehmen sie beim nächsten Start.",
            "S’applique ici immédiatement ; les applications en cours l’utiliseront au prochain démarrage.",
            "Se aplica aquí al instante; las aplicaciones abiertas lo usarán al volver a iniciarse.",
            "Применяется сразу; запущенные приложения используют его при следующем запуске.",
            "Aplica-se aqui imediatamente; apps em execução usam ao iniciar novamente."
        ),
        TextKey::LanguageNote => t7!(
            "端末で実行中のプログラムの出力は変わりません。",
            "L’output dei programmi già in esecuzione nel terminale non cambia.",
            "Die Ausgabe bereits laufender Terminalprogramme ändert sich nicht.",
            "La sortie des programmes déjà lancés dans un terminal ne change pas.",
            "La salida de los programas ya activos en un terminal no cambia.",
            "Вывод уже запущенных программ в терминале не изменится.",
            "A saída de programas já em execução no terminal não muda."
        ),
        TextKey::LanguageRestartNote => t7!(
            "デスクトップとロック画面は次の描画で更新されます。",
            "Desktop e schermata di blocco si aggiornano alla prossima pittura.",
            "Desktop und Sperrbildschirm aktualisieren sich beim nächsten Zeichnen.",
            "Le bureau et l’écran de verrouillage se mettent à jour au prochain rendu.",
            "El escritorio y la pantalla de bloqueo se actualizan en el próximo dibujo.",
            "Рабочий стол и экран блокировки обновятся при следующей отрисовке.",
            "A área de trabalho e a tela de bloqueio atualizam na próxima pintura."
        ),
        TextKey::SettingsTitle => t7!(
            "設定",
            "Impostazioni",
            "Einstellungen",
            "Paramètres",
            "Ajustes",
            "Настройки",
            "Configurações"
        ),
        TextKey::NavSearch => t7!(
            "設定を検索",
            "Cerca impostazioni",
            "Einstellungen suchen",
            "Rechercher des paramètres",
            "Buscar ajustes",
            "Поиск настроек",
            "Pesquisar configurações"
        ),
        TextKey::NavNoMatches => t7!(
            "一致する設定はありません",
            "Nessuna impostazione corrispondente",
            "Keine passenden Einstellungen",
            "Aucun paramètre correspondant",
            "No hay ajustes coincidentes",
            "Нет подходящих настроек",
            "Nenhuma configuração correspondente"
        ),
        TextKey::PageAppearanceSubtitle => t7!(
            "テーマ、アクセントカラー、モーション、透明度の設定。",
            "Tema, colore d’accento, movimento e trasparenza.",
            "Design, Akzentfarbe, Bewegung und Transparenz.",
            "Thème, couleur d’accent, mouvement et transparence.",
            "Tema, color de acento, movimiento y transparencia.",
            "Тема, акцент, анимация и прозрачность.",
            "Tema, cor de destaque, movimento e transparência."
        ),
        TextKey::PageWallpaperSubtitle => t7!(
            "デスクトップとロック画面の背景。テーマに合わせるのがおすすめです。",
            "Sfondi di desktop e schermata di blocco; è consigliato seguire il tema.",
            "Hintergründe für Desktop und Sperrbildschirm; am besten dem Design folgen.",
            "Fonds du bureau et de l’écran de verrouillage ; suivre le thème est recommandé.",
            "Fondos del escritorio y la pantalla de bloqueo; se recomienda seguir el tema.",
            "Обои рабочего стола и экрана блокировки; лучше следовать теме.",
            "Planos de fundo da área de trabalho e da tela de bloqueio; siga o tema."
        ),
        TextKey::PageLockSubtitle => t7!(
            "ロック後のメディア、通知、ロック解除の動作。",
            "Media, notifiche e sblocco dopo il blocco.",
            "Medien, Benachrichtigungen und Entsperren nach dem Sperren.",
            "Médias, notifications et déverrouillage après verrouillage.",
            "Medios, notificaciones y desbloqueo tras bloquear.",
            "Медиа, уведомления и разблокировка после блокировки.",
            "Mídia, notificações e desbloqueio após bloquear."
        ),
        TextKey::PageDisplaySubtitle => t7!(
            "拡大率は即時反映。配置は起動時に固定されます。",
            "La scala si applica subito; la disposizione è fissa all’avvio.",
            "Skalierung wirkt sofort; die Anordnung ist beim Start fest.",
            "La mise à l’échelle s’applique immédiatement ; la disposition est fixée au démarrage.",
            "La escala se aplica al instante; la disposición se fija al iniciar.",
            "Масштаб применяется сразу; расположение фиксируется при запуске.",
            "A escala aplica na hora; a disposição é fixada ao iniciar."
        ),
        TextKey::PagePointerSubtitle => t7!(
            "マウスとタッチパッドの速度。libinput で即時反映。",
            "Velocità di mouse e touchpad, applicata subito tramite libinput.",
            "Maus- und Touchpad-Geschwindigkeit, sofort über libinput.",
            "Vitesse souris et pavé tactile, appliquée via libinput.",
            "Velocidad del ratón y touchpad, aplicada con libinput.",
            "Скорость мыши и тачпада, сразу через libinput.",
            "Velocidade do mouse e touchpad, aplicada via libinput."
        ),
        TextKey::PageSoundSubtitle => t7!(
            "オーディオデバイスと既定の出力。",
            "Dispositivi audio e uscita predefinita.",
            "Audiogeräte und Standardausgabe.",
            "Périphériques audio et sortie par défaut.",
            "Dispositivos de audio y salida predeterminada.",
            "Аудиоустройства и вывод по умолчанию.",
            "Dispositivos de áudio e saída padrão."
        ),
        TextKey::PagePowerSubtitle => t7!(
            "画面消灯とスリープのタイミング。Aurora はスリープのみです。",
            "Spegnimento dello schermo e sospensione. Aurora sospende, non iberna.",
            "Bildschirm aus und Ruhezustand. Aurora schläft, es hibernert nicht.",
            "Extinction de l’écran et veille. Aurora se met en veille, sans hibernation.",
            "Apagado de pantalla y suspensión. Aurora suspende, nunca hiberna.",
            "Отключение экрана и сон. Aurora спит, но не гибернирует.",
            "Desligar a tela e suspender. O Aurora suspende, nunca hiberna."
        ),
        TextKey::PageUpdatesSubtitle => t7!(
            "アトミックなシステム更新。署名を検証してからステージします。",
            "Aggiornamenti atomici. Le immagini sono firmate e preparate dopo la verifica.",
            "Atomare Systemupdates. Images werden erst nach der Signaturprüfung bereitgestellt.",
            "Mises à jour atomiques. Les images sont signées et préparées après vérification.",
            "Actualizaciones atómicas. Las imágenes se firman y preparan tras verificarse.",
            "Атомарные обновления. Образы подписываются и готовятся после проверки.",
            "Atualizações atômicas. As imagens são assinadas e preparadas após verificação."
        ),
        TextKey::PageNetworkSubtitle => t7!(
            "NetworkManager のデバイスと Wi-Fi。アプリ別アクセスは権限ページ。",
            "Dispositivi e Wi-Fi da NetworkManager. L’accesso per app è in Autorizzazioni.",
            "Geräte und WLAN von NetworkManager. App-Zugriff auf der Seite Berechtigungen.",
            "Appareils et Wi-Fi via NetworkManager. Accès par application dans Autorisations.",
            "Dispositivos y Wi-Fi de NetworkManager. Acceso por app en Permisos.",
            "Устройства и Wi-Fi из NetworkManager. Доступ приложений — в «Разрешениях».",
            "Dispositivos e Wi-Fi do NetworkManager. Acesso por app em Permissões."
        ),
        TextKey::PageBluetoothSubtitle => t7!(
            "BlueZ のアダプターとデバイス。ペアリング後は記憶されます。",
            "Adattatori e dispositivi da BlueZ; quelli associati vengono ricordati.",
            "Adapter und Geräte von BlueZ; gekoppelte Geräte werden gemerkt.",
            "Adaptateurs et appareils BlueZ ; les appareils appairés sont mémorisés.",
            "Adaptadores y dispositivos de BlueZ; los emparejados se recuerdan.",
            "Адаптеры и устройства BlueZ; сопряжённые устройства запоминаются.",
            "Adaptadores e dispositivos do BlueZ; os emparelhados são lembrados."
        ),
        TextKey::PagePermissionsSubtitle => t7!(
            "Aurora の信頼階層とアプリ領域の分離。",
            "Come Aurora separa livelli di fiducia e spazio delle app.",
            "Wie Aurora Vertrauensstufen und App-Speicher trennt.",
            "Comment Aurora sépare les niveaux de confiance et le stockage des apps.",
            "Cómo Aurora separa los niveles de confianza y el almacenamiento de apps.",
            "Как Aurora разделяет уровни доверия и хранилище приложений.",
            "Como o Aurora separa níveis de confiança e o armazenamento de apps."
        ),
        TextKey::PageDefaultsSubtitle => t7!(
            "ファイルの種類ごとに開くアプリ。選択は mimeapps.list に保存されます。",
            "Quale app apre ogni tipo di file; la scelta va in mimeapps.list.",
            "Welche App welchen Dateityp öffnet; die Wahl steht in mimeapps.list.",
            "Quelle application ouvre chaque type de fichier ; le choix va dans mimeapps.list.",
            "Qué app abre cada tipo de archivo; la elección se guarda en mimeapps.list.",
            "Какое приложение открывает тип файла; выбор пишется в mimeapps.list.",
            "Qual app abre cada tipo de arquivo; a escolha vai para mimeapps.list."
        ),
        TextKey::PageAboutSubtitle => t7!(
            "バージョンと実行時情報。",
            "Versione e informazioni di runtime.",
            "Version und Laufzeitinformationen.",
            "Version et informations d’exécution.",
            "Versión e información de ejecución.",
            "Версия и сведения о среде.",
            "Versão e informações de execução."
        ),
        TextKey::PageLanguageSubtitle => t7!(
            "インターフェースの言語と、新しく起動するアプリの既定言語。",
            "La lingua dell’interfaccia e delle nuove app.",
            "Sprache der Oberfläche und neu gestarteter Anwendungen.",
            "Langue de l’interface et des applications nouvellement lancées.",
            "Idioma de la interfaz y de las aplicaciones nuevas.",
            "Язык интерфейса и новых приложений.",
            "Idioma da interface e de apps iniciados."
        ),
        TextKey::Locked => t7!(
            "ロック中",
            "Bloccato",
            "Gesperrt",
            "Verrouillé",
            "Bloqueado",
            "Заблокировано",
            "Bloqueado"
        ),
        TextKey::LockSwitchUser => t7!(
            "ユーザーの切り替え",
            "Cambia utente",
            "Benutzer wechseln",
            "Changer d’utilisateur",
            "Cambiar de usuario",
            "Сменить пользователя",
            "Trocar de usuário"
        ),
        TextKey::LockBack => t7!(
            "ロック画面に戻る",
            "Torna alla schermata di blocco",
            "Zurück zum Sperrbildschirm",
            "Retour à l’écran verrouillé",
            "Volver a la pantalla de bloqueo",
            "Вернуться к экрану блокировки",
            "Voltar à tela de bloqueio"
        ),
        TextKey::LockAccounts => t7!(
            "ローカルアカウント",
            "Account locali",
            "Lokale Konten",
            "Comptes locaux",
            "Cuentas locales",
            "Локальные учётные записи",
            "Contas locais"
        ),
        TextKey::LockSwitching => t7!(
            "ユーザーを切り替えています…",
            "Cambio utente in corso…",
            "Benutzerwechsel läuft…",
            "Changement d’utilisateur…",
            "Cambiando de usuario…",
            "Смена пользователя…",
            "Trocando de usuário…"
        ),
        TextKey::LockSigningIn => t7!(
            "ログインしています…",
            "Accesso in corso…",
            "Anmeldung läuft…",
            "Connexion en cours…",
            "Iniciando sesión…",
            "Выполняется вход…",
            "Entrando…"
        ),
        TextKey::LockLoginFailed => t7!(
            "ログインできません。パスワードを確認して再試行してください。",
            "Accesso non riuscito. Controlla la password e riprova.",
            "Anmeldung fehlgeschlagen. Überprüfen Sie Ihr Passwort und versuchen Sie es erneut.",
            "Connexion impossible. Vérifiez le mot de passe et réessayez.",
            "No se pudo iniciar sesión. Comprueba la contraseña e inténtalo de nuevo.",
            "Не удалось войти. Проверьте пароль и повторите попытку.",
            "Não foi possível entrar. Confira a senha e tente novamente."
        ),
        TextKey::LockSwitchFailed => t7!(
            "ユーザーを切り替えられません。もう一度お試しください。",
            "Impossibile cambiare utente. Riprova.",
            "Benutzerwechsel fehlgeschlagen. Versuchen Sie es erneut.",
            "Changement d’utilisateur impossible. Réessayez.",
            "No se pudo cambiar de usuario. Inténtalo de nuevo.",
            "Не удалось сменить пользователя. Повторите попытку.",
            "Não foi possível trocar de usuário. Tente novamente."
        ),
        TextKey::LockNoAccounts => t7!(
            "利用できるローカルアカウントがありません",
            "Nessun account locale disponibile",
            "Keine lokalen Konten verfügbar",
            "Aucun compte local disponible",
            "No hay cuentas locales disponibles",
            "Нет доступных локальных учётных записей",
            "Nenhuma conta local disponível"
        ),
        TextKey::LockLocalAccount => t7!(
            "ローカルアカウント · ロック中",
            "Account locale · Bloccato",
            "Lokales Konto · Gesperrt",
            "Compte local · verrouillé",
            "Cuenta local · bloqueada",
            "Локальная учётная запись · заблокировано",
            "Conta local · bloqueada"
        ),
        TextKey::LockPasswordPrompt => t7!(
            "パスワードを入力",
            "Inserisci la password",
            "Passwort eingeben",
            "Saisir le mot de passe",
            "Introducir contraseña",
            "Введите пароль",
            "Digite a senha"
        ),
        TextKey::LockEnterToUnlock => t7!(
            "Enter でロック解除",
            "Premi Enter per sbloccare",
            "Enter zum Entsperren",
            "Entrée pour déverrouiller",
            "Enter para desbloquear",
            "Enter для разблокировки",
            "Enter para desbloquear"
        ),
        TextKey::LockCapsOn => t7!(
            "Caps Lock がオンです",
            "Bloc Maiusc attivo",
            "Feststelltaste ist aktiv",
            "Verr. maj. activée",
            "Bloq Mayús activado",
            "Caps Lock включён",
            "Caps Lock ativado"
        ),
        TextKey::LockNoMedia => t7!(
            "メディア再生なし",
            "Nessun media in riproduzione",
            "Keine Wiedergabe",
            "Aucun média en lecture",
            "Sin reproducción",
            "Нет воспроизведения",
            "Nenhuma mídia tocando"
        ),
        TextKey::LockNoPlayer => t7!(
            "再生中のプレーヤーはありません",
            "Nessun lettore attivo",
            "Kein Player aktiv",
            "Aucun lecteur actif",
            "Ningún reproductor activo",
            "Нет активного проигрывателя",
            "Nenhum player ativo"
        ),
        TextKey::LockNotificationsAfterUnlock => t7!(
            "ロック解除後に通知を表示",
            "Notifiche dopo lo sblocco",
            "Benachrichtigungen nach dem Entsperren",
            "Notifications après déverrouillage",
            "Notificaciones al desbloquear",
            "Уведомления после разблокировки",
            "Notificações após desbloquear"
        ),
        TextKey::LockWrongPassword => t7!(
            "パスワードが違います",
            "Password errata",
            "Falsches Passwort",
            "Mot de passe incorrect",
            "Contraseña incorrecta",
            "Неверный пароль",
            "Senha incorreta"
        ),
        _ => extra_shell(key),
    }
}

/// The shell's catalogue, split out so the settings block above stays
/// readable. Same array order as [`extra`].
fn extra_shell(key: TextKey) -> [Option<&'static str>; 7] {
    match key {
        TextKey::ImeUnavailable => t7!(
            "入力メソッドが応答しないため、直接入力に切り替えました",
            "Il metodo di input non risponde. Inserimento diretto attivato.",
            "Die Eingabemethode reagiert nicht. Direkteingabe aktiviert.",
            "La méthode de saisie ne répond pas. Saisie directe activée.",
            "El método de entrada no responde. Se activó la entrada directa.",
            "Метод ввода не отвечает. Включён прямой ввод.",
            "O método de entrada não responde. A entrada direta foi ativada."
        ),
        TextKey::CategoryAll => t7!("すべて", "Tutti", "Alle", "Tout", "Todo", "Все", "Todos"),
        TextKey::CategoryFrequent => t7!(
            "よく使う",
            "Frequenti",
            "Häufig",
            "Fréquent",
            "Frecuente",
            "Часто",
            "Frequentes"
        ),
        TextKey::CategoryProductivity => {
            t7!(
                "仕事",
                "Lavoro",
                "Arbeit",
                "Travail",
                "Trabajo",
                "Работа",
                "Trabalho"
            )
        }
        TextKey::CategoryCreative => t7!(
            "クリエイティブ",
            "Creatività",
            "Kreativ",
            "Créatif",
            "Creativo",
            "Творчество",
            "Criativo"
        ),
        TextKey::CategorySystem => t7!(
            "システム",
            "Sistema",
            "System",
            "Système",
            "Sistema",
            "Система",
            "Sistema"
        ),
        TextKey::SourceApps => t7!(
            "アプリ",
            "App",
            "Apps",
            "Applications",
            "Aplicaciones",
            "Приложения",
            "Apps"
        ),
        TextKey::SourceSettings => t7!(
            "設定",
            "Impostazioni",
            "Einstellungen",
            "Paramètres",
            "Ajustes",
            "Настройки",
            "Configurações"
        ),
        TextKey::SourceFiles => t7!(
            "ファイル",
            "File",
            "Dateien",
            "Fichiers",
            "Archivos",
            "Файлы",
            "Arquivos"
        ),
        TextKey::Today => t7!(
            "今日",
            "Oggi",
            "Heute",
            "Aujourd’hui",
            "Hoy",
            "Сегодня",
            "Hoje"
        ),
        TextKey::On => t7!(
            "オン", "Attivo", "Ein", "Activé", "Activado", "Вкл.", "Ativado"
        ),
        TextKey::Off => t7!(
            "オフ",
            "Disattivato",
            "Aus",
            "Désactivé",
            "Desactivado",
            "Выкл.",
            "Desativado"
        ),
        TextKey::NotConnected => t7!(
            "未接続",
            "Non connesso",
            "Nicht verbunden",
            "Non connecté",
            "No conectado",
            "Не подключено",
            "Não conectado"
        ),
        TextKey::Brightness => t7!(
            "明るさ",
            "Luminosità",
            "Helligkeit",
            "Luminosité",
            "Brillo",
            "Яркость",
            "Brilho"
        ),
        TextKey::Volume => t7!(
            "音量",
            "Volume",
            "Lautstärke",
            "Volume",
            "Volumen",
            "Громкость",
            "Volume"
        ),
        TextKey::Muted => t7!(
            "ミュート",
            "Muto",
            "Stumm",
            "Muet",
            "Mudo",
            "Без звука",
            "Mudo"
        ),
        TextKey::WifiOffline => t7!(
            "オフライン · ネットワーク未接続",
            "Offline · nessuna rete",
            "Offline · kein Netzwerk",
            "Hors ligne · aucun réseau",
            "Sin conexión · sin red",
            "Не в сети · нет подключения",
            "Offline · sem rede"
        ),
        TextKey::Connected => t7!(
            "{} · 接続済み",
            "{} · connesso",
            "{} · verbunden",
            "{} · connecté",
            "{} · conectado",
            "{} · подключено",
            "{} · conectado"
        ),
        TextKey::Fullscreen => t7!(
            "全画面",
            "Schermo intero",
            "Vollbild",
            "Plein écran",
            "Pantalla completa",
            "Полный экран",
            "Tela cheia"
        ),
        TextKey::ExitFullscreen => t7!(
            "全画面を終了",
            "Esci da schermo intero",
            "Vollbild beenden",
            "Quitter le plein écran",
            "Salir de pantalla completa",
            "Выйти из полноэкранного режима",
            "Sair da tela cheia"
        ),
        TextKey::DockSettings => t7!(
            "設定",
            "Impostazioni",
            "Einstellungen",
            "Paramètres",
            "Ajustes",
            "Настройки",
            "Configurações"
        ),
        TextKey::DockTrash => t7!(
            "ゴミ箱",
            "Cestino",
            "Papierkorb",
            "Corbeille",
            "Papelera",
            "Корзина",
            "Lixeira"
        ),
        TextKey::DockLauncher => t7!(
            "ランチャー · Ctrl K",
            "Launcher · Ctrl K",
            "Launcher · Ctrl K",
            "Lanceur · Ctrl K",
            "Lanzador · Ctrl K",
            "Лаунчер · Ctrl K",
            "Iniciador · Ctrl K"
        ),
        TextKey::AppMenuOpen => t7!(
            "開く",
            "Apri",
            "Öffnen",
            "Ouvrir",
            "Abrir",
            "Открыть",
            "Abrir"
        ),
        TextKey::AppMenuForceClose => t7!(
            "強制終了",
            "Chiusura forzata",
            "Sofort beenden",
            "Forcer la fermeture",
            "Forzar cierre",
            "Закрыть принудительно",
            "Forçar fechamento"
        ),
        TextKey::AppMenuRemove => t7!(
            "アンインストール…",
            "Disinstalla…",
            "Deinstallieren…",
            "Désinstaller…",
            "Desinstalar…",
            "Удалить…",
            "Desinstalar…"
        ),
        TextKey::AppMenuDevelop => t7!(
            "開発モードで開く",
            "Apri in modalità sviluppo",
            "Im Entwicklermodus öffnen",
            "Ouvrir en mode développeur",
            "Abrir en modo desarrollo",
            "Открыть в режиме разработки",
            "Abrir no modo desenvolvedor"
        ),
        TextKey::AppMenuPin => t7!(
            "Dock に固定",
            "Fissa al Dock",
            "Im Dock anheften",
            "Épingler au Dock",
            "Fijar al Dock",
            "Закрепить в Dock",
            "Fixar no Dock"
        ),
        TextKey::AppMenuUnpin => t7!(
            "Dock の固定を解除",
            "Rimuovi dal Dock",
            "Vom Dock lösen",
            "Détacher du Dock",
            "Desfijar del Dock",
            "Открепить от Dock",
            "Desafixar do Dock"
        ),
        TextKey::LauncherTitle => t7!(
            "アプリケーション",
            "Applicazioni",
            "Anwendungen",
            "Applications",
            "Aplicaciones",
            "Приложения",
            "Aplicativos"
        ),
        TextKey::LauncherSearch => t7!(
            "アプリ、ファイル、設定を検索、または Aurora AI に質問…",
            "Cerca app, file, impostazioni o chiedi ad Aurora AI…",
            "Apps, Dateien, Einstellungen suchen oder Aurora AI fragen…",
            "Rechercher apps, fichiers, paramètres ou demander à Aurora AI…",
            "Buscar apps, archivos, ajustes o preguntar a Aurora AI…",
            "Поиск приложений, файлов, настроек или вопрос Aurora AI…",
            "Pesquisar apps, arquivos, configurações ou perguntar à Aurora AI…"
        ),
        TextKey::LauncherRecent => t7!(
            "最近使用",
            "Recenti",
            "Zuletzt verwendet",
            "Récents",
            "Recientes",
            "Недавние",
            "Recentes"
        ),
        TextKey::LauncherRecentNote => t7!(
            "過去 7 日間",
            "Ultimi 7 giorni",
            "Letzte 7 Tage",
            "7 derniers jours",
            "Últimos 7 días",
            "Последние 7 дней",
            "Últimos 7 dias"
        ),
        TextKey::LauncherAllApps => t7!(
            "すべてのアプリ",
            "Tutte le app",
            "Alle Apps",
            "Toutes les applications",
            "Todas las apps",
            "Все приложения",
            "Todos os apps"
        ),
        TextKey::LauncherAppCount => t7!(
            "全 {} 件",
            "{} app",
            "{} Apps",
            "{} applications",
            "{} apps",
            "{} прил.",
            "{} apps"
        ),
        TextKey::LauncherHintGrid => t7!(
            "↑↓ 選択 · Enter で開く · 入力して検索",
            "↑↓ seleziona · Enter apri · digita per cercare",
            "↑↓ auswählen · Enter öffnen · tippen zum Suchen",
            "↑↓ sélectionner · Entrée ouvrir · taper pour chercher",
            "↑↓ seleccionar · Enter abrir · escribir para buscar",
            "↑↓ выбрать · Enter открыть · ввод для поиска",
            "↑↓ selecionar · Enter abrir · digitar para buscar"
        ),
        TextKey::LauncherHintSearch => t7!(
            "↑↓ 選択 · Enter で開く · Esc で閉じる",
            "↑↓ seleziona · Enter apri · Esc chiudi",
            "↑↓ auswählen · Enter öffnen · Esc schließen",
            "↑↓ sélectionner · Entrée ouvrir · Échap fermer",
            "↑↓ seleccionar · Enter abrir · Esc cerrar",
            "↑↓ выбрать · Enter открыть · Esc закрыть",
            "↑↓ selecionar · Enter abrir · Esc fechar"
        ),
        TextKey::LauncherMoreResults => t7!(
            "残り {} 件",
            "altri {}",
            "{} weitere",
            "{} de plus",
            "{} más",
            "ещё {}",
            "mais {}"
        ),
        TextKey::LauncherSources => t7!(
            "アプリ · 設定 · ファイル",
            "App · Impostazioni · File",
            "Apps · Einstellungen · Dateien",
            "Applications · Paramètres · Fichiers",
            "Aplicaciones · Ajustes · Archivos",
            "Приложения · Настройки · Файлы",
            "Apps · Configurações · Arquivos"
        ),
        TextKey::LauncherNatural => t7!(
            "アプリ、ファイル、設定、自然言語に対応",
            "App, file, impostazioni e linguaggio naturale",
            "Apps, Dateien, Einstellungen und natürliche Sprache",
            "Applications, fichiers, paramètres et langage naturel",
            "Apps, archivos, ajustes y lenguaje natural",
            "Приложения, файлы, настройки и естественный язык",
            "Apps, arquivos, configurações e linguagem natural"
        ),
        TextKey::LauncherClose => t7!(
            "閉じる",
            "Chiudi",
            "Schließen",
            "Fermer",
            "Cerrar",
            "Закрыть",
            "Fechar"
        ),
        TextKey::LauncherAskAi => t7!(
            "Aurora AI に質問",
            "Chiedi ad Aurora AI",
            "Aurora AI fragen",
            "Demander à Aurora AI",
            "Preguntar a Aurora AI",
            "Спросить Aurora AI",
            "Perguntar à Aurora AI"
        ),
        TextKey::LauncherAskAiQuery => t7!(
            "「{}」を Aurora AI に渡す",
            "Chiedi ad Aurora AI di “{}”",
            "„{}“ an Aurora AI geben",
            "Confier « {} » à Aurora AI",
            "Entregar «{}» a Aurora AI",
            "Передать «{}» в Aurora AI",
            "Entregar “{}” à Aurora AI"
        ),
        TextKey::LauncherAiPreview => t7!(
            "AI が操作をプレビューして確認を求めます",
            "L’IA mostra ogni azione prima della conferma",
            "Die KI zeigt jede Aktion vor der Bestätigung",
            "L’IA prévisualise chaque action avant confirmation",
            "La IA muestra cada acción antes de confirmar",
            "ИИ показывает действие до подтверждения",
            "A IA pré-visualiza cada ação antes de confirmar"
        ),
        TextKey::ClipboardTitle => t7!(
            "クリップボード履歴",
            "Cronologia appunti",
            "Zwischenablage",
            "Historique du presse-papiers",
            "Historial del portapapeles",
            "История буфера обмена",
            "Histórico da área de transferência"
        ),
        TextKey::ClipboardNote => t7!(
            "過去 7 日間 · この端末のみ",
            "Ultimi 7 giorni · solo questo dispositivo",
            "Letzte 7 Tage · nur dieses Gerät",
            "7 derniers jours · cet appareil uniquement",
            "Últimos 7 días · solo este dispositivo",
            "Последние 7 дней · только это устройство",
            "Últimos 7 dias · somente este dispositivo"
        ),
        TextKey::ClipboardClear => t7!(
            "クリア",
            "Cancella",
            "Leeren",
            "Effacer",
            "Limpiar",
            "Очистить",
            "Limpar"
        ),
        TextKey::ClipboardEmpty => t7!(
            "クリップボードは空です",
            "Gli appunti sono vuoti",
            "Die Zwischenablage ist leer",
            "Le presse-papiers est vide",
            "El portapapeles está vacío",
            "Буфер обмена пуст",
            "A área de transferência está vazia"
        ),
        TextKey::ClipboardCopying => t7!(
            "コピー中…",
            "Copia in corso…",
            "Wird kopiert…",
            "Copie en cours…",
            "Copiando…",
            "Копирование…",
            "Copiando…"
        ),
        TextKey::ClipboardCopyFailed => t7!(
            "コピーできませんでした。もう一度お試しください。",
            "Impossibile copiare. Riprova.",
            "Kopieren fehlgeschlagen. Erneut versuchen.",
            "Échec de la copie. Réessayez.",
            "No se pudo copiar. Inténtalo de nuevo.",
            "Не удалось скопировать. Повторите попытку.",
            "Não foi possível copiar. Tente novamente."
        ),
        TextKey::ClipboardUnavailable => t7!(
            "クリップボードを利用できません。",
            "Gli appunti non sono disponibili.",
            "Die Zwischenablage ist nicht verfügbar.",
            "Le presse-papiers est indisponible.",
            "El portapapeles no está disponible.",
            "Буфер обмена недоступен.",
            "A área de transferência está indisponível."
        ),
        TextKey::SwitcherTitle => t7!(
            "ウィンドウの切り替え",
            "Cambia finestra",
            "Fenster wechseln",
            "Changer de fenêtre",
            "Cambiar de ventana",
            "Переключение окон",
            "Alternar entre janelas"
        ),
        TextKey::SwitcherRelease => t7!(
            "Alt を離して切り替え",
            "Rilascia Alt per cambiare",
            "Alt loslassen, um zu wechseln",
            "Relâchez Alt pour changer",
            "Suelta Alt para cambiar",
            "Отпустите Alt для переключения",
            "Solte Alt para alternar"
        ),
        TextKey::SwitcherCancel => t7!(
            "キャンセル",
            "Annulla",
            "Abbrechen",
            "Annuler",
            "Cancelar",
            "Отмена",
            "Cancelar"
        ),
        TextKey::ClipboardCopied => t7!(
            "コピーしました",
            "Copiato",
            "Kopiert",
            "Copié",
            "Copiado",
            "Скопировано",
            "Copiado"
        ),
        TextKey::ClipboardEnable => t7!(
            "履歴を有効にする",
            "Attiva cronologia",
            "Verlauf aktivieren",
            "Activer l’historique",
            "Activar historial",
            "Включить историю",
            "Ativar histórico"
        ),
        TextKey::ClipboardDisable => t7!(
            "無効化して消去",
            "Disattiva e svuota",
            "Aus & leeren",
            "Désactiver et effacer",
            "Desactivar y borrar",
            "Отключить и очистить",
            "Desativar e limpar"
        ),
        TextKey::ClipboardOff => t7!(
            "履歴は無効です。有効にすると新しいコピーが保存されます。",
            "La cronologia è disattivata. Attivala per salvare le nuove copie.",
            "Der Verlauf ist ausgeschaltet. Zum Speichern neuer Kopien aktivieren.",
            "L’historique est désactivé. Activez-le pour conserver les nouvelles copies.",
            "El historial está desactivado. Actívalo para guardar nuevas copias.",
            "История отключена. Включите её для сохранения новых копий.",
            "O histórico está desativado. Ative-o para salvar novas cópias."
        ),
        TextKey::ClipImage => t7!(
            "画像",
            "Immagine",
            "Bild",
            "Image",
            "Imagen",
            "Изображение",
            "Imagem"
        ),
        TextKey::ClipboardPrivacy => t7!(
            "クリップボードの内容はクラウドに送信されません。AI が読む前に個別に許可を求めます。",
            "Il contenuto non viene inviato al cloud; l’IA chiede un permesso separato.",
            "Inhalte werden nicht in die Cloud hochgeladen; die KI fragt vor dem Lesen separat.",
            "Le contenu n’est pas envoyé au cloud ; l’IA demande une autorisation séparée.",
            "El contenido no se sube a la nube; la IA pide permiso aparte.",
            "Содержимое не отправляется в облако; ИИ запрашивает отдельное разрешение.",
            "O conteúdo não é enviado à nuvem; a IA pede permissão separada."
        ),
        TextKey::ClipText => t7!(
            "テキスト",
            "Testo",
            "Text",
            "Texte",
            "Texto",
            "Текст",
            "Texto"
        ),
        TextKey::ClipLink => t7!("リンク", "Link", "Link", "Lien", "Enlace", "Ссылка", "Link"),
        TextKey::ClipCommand => t7!(
            "コマンド",
            "Comando",
            "Befehl",
            "Commande",
            "Comando",
            "Команда",
            "Comando"
        ),
        TextKey::ClipPath => t7!(
            "パス", "Percorso", "Pfad", "Chemin", "Ruta", "Путь", "Caminho"
        ),
        TextKey::CalendarOpen => t7!(
            "カレンダーを開く →",
            "Apri calendario →",
            "Kalender öffnen →",
            "Ouvrir le calendrier →",
            "Abrir calendario →",
            "Открыть календарь →",
            "Abrir calendário →"
        ),
        TextKey::DrawerTitle => t7!(
            "Aurora スマートセンター",
            "Centro Aurora",
            "Aurora Smart Centre",
            "Aurora Smart Centre",
            "Centro Aurora",
            "Центр Aurora",
            "Centro Aurora"
        ),
        TextKey::DrawerSubtitle => t7!(
            "ローカル + クラウド · 操作には確認が必要",
            "Locale + cloud · azioni da confermare",
            "Lokal + Cloud · Aktionen brauchen Bestätigung",
            "Local + cloud · actions à confirmer",
            "Local + nube · acciones con confirmación",
            "Локально + облако · действия с подтверждением",
            "Local + nuvem · ações com confirmação"
        ),
        TextKey::DrawerNotifications => t7!(
            "通知",
            "Notifiche",
            "Benachrichtigungen",
            "Notifications",
            "Notificaciones",
            "Уведомления",
            "Notificações"
        ),
        TextKey::DrawerQuick => t7!(
            "クイック設定",
            "Impostazioni rapide",
            "Schnelleinstellungen",
            "Réglages rapides",
            "Ajustes rápidos",
            "Быстрые настройки",
            "Configurações rápidas"
        ),
        TextKey::DrawerConnections => t7!(
            "接続",
            "Connessioni",
            "Verbindungen",
            "Connexions",
            "Conexiones",
            "Подключения",
            "Conexões"
        ),
        TextKey::DrawerStable => t7!(
            "安定",
            "Stabile",
            "Stabil",
            "Stable",
            "Estable",
            "Стабильно",
            "Estável"
        ),
        TextKey::NoBluetoothDevice => t7!(
            "デバイス未接続",
            "Nessun dispositivo connesso",
            "Kein Gerät verbunden",
            "Aucun appareil connecté",
            "Ningún dispositivo conectado",
            "Нет подключённых устройств",
            "Nenhum dispositivo conectado"
        ),
        TextKey::NotificationsDnd => t7!(
            "集中モード",
            "Non disturbare",
            "Nicht stören",
            "Ne pas déranger",
            "No molestar",
            "Не беспокоить",
            "Não perturbe"
        ),
        TextKey::NotificationsDndDetail => t7!(
            "通知を静かにし、センターに残します",
            "Silenzia gli avvisi e li conserva nel centro",
            "Benachrichtigungen stumm, aber im Zentrum behalten",
            "Silencie les alertes, les garde dans le centre",
            "Silencia avisos y los conserva en el centro",
            "Отключает звук, оставляя уведомления в центре",
            "Silencia alertas e mantém no centro"
        ),
        TextKey::NotificationsSettings => t7!(
            "通知設定",
            "Impostazioni notifiche",
            "Benachrichtigungseinstellungen",
            "Paramètres de notification",
            "Ajustes de notificaciones",
            "Настройки уведомлений",
            "Configurações de notificação"
        ),
        TextKey::NotificationsClearAll => t7!(
            "すべて消去",
            "Cancella tutto",
            "Alle löschen",
            "Tout effacer",
            "Borrar todo",
            "Очистить всё",
            "Limpar tudo"
        ),
        TextKey::NotificationsEmpty => t7!(
            "通知はありません",
            "Nessuna notifica",
            "Keine Benachrichtigungen",
            "Aucune notification",
            "No hay notificaciones",
            "Нет уведомлений",
            "Nenhuma notificação"
        ),
        TextKey::NotificationsEmptyDetail => t7!(
            "新しい通知はここに表示されます。",
            "Le nuove notifiche vengono mostrate qui.",
            "Neue Benachrichtigungen erscheinen hier.",
            "Les nouvelles notifications s’affichent ici.",
            "Las nuevas notificaciones aparecen aquí.",
            "Здесь будут появляться новые уведомления.",
            "As novas notificações aparecem aqui."
        ),
        TextKey::NotificationsCount => t7!(
            "{} 件",
            "{} elementi",
            "{} Einträge",
            "{} éléments",
            "{} elementos",
            "{} шт.",
            "{} itens"
        ),
        TextKey::NotificationsEarlier => t7!(
            "以前",
            "Precedenti",
            "Früher",
            "Plus tôt",
            "Anteriores",
            "Ранее",
            "Anteriores"
        ),
        TextKey::NotificationsUnread => t7!(
            "{} 件未読",
            "{} non lette",
            "{} ungelesen",
            "{} non lues",
            "{} sin leer",
            "{} непрочитанных",
            "{} não lidas"
        ),
        TextKey::NotificationsMarkRead => t7!(
            "すべて既読にする",
            "Segna tutte come lette",
            "Alle als gelesen markieren",
            "Tout marquer comme lu",
            "Marcar todo como leído",
            "Отметить все как прочитанные",
            "Marcar todas como lidas"
        ),
        TextKey::QuickBluetooth => t7!(
            "Bluetooth",
            "Bluetooth",
            "Bluetooth",
            "Bluetooth",
            "Bluetooth",
            "Bluetooth",
            "Bluetooth"
        ),
        TextKey::QuickDnd => t7!(
            "集中モード",
            "DND",
            "Nicht stören",
            "NPD",
            "No molestar",
            "Не беспокоить",
            "Não perturbe"
        ),
        TextKey::QuickMediaEmpty => t7!(
            "再生中のメディアはありません",
            "Nessun media in riproduzione",
            "Keine Wiedergabe",
            "Aucun média en lecture",
            "Sin reproducción",
            "Нет воспроизведения",
            "Nenhuma mídia tocando"
        ),
        TextKey::QuickDark => t7!(
            "ダーク",
            "Scuro",
            "Dunkel",
            "Sombre",
            "Oscuro",
            "Тёмная тема",
            "Escuro"
        ),
        TextKey::QuickCast => t7!(
            "キャスト",
            "Trasmetti",
            "Übertragen",
            "Diffuser",
            "Transmitir",
            "Трансляция",
            "Transmitir"
        ),
        TextKey::QuickPowerSaving => t7!(
            "省電力",
            "Risparmio energetico",
            "Energiesparen",
            "Économie d’énergie",
            "Ahorro de energía",
            "Энергосбережение",
            "Economia de energia"
        ),
        TextKey::QuickAllSettings => t7!(
            "すべての設定",
            "Tutte le impostazioni",
            "Alle Einstellungen",
            "Tous les paramètres",
            "Todos los ajustes",
            "Все настройки",
            "Todas as configurações"
        ),
        TextKey::QuickLock => t7!(
            "ロック",
            "Blocca",
            "Sperren",
            "Verrouiller",
            "Bloquear",
            "Заблокировать",
            "Bloquear"
        ),
        TextKey::AiGreeting => t7!(
            "こんにちは、aurora",
            "Ciao, aurora",
            "Hallo, aurora",
            "Bonjour, aurora",
            "Hola, aurora",
            "Привет, aurora",
            "Olá, aurora"
        ),
        TextKey::AiQuestion => t7!(
            "何をお手伝いしましょう？",
            "Cosa devo fare?",
            "Was soll ich tun?",
            "Que puis-je faire ?",
            "¿Qué quieres hacer?",
            "Что сделать?",
            "O que devo fazer?"
        ),
        TextKey::AiPlaceholder => t7!(
            "タスクを説明するか、スペースを長押しして話してください",
            "Descrivi un’attività o tieni premuto Spazio per parlare",
            "Beschreibe eine Aufgabe oder halte die Leertaste zum Sprechen",
            "Décrivez une tâche ou maintenez Espace pour parler",
            "Describe una tarea o mantén Espacio para hablar",
            "Опишите задачу или удерживайте пробел, чтобы говорить",
            "Descreva uma tarefa ou segure Espaço para falar"
        ),
        TextKey::AiPreviewNote => t7!(
            "すべてのシステム操作はプレビューされ、同意後に実行されます",
            "Ogni azione viene mostrata e parte solo dopo il consenso",
            "Jede Aktion wird angezeigt und erst nach Zustimmung ausgeführt",
            "Chaque action est prévisualisée et exécutée après votre accord",
            "Cada acción se muestra y se ejecuta tras tu consentimiento",
            "Каждое действие показывается и выполняется после согласия",
            "Cada ação é pré-visualizada e só roda após seu consentimento"
        ),
        TextKey::AiErrorHeading => t7!(
            "実行に失敗",
            "Esecuzione non riuscita",
            "Ausführung fehlgeschlagen",
            "Échec de l’exécution",
            "Error de ejecución",
            "Ошибка выполнения",
            "Falha na execução"
        ),
        TextKey::AiRunning => t7!(
            "実行中 · {}",
            "In esecuzione · {}",
            "Läuft · {}",
            "En cours · {}",
            "En curso · {}",
            "Выполняется · {}",
            "Em execução · {}"
        ),
        TextKey::AiStepsDone => t7!(
            "{} / {} ステップ完了 · {}",
            "{} di {} passi completati · {}",
            "{} von {} Schritten · {}",
            "{} étapes sur {} · {}",
            "{} de {} pasos · {}",
            "{} из {} шагов · {}",
            "{} de {} etapas · {}"
        ),
        TextKey::AiRecent => t7!(
            "最近の AI 実行",
            "Completato di recente dall’IA",
            "Zuletzt von der KI erledigt",
            "Récemment par l’IA",
            "Reciente por la IA",
            "Недавно выполнено ИИ",
            "Recente por IA"
        ),
        TextKey::AiEmpty => t7!(
            "AI による実行はまだありません",
            "Nessuna azione dell’IA",
            "Noch keine KI-Aktionen",
            "Aucune action de l’IA",
            "Aún no hay acciones de IA",
            "Действий ИИ пока нет",
            "Nenhuma ação da IA ainda"
        ),
        TextKey::AiContext => t7!(
            "コンテキスト",
            "Contesto",
            "Kontext",
            "Contexte",
            "Contexto",
            "Контекст",
            "Contexto"
        ),
        TextKey::AiDesktop => t7!(
            "デスクトップ",
            "Desktop",
            "Desktop",
            "Bureau",
            "Escritorio",
            "Рабочий стол",
            "Área de trabalho"
        ),
        TextKey::AiNoFocusedWindow => t7!(
            "フォーカス中のウィンドウはありません",
            "Nessuna finestra attiva",
            "Kein fokussiertes Fenster",
            "Aucune fenêtre active",
            "Ninguna ventana enfocada",
            "Нет активного окна",
            "Nenhuma janela em foco"
        ),
        TextKey::AiShowHistory => t7!(
            "完全な会話履歴を表示",
            "Mostra cronologia completa",
            "Vollständigen Verlauf anzeigen",
            "Afficher l’historique complet",
            "Mostrar historial completo",
            "Показать полную историю",
            "Mostrar histórico completo"
        ),
        TextKey::AiHideHistory => t7!(
            "完全な会話履歴を閉じる",
            "Nascondi cronologia completa",
            "Vollständigen Verlauf ausblenden",
            "Masquer l’historique complet",
            "Ocultar historial completo",
            "Скрыть полную историю",
            "Ocultar histórico completo"
        ),
        TextKey::AiMoveCount => t7!(
            "{} / {} 個のファイルを移動しました",
            "Spostati {} file su {}",
            "{} von {} Dateien verschoben",
            "{} fichiers déplacés sur {}",
            "{} de {} archivos movidos",
            "Перемещено {} из {} файлов",
            "{} de {} arquivos movidos"
        ),
        TextKey::AiMoving => t7!(
            "{} を移動中",
            "Spostamento di {}",
            "{} wird verschoben",
            "Déplacement de {}",
            "Moviendo {}",
            "Перемещение {}",
            "Movendo {}"
        ),
        TextKey::AiRenaming => t7!(
            "{} の名前を変更中",
            "Rinomina di {}",
            "{} wird umbenannt",
            "Renommage de {}",
            "Renombrando {}",
            "Переименование {}",
            "Renomeando {}"
        ),
        TextKey::AiUndo => t7!(
            "取り消す",
            "Annulla",
            "Rückgängig",
            "Annuler",
            "Deshacer",
            "Отменить",
            "Desfazer"
        ),
        TextKey::AiRunBackground => t7!(
            "バックグラウンドで実行",
            "In background",
            "Im Hintergrund",
            "En arrière-plan",
            "Segundo plano",
            "В фоне",
            "Em segundo plano"
        ),
        TextKey::AiModalScopeFiles => t7!(
            "これらの項目は承認したフォルダー内でのみ移動・名前変更されます。各ステップは監査ログに記録されます。",
            "Questi elementi vengono spostati o rinominati solo nelle cartelle che approvi; ogni passo va nel registro di audit.",
            "Diese Elemente werden nur in von dir genehmigten Ordnern verschoben oder umbenannt; jeder Schritt wird protokolliert.",
            "Ces éléments ne sont déplacés ou renommés que dans les dossiers que vous approuvez ; chaque étape est auditée.",
            "Estos elementos solo se mueven o renombran dentro de las carpetas que apruebes; cada paso se audita.",
            "Эти элементы перемещаются или переименовываются только в одобренных вами папках; каждый шаг пишется в журнал.",
            "Estes itens só são movidos ou renomeados nas pastas que aprovares; cada etapa é registada na auditoria."
        ),
        TextKey::AiUndoCompleted => t7!(
            "取り消しました · {}",
            "Annullato · {}",
            "Rückgängig gemacht · {}",
            "Annulé · {}",
            "Deshecho · {}",
            "Отменено · {}",
            "Desfeito · {}"
        ),
        TextKey::AiSuggestionArchive => t7!(
            "ダウンロードを整理",
            "Riordina Download",
            "Downloads aufräumen",
            "Ranger les téléchargements",
            "Ordenar descargas",
            "Разобрать загрузки",
            "Organizar downloads"
        ),
        TextKey::AiSuggestionDisplay => t7!(
            "2 台目のディスプレイ",
            "Secondo schermo",
            "Zweiter Bildschirm",
            "Second écran",
            "Segunda pantalla",
            "Второй экран",
            "Segunda tela"
        ),
        TextKey::AiSuggestionScreenshot => t7!(
            "スクリーンショット",
            "Screenshot",
            "Screenshot",
            "Capture d’écran",
            "Captura de pantalla",
            "Скриншот",
            "Captura de tela"
        ),
        TextKey::AiSuggestionSummarize => t7!(
            "フォルダーを要約",
            "Riepiloga cartella",
            "Ordner zusammenfassen",
            "Résumer le dossier",
            "Resumir carpeta",
            "Суммировать папку",
            "Resumir pasta"
        ),
        TextKey::AiSuggestionDuplicates => t7!(
            "重複を検索",
            "Trova duplicati",
            "Duplikate finden",
            "Trouver les doublons",
            "Buscar duplicados",
            "Найти дубликаты",
            "Encontrar duplicatas"
        ),
        TextKey::AiSuggestionOrganize => t7!(
            "種類別に整理",
            "Ordina per tipo",
            "Nach Typ ordnen",
            "Trier par type",
            "Organizar por tipo",
            "Сортировать по типу",
            "Organizar por tipo"
        ),
        TextKey::AiServiceUnavailable => t7!(
            "AI サービス利用不可",
            "Servizio IA non disponibile",
            "KI-Dienst nicht verfügbar",
            "Service IA indisponible",
            "Servicio de IA no disponible",
            "Служба ИИ недоступна",
            "Serviço de IA indisponível"
        ),
        TextKey::AiHistoryReadFailed => t7!(
            "AI 履歴を読み込めません",
            "Impossibile leggere la cronologia IA",
            "KI-Verlauf konnte nicht gelesen werden",
            "Impossible de lire l’historique de l’IA",
            "No se pudo leer el historial de IA",
            "Не удалось прочитать историю ИИ",
            "Não foi possível ler o histórico da IA"
        ),
        TextKey::AiNotRunning => t7!(
            "AI サービスが実行されていません",
            "Il servizio IA non è in esecuzione",
            "Der KI-Dienst läuft nicht",
            "Le service IA n’est pas démarré",
            "El servicio de IA no está activo",
            "Служба ИИ не запущена",
            "O serviço de IA não está em execução"
        ),
        TextKey::AiPlanFailed => t7!(
            "AI 計画を要求できません",
            "Impossibile richiedere un piano IA",
            "KI-Plan konnte nicht angefordert werden",
            "Impossible de demander un plan à l’IA",
            "No se pudo solicitar un plan de IA",
            "Не удалось запросить план ИИ",
            "Não foi possível solicitar um plano de IA"
        ),
        TextKey::AiDisconnected => t7!(
            "AI サービスとの接続が切れました",
            "Servizio IA disconnesso",
            "KI-Dienst getrennt",
            "Service IA déconnecté",
            "Servicio de IA desconectado",
            "Служба ИИ отключена",
            "Serviço de IA desconectado"
        ),
        TextKey::AiApprovalFailed => t7!(
            "承認画面を開けません",
            "Impossibile aprire la conferma",
            "Bestätigung konnte nicht geöffnet werden",
            "Impossible d’ouvrir la confirmation",
            "No se pudo abrir la confirmación",
            "Не удалось открыть подтверждение",
            "Não foi possível abrir a confirmação"
        ),
        TextKey::AiExecFailed => t7!(
            "計画を実行できません",
            "Impossibile eseguire il piano",
            "Plan konnte nicht ausgeführt werden",
            "Impossible d’exécuter le plan",
            "No se pudo ejecutar el plan",
            "Не удалось выполнить план",
            "Não foi possível executar o plano"
        ),
        TextKey::AiPreparing => t7!(
            "準備中",
            "Preparazione",
            "Vorbereiten",
            "Préparation",
            "Preparando",
            "Подготовка",
            "Preparando"
        ),
        TextKey::AiCompleted => t7!(
            "完了 · {}",
            "Fatto · {}",
            "Fertig · {}",
            "Terminé · {}",
            "Hecho · {}",
            "Готово · {}",
            "Concluído · {}"
        ),
        TextKey::AiExecuting => t7!(
            "実行中",
            "In esecuzione",
            "Läuft",
            "En cours",
            "En curso",
            "Выполняется",
            "Em execução"
        ),
        TextKey::AiModalTitle => t7!(
            "Aurora AI が操作の実行を求めています",
            "Aurora AI chiede di eseguire un’azione",
            "Aurora AI möchte eine Aktion ausführen",
            "Aurora AI demande à exécuter une action",
            "Aurora AI solicita ejecutar una acción",
            "Aurora AI просит выполнить действие",
            "Aurora AI quer executar uma ação"
        ),
        TextKey::AiModalSubtitle => t7!(
            "確認が必要です · いつでもキャンセルできます",
            "Serve il tuo consenso · annullabile in ogni momento",
            "Bestätigung nötig · jederzeit abbrechbar",
            "Votre accord est requis · annulable à tout moment",
            "Se necesita tu confirmación · cancelable cuando quieras",
            "Требуется подтверждение · можно отменить в любой момент",
            "Precisa da sua confirmação · pode cancelar a qualquer momento"
        ),
        TextKey::AiModalScope => t7!(
            "影響するのはあなたの App Space のみ。各ステップは監査ログに記録されます。",
            "Riguarda solo il tuo App Space; ogni passo va nel registro di audit.",
            "Wirkt nur auf deinen App Space; jeder Schritt wird protokolliert.",
            "N’affecte que votre App Space ; chaque étape est auditée.",
            "Solo afecta a tu App Space; cada paso se audita.",
            "Затрагивает только ваш App Space; каждый шаг пишется в журнал.",
            "Afeta apenas o seu App Space; cada etapa é registrada na auditoria."
        ),
        TextKey::AiAllow => t7!(
            "許可して実行",
            "Consenti ed esegui",
            "Erlauben und ausführen",
            "Autoriser et exécuter",
            "Permitir y ejecutar",
            "Разрешить и выполнить",
            "Permitir e executar"
        ),
        TextKey::AiCancel => t7!(
            "キャンセル",
            "Annulla",
            "Abbrechen",
            "Annuler",
            "Cancelar",
            "Отмена",
            "Cancelar"
        ),
        TextKey::AiKeyDark => t7!(
            "ダークテーマ",
            "Tema scuro",
            "Dunkles Design",
            "Thème sombre",
            "Tema oscuro",
            "Тёмная тема",
            "Tema escuro"
        ),
        TextKey::AiKeyReduceMotion => t7!(
            "モーションを減らす",
            "Riduci movimento",
            "Bewegung reduzieren",
            "Réduire les animations",
            "Reducir movimiento",
            "Уменьшить анимацию",
            "Reduzir movimento"
        ),
        TextKey::AiKeyReduceTransparency => t7!(
            "透明度を減らす",
            "Riduci trasparenza",
            "Transparenz reduzieren",
            "Réduire la transparence",
            "Reducir transparencia",
            "Уменьшить прозрачность",
            "Reduzir transparência"
        ),
        TextKey::AiEmptyPrompt => t7!(
            "やりたいことを入力してください",
            "Descrivi prima cosa vuoi fare",
            "Beschreibe zuerst, was du tun möchtest",
            "Décrivez d’abord ce que vous voulez faire",
            "Describe primero lo que quieres hacer",
            "Сначала опишите задачу",
            "Descreva primeiro o que deseja fazer"
        ),
        TextKey::AiExpired => t7!(
            "この計画は期限切れです。もう一度開始してください。",
            "Questo piano è scaduto; ricomincia.",
            "Dieser Plan ist abgelaufen; bitte neu starten.",
            "Ce plan a expiré ; recommencez.",
            "Este plan ha caducado; vuelve a empezar.",
            "План устарел; начните заново.",
            "Este plano expirou; comece de novo."
        ),
        TextKey::AiPromptTooLong => t7!(
            "説明が長すぎます。一文でまとめてください。",
            "Descrizione troppo lunga; usa una frase.",
            "Zu lang; bitte in einem Satz beschreiben.",
            "Trop long ; décrivez en une phrase.",
            "Demasiado largo; descríbelo en una frase.",
            "Слишком длинно; опишите одной фразой.",
            "Muito longo; descreva em uma frase."
        ),
        TextKey::AiNoSuchApp => t7!(
            "「{}」というアプリが見つかりません",
            "App “{}” non trovata",
            "Keine App „{}“ gefunden",
            "Application « {} » introuvable",
            "No se encuentra la app «{}»",
            "Приложение «{}» не найдено",
            "App “{}” não encontrado"
        ),
        TextKey::AiNoSearchDirs => t7!(
            "検索できるドキュメントフォルダーがありません。先にデスクトップ、ドキュメント、ダウンロードを作成してください。",
            "Nessuna cartella documenti; crea prima Desktop, Documenti o Download.",
            "Keine durchsuchbaren Dokumentordner; zuerst Desktop, Dokumente oder Downloads anlegen.",
            "Aucun dossier de documents ; créez d’abord Bureau, Documents ou Téléchargements.",
            "No hay carpetas de documentos; crea primero Escritorio, Documentos o Descargas.",
            "Нет папок для поиска; сначала создайте Рабочий стол, Документы или Загрузки.",
            "Nenhuma pasta de documentos; crie primeiro Área de trabalho, Documentos ou Downloads."
        ),
        TextKey::AiUnsupported => t7!(
            "ローカルアシスタントはアプリ起動、ファイル検索、表示設定の変更ができます。「{}」はまだ未対応です。",
            "L’assistente locale apre app, cerca file e cambia lo schermo; “{}” non è ancora supportato.",
            "Der lokale Assistent kann Apps öffnen, Dateien suchen und Anzeigeeinstellungen ändern; „{}“ ist noch nicht angebunden.",
            "L’assistant local peut ouvrir des apps, chercher des fichiers et changer l’affichage ; « {} » n’est pas encore pris en charge.",
            "El asistente local puede abrir apps, buscar archivos y cambiar la pantalla; «{}» aún no está disponible.",
            "Локальный помощник открывает приложения, ищет файлы и меняет настройки экрана; «{}» пока не поддерживается.",
            "O assistente local abre apps, pesquisa arquivos e altera a tela; “{}” ainda não está disponível."
        ),
        TextKey::AiTurnOn => t7!(
            "「{}」をオンにする",
            "Attiva {}",
            "{} einschalten",
            "Activer {}",
            "Activar {}",
            "Включить {}",
            "Ativar {}"
        ),
        TextKey::AiTurnOff => t7!(
            "「{}」をオフにする",
            "Disattiva {}",
            "{} ausschalten",
            "Désactiver {}",
            "Desactivar {}",
            "Выключить {}",
            "Desativar {}"
        ),
        TextKey::AiScopeWriteSettings => t7!(
            "設定を書き込む",
            "Scrivi impostazioni",
            "Einstellungen schreiben",
            "Écrire les paramètres",
            "Escribir ajustes",
            "Запись настроек",
            "Gravar configurações"
        ),
        TextKey::AiOpenSummary => t7!(
            "{} を開く",
            "Apri {}",
            "{} öffnen",
            "Ouvrir {}",
            "Abrir {}",
            "Открыть {}",
            "Abrir {}"
        ),
        TextKey::AiLaunchStep => t7!(
            "「{}」を起動",
            "Avvia {}",
            "{} starten",
            "Lancer {}",
            "Abrir {}",
            "Запустить {}",
            "Iniciar {}"
        ),
        TextKey::AiScopeLaunch => t7!(
            "アプリを起動",
            "Avvia app",
            "App starten",
            "Lancer une app",
            "Abrir app",
            "Запуск приложения",
            "Iniciar app"
        ),
        TextKey::AiSearchSummary => t7!(
            "「{}」を検索",
            "Cerca “{}”",
            "Nach „{}“ suchen",
            "Rechercher « {} »",
            "Buscar «{}»",
            "Искать «{}»",
            "Pesquisar “{}”"
        ),
        TextKey::AiSearchStep => t7!(
            "「{}」に一致するファイルを読む",
            "Leggi i file corrispondenti a “{}”",
            "Dateien zu „{}“ lesen",
            "Lire les fichiers correspondant à « {} »",
            "Leer archivos que coincidan con «{}»",
            "Читать файлы по запросу «{}»",
            "Ler arquivos correspondentes a “{}”"
        ),
        TextKey::AiScopeReadOnly => t7!(
            "読み取り専用",
            "Sola lettura",
            "Nur lesen",
            "Lecture seule",
            "Solo lectura",
            "Только чтение",
            "Somente leitura"
        ),
        TextKey::AiPlanGone => t7!(
            "計画は存在しないか削除されました",
            "Il piano non esiste più",
            "Plan existiert nicht oder wurde entfernt",
            "Le plan n’existe plus",
            "El plan ya no existe",
            "План не существует или удалён",
            "O plano não existe mais"
        ),
        TextKey::AiPlanRunning => t7!(
            "この計画は実行中か終了済みです",
            "Il piano è già in esecuzione o terminato",
            "Plan läuft bereits oder ist beendet",
            "Le plan est déjà en cours ou terminé",
            "El plan ya está en curso o terminado",
            "План уже выполняется или завершён",
            "O plano já está em execução ou terminou"
        ),
        TextKey::AiPlanVerifyFailed => t7!(
            "計画の検証に失敗しました。もう一度開始してください。",
            "Verifica del piano non riuscita; ricomincia.",
            "Planprüfung fehlgeschlagen; neu starten.",
            "Échec de la vérification ; recommencez.",
            "Falló la verificación; vuelve a empezar.",
            "Проверка плана не удалась; начните заново.",
            "Falha na verificação; comece de novo."
        ),
        TextKey::AiPlanFinished => t7!(
            "計画は終了しました",
            "Il piano è terminato",
            "Plan ist beendet",
            "Le plan est terminé",
            "El plan ha terminado",
            "План завершён",
            "O plano terminou"
        ),
        TextKey::AiToggleOnDetail => t7!(
            "「{}」をオンにしました",
            "{} attivato",
            "{} eingeschaltet",
            "{} activé",
            "{} activado",
            "{} включено",
            "{} ativado"
        ),
        TextKey::AiToggleOffDetail => t7!(
            "「{}」をオフにしました",
            "{} disattivato",
            "{} ausgeschaltet",
            "{} désactivé",
            "{} desactivado",
            "{} выключено",
            "{} desativado"
        ),
        TextKey::AiLaunched => t7!(
            "「{}」を起動しました pid={}",
            "{} avviato pid={}",
            "{} gestartet pid={}",
            "{} lancé pid={}",
            "{} iniciado pid={}",
            "{} запущено pid={}",
            "{} iniciado pid={}"
        ),
        TextKey::AiNoFilesFound => t7!(
            "「{}」に一致するファイルはありません",
            "Nessun file per “{}”",
            "Keine Dateien zu „{}“",
            "Aucun fichier pour « {} »",
            "Ningún archivo para «{}»",
            "Нет файлов по запросу «{}»",
            "Nenhum arquivo para “{}”"
        ),
        TextKey::AiFilesFound => t7!(
            "{} 個のファイルを検出：{}",
            "{} file trovati: {}",
            "{} Dateien gefunden: {}",
            "{} fichiers trouvés : {}",
            "{} archivos encontrados: {}",
            "Найдено файлов: {} — {}",
            "{} arquivos encontrados: {}"
        ),
        TextKey::AiActionNotWired => t7!(
            "この操作はまだローカル実行に接続されていません",
            "Azione non ancora collegata all’esecutore locale",
            "Diese Aktion ist noch nicht an den lokalen Executor angebunden",
            "Cette action n’est pas encore reliée à l’exécuteur local",
            "Esta acción aún no está conectada al ejecutor local",
            "Это действие ещё не подключено к локальному исполнителю",
            "Esta ação ainda não está ligada ao executor local"
        ),
        TextKey::AiRequestTooLong => t7!(
            "リクエストが長すぎます",
            "Richiesta troppo lunga",
            "Anfrage zu lang",
            "Requête trop longue",
            "Solicitud demasiado larga",
            "Запрос слишком длинный",
            "Solicitação muito longa"
        ),
        TextKey::AiParseFailed => t7!(
            "リクエストを解析できません",
            "Impossibile analizzare la richiesta",
            "Anfrage konnte nicht gelesen werden",
            "Impossible d’analyser la requête",
            "No se pudo analizar la solicitud",
            "Не удалось разобрать запрос",
            "Não foi possível analisar a solicitação"
        ),
        TextKey::AiAuditFailed => t7!(
            "監査ログを書き込めません",
            "Impossibile scrivere il registro di audit",
            "Auditprotokoll konnte nicht geschrieben werden",
            "Impossible d’écrire le journal d’audit",
            "No se pudo escribir la auditoría",
            "Не удалось записать журнал аудита",
            "Não foi possível gravar a auditoria"
        ),
        TextKey::AiAppGone => t7!(
            "アプリ「{}」はレジストリにありません",
            "App “{}” non è più nel registro",
            "App „{}“ fehlt in der Registry",
            "L’application « {} » n’est plus dans le registre",
            "La app «{}» ya no está en el registro",
            "Приложение «{}» отсутствует в реестре",
            "O app “{}” não está mais no registro"
        ),
        TextKey::AiListSeparator => t7!("、", ", ", ", ", ", ", ", ", ", ", ", "),
        TextKey::AiListMore => t7!("など", "ecc.", "usw.", "etc.", "etc.", "и др.", "etc."),
        TextKey::AiArchiveFolder => t7!(
            "プロジェクト",
            "Progetti",
            "Projekte",
            "Projets",
            "Proyectos",
            "Проекты",
            "Projetos"
        ),
        TextKey::AiTidySummary => t7!(
            "ダウンロードを整理",
            "Riordina Download",
            "Downloads aufräumen",
            "Ranger les téléchargements",
            "Ordenar descargas",
            "Разобрать загрузки",
            "Organizar downloads"
        ),
        TextKey::AiTidyScanStep => t7!(
            "{} 内の {} 個のファイルをスキャン",
            "Analizza {}: {} file",
            "{} nach {} Dateien durchsuchen",
            "Analyser {} : {} fichiers",
            "Analizar {}: {} archivos",
            "Просмотреть {}: файлов — {}",
            "Analisar {}: {} arquivos"
        ),
        TextKey::AiTidyArchiveStep => t7!(
            "プロジェクト名で {} に整理",
            "Archivia per progetto in {}",
            "Nach Projekt in {} einsortieren",
            "Archiver par projet dans {}",
            "Archivar por proyecto en {}",
            "Разложить по проектам в {}",
            "Arquivar por projeto em {}"
        ),
        TextKey::AiTidySkipStep => t7!(
            "未完了のダウンロード（.part）をスキップ",
            "Salta i download incompleti (.part)",
            "Unfertige Downloads (.part) überspringen",
            "Ignorer les téléchargements inachevés (.part)",
            "Omitir descargas incompletas (.part)",
            "Пропустить незавершённые загрузки (.part)",
            "Ignorar downloads incompletos (.part)"
        ),
        TextKey::AiTidyAuditStep => t7!(
            "監査ログを書き込み、取り消しポイントを作成",
            "Scrivi il registro di audit e crea un punto di annullamento",
            "Auditprotokoll schreiben und Rückgängig-Punkt anlegen",
            "Écrire le journal d’audit et créer un point d’annulation",
            "Escribir la auditoría y crear un punto de deshacer",
            "Записать журнал аудита и точку отмены",
            "Gravar a auditoria e criar um ponto de desfazer"
        ),
        TextKey::AiTidyNothing => t7!(
            "ダウンロードに整理するファイルはありません",
            "Non c’è nulla da riordinare in Download",
            "In „Downloads“ gibt es nichts aufzuräumen",
            "Il n’y a rien à ranger dans Téléchargements",
            "No hay nada que ordenar en Descargas",
            "В «Загрузках» нечего разбирать",
            "Não há nada para organizar em Downloads"
        ),
        TextKey::AiTidyDetail => t7!(
            "{} 個のファイルを「{}」に移動しました",
            "{} file spostati in {}",
            "{} Dateien nach „{}“ verschoben",
            "{} fichiers déplacés vers « {} »",
            "{} archivos movidos a «{}»",
            "Перемещено файлов: {} → «{}»",
            "{} arquivos movidos para “{}”"
        ),
        TextKey::AiScopeWriteFiles => t7!(
            "ファイルを書き込み",
            "Scrivi file",
            "Dateien schreiben",
            "Écrire des fichiers",
            "Escribir archivos",
            "Запись файлов",
            "Gravar arquivos"
        ),
        TextKey::AiScopeDisplay => t7!(
            "表示設定",
            "Impostazioni schermo",
            "Anzeigeeinstellungen",
            "Paramètres d’affichage",
            "Ajustes de pantalla",
            "Настройки экрана",
            "Configurações de tela"
        ),
        TextKey::AiMoveProgress => t7!(
            "{} → {}",
            "{} → {}",
            "{} → {}",
            "{} → {}",
            "{} → {}",
            "{} → {}",
            "{} → {}"
        ),
        TextKey::AiNoSuchFile => t7!(
            "「{}」が見つかりません",
            "File “{}” non trovato",
            "Keine Datei „{}“ gefunden",
            "Fichier « {} » introuvable",
            "No se encuentra el archivo «{}»",
            "Файл «{}» не найден",
            "Arquivo “{}” não encontrado"
        ),
        TextKey::AiPathOutside => t7!(
            "操作できるのはダウンロードまたはドキュメント内のファイルだけです",
            "Sono ammessi solo file in Download o Documenti",
            "Nur Dateien in „Downloads“ oder „Dokumente“ sind erlaubt",
            "Seuls les fichiers de Téléchargements ou Documents sont autorisés",
            "Solo se permiten archivos de Descargas o Documentos",
            "Разрешены только файлы из «Загрузок» или «Документов»",
            "Apenas arquivos em Downloads ou Documentos são permitidos"
        ),
        TextKey::AiMoveSummary => t7!(
            "「{}」を「{}」に移動",
            "Sposta “{}” in “{}”",
            "„{}“ nach „{}“ verschieben",
            "Déplacer « {} » vers « {} »",
            "Mover «{}» a «{}»",
            "Переместить «{}» в «{}»",
            "Mover “{}” para “{}”"
        ),
        TextKey::AiMoveStep => t7!(
            "「{}」を移動",
            "Sposta {}",
            "„{}“ verschieben",
            "Déplacer « {} »",
            "Mover «{}»",
            "Переместить «{}»",
            "Mover “{}”"
        ),
        TextKey::AiRenameSummary => t7!(
            "「{}」の名前を「{}」に変更",
            "Rinomina “{}” in “{}”",
            "„{}“ in „{}“ umbenennen",
            "Renommer « {} » en « {} »",
            "Renombrar «{}» a «{}»",
            "Переименовать «{}» в «{}»",
            "Renomear “{}” para “{}”"
        ),
        TextKey::AiRenameStep => t7!(
            "「{}」の名前を変更",
            "Rinomina {}",
            "„{}“ umbenennen",
            "Renommer « {} »",
            "Renombrar «{}»",
            "Переименовать «{}»",
            "Renomear “{}”"
        ),
        TextKey::AiRenameInvalid => t7!(
            "ファイル名は空にできず、/、NUL、.. を含められません",
            "Un nome file non può essere vuoto né contenere /, NUL o ..",
            "Ein Dateiname darf nicht leer sein oder /, NUL oder .. enthalten",
            "Un nom de fichier ne peut être vide ni contenir /, NUL ou ..",
            "Un nombre de archivo no puede estar vacío ni contener /, NUL o ..",
            "Имя файла не может быть пустым или содержать /, NUL или ..",
            "Um nome de arquivo não pode ser vazio nem conter /, NUL ou .."
        ),
        TextKey::AiRenameExists => t7!(
            "「{}」は既に存在します",
            "“{}” esiste già",
            "„{}“ existiert bereits",
            "« {} » existe déjà",
            "«{}» ya existe",
            "«{}» уже существует",
            "“{}” já existe"
        ),
        TextKey::AiRenamedDetail => t7!(
            "「{}」に名前を変更しました",
            "Rinominato in {}",
            "Umbenannt in „{}“",
            "Renommé en « {} »",
            "Renombrado a «{}»",
            "Переименовано в «{}»",
            "Renomeado para “{}”"
        ),
        TextKey::AiMoveFailed => t7!(
            "「{}」を移動できません：{}",
            "Impossibile spostare {}: {}",
            "„{}“ konnte nicht verschoben werden: {}",
            "Impossible de déplacer {} : {}",
            "No se pudo mover {}: {}",
            "Не удалось переместить {}: {}",
            "Não foi possível mover {}: {}"
        ),
        TextKey::AiScreenshotSummary => t7!(
            "全画面のスクリーンショットを撮影",
            "Cattura l’intero schermo",
            "Den ganzen Bildschirm aufnehmen",
            "Capturer tout l’écran",
            "Capturar toda la pantalla",
            "Сделать снимок всего экрана",
            "Capturar a tela inteira"
        ),
        TextKey::AiScreenshotStep => t7!(
            "スクリーンショットを {} に保存",
            "Salva lo screenshot in {}",
            "Screenshot nach {} speichern",
            "Enregistrer la capture dans {}",
            "Guardar la captura en {}",
            "Сохранить снимок в {}",
            "Salvar a captura em {}"
        ),
        TextKey::AiScreenshotDetail => t7!(
            "スクリーンショットを {} に保存しました",
            "Screenshot salvato in {}",
            "Screenshot gespeichert: {}",
            "Capture enregistrée dans {}",
            "Captura guardada en {}",
            "Снимок сохранён: {}",
            "Captura salva em {}"
        ),
        TextKey::AiScreenshotAnnotateNote => t7!(
            "注釈には画像エディターが必要なため、今回は元の画像のみ保存しました",
            "L’annotazione richiede un editor di immagini; è stata salvata solo l’immagine originale",
            "Für Anmerkungen fehlt ein Bildeditor; gespeichert wurde nur die unveränderte Aufnahme",
            "L’annotation nécessite un éditeur d’images ; seule la capture originale a été enregistrée",
            "Anotar requiere un editor de imágenes; solo se guardó la captura original",
            "Для пометок нужен графический редактор; сохранён только исходный снимок",
            "Anotar exige um editor de imagens; apenas a captura original foi salva"
        ),
        TextKey::AiScreenshotMissing => t7!(
            "スクリーンショットファイルが書き込まれていません",
            "Il file dello screenshot non è stato scritto",
            "Die Screenshot-Datei wurde nicht geschrieben",
            "Le fichier de capture n’a pas été écrit",
            "El archivo de captura no se escribió",
            "Файл снимка не был записан",
            "O arquivo da captura não foi gravado"
        ),
        TextKey::AiScreenshotFailed => t7!(
            "スクリーンショットに失敗しました：{}",
            "Screenshot non riuscito: {}",
            "Screenshot fehlgeschlagen: {}",
            "Échec de la capture : {}",
            "Error al capturar: {}",
            "Не удалось сделать снимок: {}",
            "Falha na captura: {}"
        ),
        TextKey::AiDisplayOne => t7!(
            "接続されている画面は 1 台だけです",
            "È collegato un solo schermo",
            "Es ist nur ein Bildschirm angeschlossen",
            "Un seul écran est connecté",
            "Solo hay una pantalla conectada",
            "Подключён только один экран",
            "Apenas uma tela está conectada"
        ),
        TextKey::AiDisplayDetail => t7!(
            "{} · {}×{}",
            "{} · {}×{}",
            "{} · {}×{}",
            "{} · {}×{}",
            "{} · {}×{}",
            "{} · {}×{}",
            "{} · {}×{}"
        ),
        TextKey::AiDisplayFailed => t7!(
            "2 台目の画面を切り替えられません：{}",
            "Impossibile attivare il secondo schermo: {}",
            "Der zweite Bildschirm konnte nicht aktiviert werden: {}",
            "Impossible d’activer le second écran : {}",
            "No se pudo activar la segunda pantalla: {}",
            "Не удалось включить второй экран: {}",
            "Não foi possível ativar a segunda tela: {}"
        ),
        TextKey::AiUndoHint => t7!(
            "この操作は取り消せます",
            "Questa azione può essere annullata",
            "Diese Aktion kann rückgängig gemacht werden",
            "Cette action peut être annulée",
            "Esta acción se puede deshacer",
            "Это действие можно отменить",
            "Esta ação pode ser desfeita"
        ),
        TextKey::AiUndoUnavailable => t7!(
            "取り消せる記録がないか、期限切れです",
            "Nessuna azione da annullare, o il record è scaduto",
            "Nichts rückgängig zu machen; der Eintrag fehlt oder ist abgelaufen",
            "Rien à annuler ; l’enregistrement manque ou a expiré",
            "No hay nada que deshacer; el registro falta o caducó",
            "Отменять нечего: запись отсутствует или устарела",
            "Nada para desfazer; o registro sumiu ou expirou"
        ),
        TextKey::AiUndoPartial => t7!(
            "取り消しが完了しませんでした：{}",
            "Annullamento incompleto: {}",
            "Rückgängig nicht abgeschlossen: {}",
            "Annulation incomplète : {}",
            "Deshacer no terminó: {}",
            "Отмена не завершена: {}",
            "Desfazer não terminou: {}"
        ),
        TextKey::AiRollbackFailed => t7!(
            "キャンセル時に復元できませんでした：{}",
            "Impossibile ripristinare durante l’annullamento: {}",
            "Beim Abbrechen konnte nicht wiederhergestellt werden: {}",
            "Impossible de restaurer lors de l’annulation : {}",
            "No se pudo restaurar al cancelar: {}",
            "Не удалось восстановить при отмене: {}",
            "Não foi possível restaurar ao cancelar: {}"
        ),
        TextKey::AiCancelRestored => t7!(
            "キャンセルし、{} 件を元に戻しました",
            "Annullato; {} azioni ripristinate",
            "Abgebrochen; {} Aktionen wiederhergestellt",
            "Annulé ; {} actions restaurées",
            "Cancelado; {} acciones restauradas",
            "Отменено; восстановлено действий: {}",
            "Cancelado; {} ações restauradas"
        ),
        TextKey::AiControlUnavailable => t7!(
            "デスクトップ制御サービスに接続できません",
            "Impossibile raggiungere il servizio di controllo del desktop",
            "Der Desktop-Steuerdienst ist nicht erreichbar",
            "Impossible de joindre le service de contrôle du bureau",
            "No se pudo contactar con el servicio de control del escritorio",
            "Не удалось связаться со службой управления рабочим столом",
            "Não foi possível contatar o serviço de controle da área de trabalho"
        ),
        TextKey::AiControlRejected => t7!(
            "デスクトップ制御サービスが拒否しました：{}",
            "Il servizio di controllo ha rifiutato: {}",
            "Der Desktop-Steuerdienst hat abgelehnt: {}",
            "Le service de contrôle a refusé : {}",
            "El servicio de control rechazó: {}",
            "Служба управления отказала: {}",
            "O serviço de controle recusou: {}"
        ),
        TextKey::AiCancelRequested => t7!(
            "キャンセルを要求しました",
            "Annullamento richiesto",
            "Abbruch angefordert",
            "Annulation demandée",
            "Cancelación solicitada",
            "Запрошена отмена",
            "Cancelamento solicitado"
        ),
        TextKey::AiUndoRestored => t7!(
            "{} 件を元に戻しました",
            "{} azioni ripristinate",
            "{} Aktionen wiederhergestellt",
            "{} actions restaurées",
            "{} acciones restauradas",
            "Восстановлено действий: {}",
            "{} ações restauradas"
        ),
        _ => [None; 7],
    }
}

pub fn text(language: Language, key: TextKey) -> &'static str {
    let (zh, en) = pair(key);
    let raw = match language {
        Language::ZhCn => zh,
        Language::En => en,
        other => {
            let index = other.index().saturating_sub(2);
            extra(key)[index].unwrap_or(en)
        }
    };
    pseudo_text(raw)
}

/// The language the current process renders. Set once at startup and again
/// when the settings file changes.
static CURRENT: AtomicU8 = AtomicU8::new(0);

pub fn set_language(language: Language) {
    CURRENT.store(language.index() as u8, Ordering::Relaxed);
}

pub fn language() -> Language {
    Language::ALL
        .get(CURRENT.load(Ordering::Relaxed) as usize)
        .copied()
        .unwrap_or(Language::ZhCn)
}

/// Environment variable that turns on pseudo-localization: `en-XA`.
pub const PSEUDO_LOCALE_ENV: &str = "AURORA_PSEUDO_LOCALE";

/// The pseudo-localization state. `PSEUDO_UNKNOWN` is "not read yet", so a
/// process that never asks behaves exactly as before and the environment is
/// read lazily.
const PSEUDO_UNKNOWN: u8 = 0;
const PSEUDO_OFF: u8 = 1;
const PSEUDO_ON: u8 = 2;
static PSEUDO_LOCALE: AtomicU8 = AtomicU8::new(PSEUDO_UNKNOWN);

/// Whether this process renders pseudo-localized en-XA text.
///
/// en-XA is deliberately **not** a [`Language`]: the process language is
/// stored as an index into [`Language::ALL`], so a variant outside that array
/// would fall back to index 0 (Simplified Chinese) and the extra catalogue
/// would select the wrong row. The flag instead rewrites whatever text the
/// real language produced, leaving [`language`] and [`Language::index`]
/// untouched. Turn it on with `AURORA_PSEUDO_LOCALE=en-XA`.
pub fn pseudo_locale() -> bool {
    match PSEUDO_LOCALE.load(Ordering::Relaxed) {
        PSEUDO_ON => true,
        PSEUDO_OFF => false,
        _ => {
            let enabled = std::env::var(PSEUDO_LOCALE_ENV)
                .map(|value| value.eq_ignore_ascii_case("en-XA"))
                .unwrap_or(false);
            PSEUDO_LOCALE.store(
                if enabled { PSEUDO_ON } else { PSEUDO_OFF },
                Ordering::Relaxed,
            );
            enabled
        }
    }
}

/// Force the pseudo-localization mode, ignoring the environment.
///
/// The QA harness and the unit tests use this; production processes only read
/// [`PSEUDO_LOCALE_ENV`].
pub fn set_pseudo_locale(enabled: bool) {
    PSEUDO_LOCALE.store(
        if enabled { PSEUDO_ON } else { PSEUDO_OFF },
        Ordering::Relaxed,
    );
}

/// Pseudo-localize a catalogue string, cached and leaked once per entry.
///
/// The catalogue is a fixed set of `&'static str`, so caching the rewritten
/// string keeps [`t`]'s `&'static str` signature (hundreds of draw calls
/// depend on it) without allocating a new string every frame. The cache is
/// bounded by the number of distinct catalogue entries, and in a normal build
/// this function is a single relaxed atomic load.
pub fn pseudo_text(text: &'static str) -> &'static str {
    if !pseudo_locale() {
        return text;
    }
    let mut cache = pseudo_cache()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if let Some(done) = cache.get(text) {
        return done;
    }
    let done: &'static str = Box::leak(pseudo_expand(text).into_boxed_str());
    cache.insert(text, done);
    done
}

/// Pseudo-localize a string built at runtime (dates, formatted status lines).
pub fn pseudo_string(text: &str) -> String {
    if pseudo_locale() {
        pseudo_expand(text)
    } else {
        text.to_string()
    }
}

fn pseudo_cache() -> &'static Mutex<HashMap<&'static str, &'static str>> {
    static CACHE: OnceLock<Mutex<HashMap<&'static str, &'static str>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Accent every ASCII letter and append `·` dots worth ~40 % of the word.
///
/// This mirrors the design delivery's `pseudo()` (`shell-states.html` §`XA_MAP`
/// and `pseudo`): a token with no Latin letter (numbers, CJK, punctuation) is
/// left alone; a token that had a letter replaced grows by
/// `max(1, round(len * 0.4))` middle dots. Unlike the browser reference it
/// protects `{...}` placeholders, so `{count}` and `{}` reach [`fill`]
/// intact.
fn pseudo_expand(text: &str) -> String {
    // Braces are ASCII, so scanning bytes is safe even in UTF-8: a
    // continuation byte is never `b'{'`, and slicing only happens at a brace.
    let bytes = text.as_bytes();
    let mut out = String::with_capacity(text.len() * 2);
    let mut plain_start = 0;
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'{'
            && let Some(offset) = text[index..].find('}')
        {
            let end = index + offset + 1;
            out.push_str(&pseudo_plain(&text[plain_start..index]));
            out.push_str(&text[index..end]);
            index = end;
            plain_start = end;
            continue;
        }
        index += 1;
    }
    out.push_str(&pseudo_plain(&text[plain_start..]));
    out
}

/// Pseudo-localize one run of text that contains no `{...}` placeholders.
fn pseudo_plain(text: &str) -> String {
    let mut out = String::with_capacity(text.len() * 2);
    let mut word = String::new();
    for character in text.chars() {
        if character.is_whitespace() {
            push_pseudo_word(&mut out, &word);
            word.clear();
            out.push(character);
        } else {
            word.push(character);
        }
    }
    push_pseudo_word(&mut out, &word);
    out
}

fn push_pseudo_word(out: &mut String, word: &str) {
    if !word.is_empty() && word.chars().any(|c| c.is_ascii_alphabetic()) {
        let mut accented = String::with_capacity(word.len() * 2);
        for character in word.chars() {
            accented.push(xa_char(character));
        }
        let dots = ((accented.chars().count() as f32) * 0.4).round().max(1.0) as usize;
        out.push_str(&accented);
        for _ in 0..dots {
            out.push('·');
        }
    } else {
        out.push_str(word);
    }
}

/// One ASCII letter to its accented en-XA equivalent.
///
/// The mapping is the design delivery's `XA_MAP` verbatim; both cases are
/// covered because a heading's capital letter must stay a capital.
fn xa_char(character: char) -> char {
    match character {
        'a' => 'á',
        'b' => 'ƀ',
        'c' => 'ç',
        'd' => 'ð',
        'e' => 'é',
        'f' => 'ƒ',
        'g' => 'ĝ',
        'h' => 'ĥ',
        'i' => 'í',
        'j' => 'ĵ',
        'k' => 'ķ',
        'l' => 'ļ',
        'm' => 'ɱ',
        'n' => 'ñ',
        'o' => 'ó',
        'p' => 'þ',
        'q' => 'œ',
        'r' => 'ŕ',
        's' => 'š',
        't' => 'ţ',
        'u' => 'ú',
        'v' => 'ṽ',
        'w' => 'ŵ',
        'x' => 'ẋ',
        'y' => 'ý',
        'z' => 'ž',
        'A' => 'Á',
        'B' => 'Ɓ',
        'C' => 'Ç',
        'D' => 'Ð',
        'E' => 'É',
        'F' => 'Ƒ',
        'G' => 'Ĝ',
        'H' => 'Ĥ',
        'I' => 'Í',
        'J' => 'Ĵ',
        'K' => 'Ķ',
        'L' => 'Ļ',
        'M' => 'Ṁ',
        'N' => 'Ñ',
        'O' => 'Ó',
        'P' => 'Þ',
        'Q' => 'Œ',
        'R' => 'Ŕ',
        'S' => 'Š',
        'T' => 'Ţ',
        'U' => 'Ú',
        'V' => 'Ṽ',
        'W' => 'Ŵ',
        'X' => 'Ẋ',
        'Y' => 'Ý',
        'Z' => 'Ž',
        other => other,
    }
}

/// The current language's string for `key`.
pub fn t(key: TextKey) -> &'static str {
    text(language(), key)
}

/// `key` with one `{}` replaced.
/// Some Chinese AI chips use the shorter labels in the drawer prototype.
/// Keep their full prompts available to the planner through `t`.
pub fn ai_chip_label(prompt: TextKey) -> &'static str {
    if language() == Language::ZhCn {
        match prompt {
            TextKey::AiSuggestionArchive => return "整理下载文件夹",
            TextKey::AiSuggestionScreenshot => return "截屏并标注",
            TextKey::AiSuggestionSummarize => return "总结文件夹",
            TextKey::AiSuggestionDuplicates => return "查找重复文件",
            TextKey::AiSuggestionOrganize => return "按类型整理",
            _ => {}
        }
    }
    t(prompt)
}

pub fn one(key: TextKey, value: impl std::fmt::Display) -> String {
    fill(key, &[value.to_string()])
}

/// `key` with two `{}` replaced, left to right.
pub fn two(key: TextKey, first: impl std::fmt::Display, second: impl std::fmt::Display) -> String {
    fill(key, &[first.to_string(), second.to_string()])
}

/// `key` with three `{}` replaced, left to right.
pub fn three(
    key: TextKey,
    first: impl std::fmt::Display,
    second: impl std::fmt::Display,
    third: impl std::fmt::Display,
) -> String {
    fill(
        key,
        &[first.to_string(), second.to_string(), third.to_string()],
    )
}

/// `key` followed by an error's own message, with the language's colon.
pub fn error(key: TextKey, error: impl std::fmt::Display) -> String {
    let separator = match language() {
        Language::ZhCn | Language::Ja => "：",
        _ => ": ",
    };
    format!("{}{separator}{error}", t(key))
}

fn fill(key: TextKey, values: &[String]) -> String {
    fill_template(t(key), values)
}

/// Replace `{}` placeholders left to right in an already-localized template.
///
/// Shared with the per-surface app catalogues in [`crate::i18n_apps`], so both
/// catalogue families fill values the same way (and neither re-runs the
/// pseudo-locale transform on the inserted value).
pub(crate) fn fill_template(template: &str, values: &[String]) -> String {
    let mut parts = template.split("{}");
    let mut out = String::new();
    if let Some(first) = parts.next() {
        out.push_str(first);
    }
    for (index, part) in parts.enumerate() {
        if let Some(value) = values.get(index) {
            out.push_str(value);
        }
        out.push_str(part);
    }
    out
}

/// A compact relative timestamp: "刚刚", "12 分钟前" / "just now", "12 min ago".
pub fn relative_time(seconds: u64) -> String {
    let line = match language() {
        Language::ZhCn => match seconds {
            0..=59 => "刚刚".to_string(),
            60..=3599 => format!("{} 分钟前", seconds / 60),
            3600..=86399 => format!("{} 小时前", seconds / 3600),
            _ => format!("{} 天前", seconds / 86400),
        },
        Language::En => match seconds {
            0..=59 => "just now".to_string(),
            60..=3599 => {
                let minutes = seconds / 60;
                if minutes == 1 {
                    "1 min ago".to_string()
                } else {
                    format!("{minutes} min ago")
                }
            }
            3600..=86399 => {
                let hours = seconds / 3600;
                if hours == 1 {
                    "1 hr ago".to_string()
                } else {
                    format!("{hours} hr ago")
                }
            }
            _ => {
                let days = seconds / 86400;
                if days == 1 {
                    "1 day ago".to_string()
                } else {
                    format!("{days} days ago")
                }
            }
        },
        Language::Ja => match seconds {
            0..=59 => "たった今".to_string(),
            60..=3599 => format!("{} 分前", seconds / 60),
            3600..=86399 => format!("{} 時間前", seconds / 3600),
            _ => format!("{} 日前", seconds / 86400),
        },
        Language::It => match seconds {
            0..=59 => "proprio ora".to_string(),
            60..=3599 => format!("{} min fa", seconds / 60),
            3600..=86399 => format!("{} h fa", seconds / 3600),
            _ => format!("{} giorni fa", seconds / 86400),
        },
        Language::De => match seconds {
            0..=59 => "gerade eben".to_string(),
            60..=3599 => format!("vor {} Min.", seconds / 60),
            3600..=86399 => format!("vor {} Std.", seconds / 3600),
            _ => format!("vor {} Tagen", seconds / 86400),
        },
        Language::Fr => match seconds {
            0..=59 => "à l’instant".to_string(),
            60..=3599 => format!("il y a {} min", seconds / 60),
            3600..=86399 => format!("il y a {} h", seconds / 3600),
            _ => format!("il y a {} j", seconds / 86400),
        },
        Language::Es => match seconds {
            0..=59 => "ahora mismo".to_string(),
            60..=3599 => format!("hace {} min", seconds / 60),
            3600..=86399 => format!("hace {} h", seconds / 3600),
            _ => format!("hace {} d", seconds / 86400),
        },
        Language::Ru => match seconds {
            0..=59 => "только что".to_string(),
            60..=3599 => format!("{} мин назад", seconds / 60),
            3600..=86399 => format!("{} ч назад", seconds / 3600),
            _ => format!("{} дн. назад", seconds / 86400),
        },
        Language::PtBr => match seconds {
            0..=59 => "agora mesmo".to_string(),
            60..=3599 => format!("há {} min", seconds / 60),
            3600..=86399 => format!("há {} h", seconds / 3600),
            _ => format!("há {} dias", seconds / 86400),
        },
    };
    pseudo_string(&line)
}

const WEEKDAYS_SHORT: [[&str; 7]; 9] = [
    ["周一", "周二", "周三", "周四", "周五", "周六", "周日"],
    ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"],
    ["月", "火", "水", "木", "金", "土", "日"],
    ["lun", "mar", "mer", "gio", "ven", "sab", "dom"],
    ["Mo.", "Di.", "Mi.", "Do.", "Fr.", "Sa.", "So."],
    ["lun.", "mar.", "mer.", "jeu.", "ven.", "sam.", "dim."],
    ["lun", "mar", "mié", "jue", "vie", "sáb", "dom"],
    ["пн", "вт", "ср", "чт", "пт", "сб", "вс"],
    ["seg", "ter", "qua", "qui", "sex", "sáb.", "dom"],
];

const WEEKDAYS_LONG: [[&str; 7]; 9] = [
    [
        "星期一",
        "星期二",
        "星期三",
        "星期四",
        "星期五",
        "星期六",
        "星期日",
    ],
    [
        "Monday",
        "Tuesday",
        "Wednesday",
        "Thursday",
        "Friday",
        "Saturday",
        "Sunday",
    ],
    [
        "月曜日",
        "火曜日",
        "水曜日",
        "木曜日",
        "金曜日",
        "土曜日",
        "日曜日",
    ],
    [
        "lunedì",
        "martedì",
        "mercoledì",
        "giovedì",
        "venerdì",
        "sabato",
        "domenica",
    ],
    [
        "Montag",
        "Dienstag",
        "Mittwoch",
        "Donnerstag",
        "Freitag",
        "Samstag",
        "Sonntag",
    ],
    [
        "lundi", "mardi", "mercredi", "jeudi", "vendredi", "samedi", "dimanche",
    ],
    [
        "lunes",
        "martes",
        "miércoles",
        "jueves",
        "viernes",
        "sábado",
        "domingo",
    ],
    [
        "понедельник",
        "вторник",
        "среда",
        "четверг",
        "пятница",
        "суббота",
        "воскресенье",
    ],
    [
        "segunda-feira",
        "terça-feira",
        "quarta-feira",
        "quinta-feira",
        "sexta-feira",
        "sábado",
        "domingo",
    ],
];

const MONTHS: [[&str; 12]; 9] = [
    [
        "1 月", "2 月", "3 月", "4 月", "5 月", "6 月", "7 月", "8 月", "9 月", "10 月", "11 月",
        "12 月",
    ],
    [
        "January",
        "February",
        "March",
        "April",
        "May",
        "June",
        "July",
        "August",
        "September",
        "October",
        "November",
        "December",
    ],
    [
        "1月", "2月", "3月", "4月", "5月", "6月", "7月", "8月", "9月", "10月", "11月", "12月",
    ],
    [
        "gennaio",
        "febbraio",
        "marzo",
        "aprile",
        "maggio",
        "giugno",
        "luglio",
        "agosto",
        "settembre",
        "ottobre",
        "novembre",
        "dicembre",
    ],
    [
        "Januar",
        "Februar",
        "März",
        "April",
        "Mai",
        "Juni",
        "Juli",
        "August",
        "September",
        "Oktober",
        "November",
        "Dezember",
    ],
    [
        "janvier",
        "février",
        "mars",
        "avril",
        "mai",
        "juin",
        "juillet",
        "août",
        "septembre",
        "octobre",
        "novembre",
        "décembre",
    ],
    [
        "enero",
        "febrero",
        "marzo",
        "abril",
        "mayo",
        "junio",
        "julio",
        "agosto",
        "septiembre",
        "octubre",
        "noviembre",
        "diciembre",
    ],
    [
        "Январь",
        "Февраль",
        "Март",
        "Апрель",
        "Май",
        "Июнь",
        "Июль",
        "Август",
        "Сентябрь",
        "Октябрь",
        "Ноябрь",
        "Декабрь",
    ],
    [
        "janeiro",
        "fevereiro",
        "março",
        "abril",
        "maio",
        "junho",
        "julho",
        "agosto",
        "setembro",
        "outubro",
        "novembro",
        "dezembro",
    ],
];

const MONTHS_GENITIVE_RU: [&str; 12] = [
    "января",
    "февраля",
    "марта",
    "апреля",
    "мая",
    "июня",
    "июля",
    "августа",
    "сентября",
    "октября",
    "ноября",
    "декабря",
];

/// Short month names for the ribbon's date line.
///
/// The delivery fixes the shape per language (`localization.md` §5): English
/// drops to `Dec`, German keeps the abbreviation period (`Dez.`), Romance
/// languages use their lowercase short form, and Russian needs the genitive
/// stem because the day follows it (`5 дек.`). Chinese and Japanese render
/// `12月` directly and never read this table.
const MONTHS_SHORT: [[&str; 12]; 9] = [
    [
        "1月", "2月", "3月", "4月", "5月", "6月", "7月", "8月", "9月", "10月", "11月", "12月",
    ],
    [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ],
    [
        "1月", "2月", "3月", "4月", "5月", "6月", "7月", "8月", "9月", "10月", "11月", "12月",
    ],
    [
        "gen", "feb", "mar", "apr", "mag", "giu", "lug", "ago", "set", "ott", "nov", "dic",
    ],
    [
        "Jan.", "Feb.", "März", "Apr.", "Mai", "Juni", "Juli", "Aug.", "Sept.", "Okt.", "Nov.",
        "Dez.",
    ],
    [
        "janv.", "févr.", "mars", "avr.", "mai", "juin", "juil.", "août", "sept.", "oct.", "nov.",
        "déc.",
    ],
    [
        "ene", "feb", "mar", "abr", "may", "jun", "jul", "ago", "sep", "oct", "nov", "dic",
    ],
    [
        "янв.",
        "февр.",
        "мар.",
        "апр.",
        "мая",
        "июня",
        "июля",
        "авг.",
        "сент.",
        "окт.",
        "нояб.",
        "дек.",
    ],
    [
        "jan.", "fev.", "mar.", "abr.", "mai.", "jun.", "jul.", "ago.", "set.", "out.", "nov.",
        "dez.",
    ],
];

fn month_name(language: Language, month: u32) -> &'static str {
    MONTHS[language.index()][(month.clamp(1, 12) - 1) as usize]
}

fn month_short(language: Language, month: u32) -> &'static str {
    MONTHS_SHORT[language.index()][(month.clamp(1, 12) - 1) as usize]
}

fn month_genitive(language: Language, month: u32) -> &'static str {
    if language == Language::Ru {
        MONTHS_GENITIVE_RU[(month.clamp(1, 12) - 1) as usize]
    } else {
        month_name(language, month)
    }
}

/// The short weekday name, Monday = 0.
pub fn weekday_short(index: usize) -> &'static str {
    WEEKDAYS_SHORT[language().index()][index % 7]
}

/// The full weekday name, Monday = 0.
pub fn weekday_long(index: usize) -> &'static str {
    WEEKDAYS_LONG[language().index()][index % 7]
}

/// The ribbon's short date line, shaped per `localization.md` §5:
/// "12月5日 周六" / "Sat, Dec 5" / "Sa., 5. Dez." / "sáb., 5 de dez.".
pub fn month_day(month: u32, day: u32, weekday: usize) -> String {
    let language = language();
    let month_text = month_short(language, month);
    let week = weekday_short(weekday);
    let line = match language {
        Language::ZhCn => format!("{month}月{day}日 {week}"),
        Language::En => format!("{week}, {month_text} {day}"),
        Language::Ja => format!("{month}月{day}日({week})"),
        Language::It => format!("{week} {day} {month_text}"),
        Language::De => format!("{week}, {day}. {month_text}"),
        Language::Fr => format!("{week} {day} {month_text}"),
        Language::Es => format!("{week}, {day} {month_text}"),
        Language::Ru => format!("{week}, {day} {month_text}"),
        Language::PtBr => format!("{week}, {day} de {month_text}"),
    };
    pseudo_string(&line)
}

/// The calendar's heading: "2026 年 12 月" / "December 2026".
///
/// The month is the nominative form here; Russian switches to the genitive
/// only when a day follows it in [`month_day`] and [`lock_date`].
pub fn month_year(year: i32, month: u32) -> String {
    let language = language();
    let line = match language {
        Language::ZhCn => format!("{year} 年 {month} 月"),
        Language::Ja => format!("{year}年{month}月"),
        Language::It => format!("{} {year}", month_name(language, month)),
        Language::Es | Language::PtBr => {
            format!("{} de {year}", month_name(language, month))
        }
        _ => format!("{} {year}", month_name(language, month)),
    };
    pseudo_string(&line)
}

/// greeter.html .greeter-date. Only the session owner's lock carries the
/// locked suffix. The public login screen has no session to unlock yet.
pub fn greeter_date(month: u32, day: u32, weekday: usize, locked: bool) -> String {
    let locale = language();
    let name = month_name(locale, month);
    let week = weekday_long(weekday);
    let mut date = match locale {
        Language::ZhCn => format!("{month}月{day}日 {week}"),
        Language::Ja => format!("{month}月{day}日（{}）", weekday_short(weekday)),
        Language::En => format!("{week}, {name} {day}"),
        Language::It => format!("{week} {day} {name}"),
        Language::De => format!("{week}, {day}. {name}"),
        Language::Fr => format!("{week} {day} {name}"),
        Language::Es | Language::PtBr => format!("{week}, {day} de {name}"),
        Language::Ru => format!("{week}, {day} {}", month_genitive(locale, month)),
    };
    if locked {
        date.push_str(" · ");
        date.push_str(t(TextKey::Locked));
    }
    pseudo_string(&date)
}

/// The lock screen's date line with the year:
/// "2026年12月5日 星期六 · 已锁定" / "Saturday, December 5, 2026 · Locked".
///
/// Japanese uses the short weekday inside full-width parentheses
/// (`2026年12月5日（土）`), the one place the delivery asks for `（）`; the
/// ribbon keeps the half-width `(土)` of the compact form.
pub fn lock_date(year: i32, month: u32, day: u32, weekday: usize) -> String {
    let language = language();
    let month_text = month_name(language, month);
    let locked = t(TextKey::Locked);
    let line = match language {
        Language::ZhCn => {
            format!(
                "{year}年{month}月{day}日 {} · {locked}",
                weekday_long(weekday)
            )
        }
        Language::En => format!(
            "{}, {month_text} {day}, {year} · {locked}",
            weekday_long(weekday)
        ),
        Language::Ja => format!(
            "{year}年{month}月{day}日（{}） · {locked}",
            weekday_short(weekday)
        ),
        Language::It => format!(
            "{} {day} {month_text} {year} · {locked}",
            weekday_long(weekday)
        ),
        Language::De => format!(
            "{}, {day}. {month_text} {year} · {locked}",
            weekday_long(weekday)
        ),
        Language::Fr => format!(
            "{} {day} {month_text} {year} · {locked}",
            weekday_long(weekday)
        ),
        Language::Es => format!(
            "{}, {day} de {month_text} de {year} · {locked}",
            weekday_long(weekday)
        ),
        Language::Ru => format!(
            "{}, {day} {} {year} · {locked}",
            weekday_long(weekday),
            month_genitive(language, month)
        ),
        Language::PtBr => format!(
            "{}, {day} de {month_text} de {year} · {locked}",
            weekday_long(weekday)
        ),
    };
    pseudo_string(&line)
}

/// The calendar footer's date: "今天：12 月 4 日" / "Oggi: 5 dicembre".
///
/// The delivery only fixes the Italian cell (`localization.md` §5); the other
/// languages keep the wording the shell already shipped.
pub fn today_date(month: u32, day: u32) -> String {
    let language = language();
    let line = match language {
        Language::ZhCn => format!("今天：{month} 月 {day} 日"),
        Language::En => format!("Today: {} {day}", month_name(language, month)),
        Language::Ja => format!("今日：{month}月{day}日"),
        Language::It => format!("Oggi: {day} {}", month_name(language, month)),
        Language::De => format!("Heute: {day}. {}", month_name(language, month)),
        Language::Fr => format!("Aujourd’hui : {day} {}", month_name(language, month)),
        Language::Es => format!("Hoy: {day} de {}", month_name(language, month)),
        Language::Ru => format!("Сегодня: {day} {}", month_genitive(language, month)),
        Language::PtBr => format!("Hoje: {day} de {}", month_name(language, month)),
    };
    pseudo_string(&line)
}

/// The localised label of a settings page.
pub fn page_label(id: crate::pages::PageId) -> &'static str {
    use crate::pages::PageId;
    t(match id {
        PageId::Drivers => {
            return [
                "驱动",
                "Drivers",
                "ドライバー",
                "Driver",
                "Treiber",
                "Pilotes",
                "Controladores",
                "Драйверы",
                "Drivers",
            ][language().index()];
        }
        PageId::Startup => {
            return [
                "开机启动项",
                "Startup Apps",
                "自動起動アプリ",
                "Avvio automatico",
                "Autostart",
                "Applications au démarrage",
                "Aplicaciones de inicio",
                "Автозапуск",
                "Aplicativos de inicialização",
            ][language().index()];
        }
        PageId::Storage => {
            return [
                "存储空间",
                "Storage",
                "ストレージ",
                "Archiviazione",
                "Speicher",
                "Stockage",
                "Almacenamiento",
                "Хранилище",
                "Armazenamento",
            ][language().index()];
        }
        PageId::Printers => {
            return [
                "打印机",
                "Printers",
                "プリンター",
                "Stampanti",
                "Drucker",
                "Imprimantes",
                "Impresoras",
                "Принтеры",
                "Impressoras",
            ][language().index()];
        }
        PageId::Accessibility => {
            return crate::i18n_apps::settings::t(crate::i18n_apps::settings::Key::Accessibility);
        }
        PageId::Appearance => TextKey::PageAppearanceLabel,
        PageId::Wallpaper => TextKey::PageWallpaperLabel,
        PageId::Lock => TextKey::PageLockLabel,
        PageId::Accounts => {
            return crate::i18n_apps::settings::t(crate::i18n_apps::settings::Key::Accounts);
        }
        PageId::Display => TextKey::PageDisplayLabel,
        PageId::Pointer => TextKey::PagePointerLabel,
        PageId::Sound => TextKey::PageSoundLabel,
        PageId::Power => TextKey::PagePowerLabel,
        PageId::Updates => TextKey::PageUpdatesLabel,
        PageId::Network => TextKey::PageNetworkLabel,
        PageId::Bluetooth => TextKey::PageBluetoothLabel,
        PageId::Permissions => TextKey::PagePermissionsLabel,
        PageId::Defaults => TextKey::PageDefaultsLabel,
        PageId::About => TextKey::PageAboutLabel,
        PageId::Language => TextKey::PageLanguageLabel,
    })
}

/// The localised heading of a settings page.
pub fn page_title(id: crate::pages::PageId) -> &'static str {
    use crate::pages::PageId;
    t(match id {
        PageId::Accessibility => return page_label(id),
        PageId::Appearance => TextKey::PageAppearanceTitle,
        PageId::Wallpaper => TextKey::PageWallpaperTitle,
        PageId::Lock => TextKey::PageLockTitle,
        PageId::Accounts => return page_label(id),
        PageId::Drivers | PageId::Startup | PageId::Storage | PageId::Printers => {
            return page_label(id);
        }
        PageId::Display => TextKey::PageDisplayTitle,
        PageId::Pointer => TextKey::PagePointerTitle,
        PageId::Sound => TextKey::PageSoundTitle,
        PageId::Power => TextKey::PagePowerTitle,
        PageId::Updates => TextKey::PageUpdatesTitle,
        PageId::Network => TextKey::PageNetworkTitle,
        PageId::Bluetooth => TextKey::PageBluetoothTitle,
        PageId::Permissions => TextKey::PagePermissionsTitle,
        PageId::Defaults => TextKey::PageDefaultsTitle,
        PageId::About => TextKey::PageAboutTitle,
        PageId::Language => TextKey::PageLanguageTitle,
    })
}

pub fn page_subtitle(id: crate::pages::PageId) -> &'static str {
    use crate::pages::PageId;
    t(match id {
        PageId::Drivers => {
            return hardware_copy(
                "查看当前绑定的图形驱动和 Aurora 镜像选项。",
                "View bound graphics drivers and Aurora image options.",
            );
        }
        PageId::Printers => {
            return hardware_copy(
                "管理 CUPS 队列，设置默认打印机并打印测试页。",
                "Manage CUPS queues, choose a default printer and print a test page.",
            );
        }
        PageId::Startup => {
            return hardware_copy(
                "管理当前账户登录桌面时运行的应用。",
                "Manage applications that start when you sign in.",
            );
        }
        PageId::Storage => {
            return hardware_copy(
                "查看系统和用户存储的容量。",
                "Check system and user storage capacity.",
            );
        }
        PageId::Accessibility => return "",
        PageId::Appearance => TextKey::PageAppearanceSubtitle,
        PageId::Wallpaper => TextKey::PageWallpaperSubtitle,
        PageId::Lock => TextKey::PageLockSubtitle,
        PageId::Accounts => {
            return crate::i18n_apps::settings::t(
                crate::i18n_apps::settings::Key::AccountsSubtitle,
            );
        }
        PageId::Display => TextKey::PageDisplaySubtitle,
        PageId::Pointer => TextKey::PagePointerSubtitle,
        PageId::Sound => TextKey::PageSoundSubtitle,
        PageId::Power => TextKey::PagePowerSubtitle,
        PageId::Updates => TextKey::PageUpdatesSubtitle,
        PageId::Network => TextKey::PageNetworkSubtitle,
        PageId::Bluetooth => TextKey::PageBluetoothSubtitle,
        PageId::Permissions => TextKey::PagePermissionsSubtitle,
        PageId::Defaults => TextKey::PageDefaultsSubtitle,
        PageId::About => TextKey::PageAboutSubtitle,
        PageId::Language => TextKey::PageLanguageSubtitle,
    })
}

pub fn hardware_copy(chinese: &'static str, english: &'static str) -> &'static str {
    if language() == Language::ZhCn {
        chinese
    } else {
        english
    }
}

pub fn group_label(group: usize) -> &'static str {
    match group {
        0 => t(TextKey::GroupPersonal),
        1 => t(TextKey::GroupSystem),
        2 => t(TextKey::GroupConnection),
        3 => t(TextKey::GroupSecurity),
        _ => t(TextKey::GroupAbout),
    }
}

/// Serializes tests that mutate the process-wide language or pseudo mode.
///
/// The state is global by design (every draw call reads it), so a test that
/// switches it must not run beside another one. The app catalogues in
/// [`crate::i18n_apps`] take the same lock.
#[cfg(test)]
pub(crate) static TEST_LOCK: Mutex<()> = Mutex::new(());

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_key_has_two_non_empty_languages() {
        let mut seen = std::collections::HashSet::new();
        for key in ALL_KEYS {
            assert!(seen.insert(*key), "{key:?} is listed twice");
            let (zh, en) = pair(*key);
            assert!(!zh.trim().is_empty(), "{key:?} has no Chinese text");
            assert!(!en.trim().is_empty(), "{key:?} has no English text");
        }
        // The catalogue is small enough to count; this catches a key that was
        // added to `TextKey` but forgotten in `ALL_KEYS` (the exhaustive match
        // in `pair` cannot).
        assert_eq!(ALL_KEYS.len(), 276, "a key is missing from ALL_KEYS");
        // The nine-language contract: every key has its seven extra strings.
        for key in ALL_KEYS {
            for (index, text) in extra(*key).iter().enumerate() {
                assert!(
                    text.is_some(),
                    "{key:?} has no translation for extra language {index}"
                );
            }
        }
    }

    #[test]
    fn placeholders_are_filled_in_order() {
        let _guard = TEST_LOCK
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        set_language(Language::ZhCn);
        assert_eq!(
            one(TextKey::LauncherAppCount, 12),
            "共 12 个",
            "a single placeholder takes the count"
        );
        assert_eq!(
            three(TextKey::AiStepsDone, 1, 3, "打开文件"),
            "已完成 1 / 3 步 · 打开文件"
        );
        set_language(Language::En);
        assert_eq!(one(TextKey::LauncherAppCount, 12), "12 apps");
        assert_eq!(
            three(TextKey::AiStepsDone, 1, 3, "Open file"),
            "1 of 3 steps done · Open file"
        );
        assert_eq!(
            error(TextKey::AiPlanFailed, "socket closed"),
            "Could not request an AI plan: socket closed"
        );
        set_language(Language::ZhCn);
        assert_eq!(
            error(TextKey::AiPlanFailed, "socket closed"),
            "无法请求 AI 计划：socket closed"
        );
    }

    #[test]
    fn dates_follow_the_interface_language() {
        let _guard = TEST_LOCK
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        set_pseudo_locale(false);
        set_language(Language::ZhCn);
        assert_eq!(relative_time(10), "刚刚");
        assert_eq!(relative_time(90), "1 分钟前");
        assert_eq!(relative_time(7200), "2 小时前");
        assert_eq!(weekday_short(4), "周五");
        assert_eq!(month_day(12, 5, 5), "12月5日 周六");
        assert_eq!(month_year(2026, 12), "2026 年 12 月");
        assert_eq!(today_date(12, 5), "今天：12 月 5 日");
        assert_eq!(lock_date(2026, 12, 5, 5), "2026年12月5日 星期六 · 已锁定");
        set_language(Language::En);
        assert_eq!(relative_time(10), "just now");
        assert_eq!(relative_time(90), "1 min ago");
        assert_eq!(relative_time(7200), "2 hr ago");
        assert_eq!(relative_time(86400), "1 day ago");
        assert_eq!(weekday_short(5), "Sat");
        assert_eq!(month_day(12, 5, 5), "Sat, Dec 5");
        assert_eq!(month_year(2026, 12), "December 2026");
        assert_eq!(today_date(12, 5), "Today: December 5");
        assert_eq!(
            lock_date(2026, 12, 5, 5),
            "Saturday, December 5, 2026 · Locked"
        );
        set_language(Language::ZhCn);
    }

    /// The delivery's date table (`localization.md` §5), one row per language.
    ///
    /// Year 2026, month 12, day 5 is a Saturday, so the weekday index (Monday
    /// = 0) is 5. Every cell here is copied from the table; the "today" row is
    /// only fixed for Italian, which is the only cell the delivery defines.
    #[test]
    fn date_formats_match_the_delivery() {
        let _guard = TEST_LOCK
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        set_pseudo_locale(false);
        let rows = [
            (
                Language::ZhCn,
                "12月5日 周六",
                "2026 年 12 月",
                "2026年12月5日 星期六 · 已锁定",
            ),
            (
                Language::En,
                "Sat, Dec 5",
                "December 2026",
                "Saturday, December 5, 2026 · Locked",
            ),
            (
                Language::Ja,
                "12月5日(土)",
                "2026年12月",
                "2026年12月5日（土） · ロック中",
            ),
            (
                Language::It,
                "sab 5 dic",
                "dicembre 2026",
                "sabato 5 dicembre 2026 · Bloccato",
            ),
            (
                Language::De,
                "Sa., 5. Dez.",
                "Dezember 2026",
                "Samstag, 5. Dezember 2026 · Gesperrt",
            ),
            (
                Language::Fr,
                "sam. 5 déc.",
                "décembre 2026",
                "samedi 5 décembre 2026 · Verrouillé",
            ),
            (
                Language::Es,
                "sáb, 5 dic",
                "diciembre de 2026",
                "sábado, 5 de diciembre de 2026 · Bloqueado",
            ),
            (
                Language::Ru,
                "сб, 5 дек.",
                "Декабрь 2026",
                "суббота, 5 декабря 2026 · Заблокировано",
            ),
            (
                Language::PtBr,
                "sáb., 5 de dez.",
                "dezembro de 2026",
                "sábado, 5 de dezembro de 2026 · Bloqueado",
            ),
        ];
        for (language, ribbon, calendar, lock) in rows {
            set_language(language);
            assert_eq!(month_day(12, 5, 5), ribbon, "{language:?} ribbon");
            assert_eq!(month_year(2026, 12), calendar, "{language:?} calendar");
            assert_eq!(lock_date(2026, 12, 5, 5), lock, "{language:?} lock");
        }
        // Russian must keep both month forms: the calendar heading is
        // nominative, the sentence around a day is genitive.
        set_language(Language::Ru);
        assert_eq!(month_year(2026, 12), "Декабрь 2026");
        assert_eq!(
            lock_date(2026, 12, 5, 5),
            "суббота, 5 декабря 2026 · Заблокировано"
        );
        // The one delivered "today" cell.
        set_language(Language::It);
        assert_eq!(today_date(12, 5), "Oggi: 5 dicembre");
        set_language(Language::ZhCn);
    }

    #[test]
    fn pseudo_locale_rewrites_text_but_not_the_language_state() {
        let _guard = TEST_LOCK
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        set_language(Language::En);
        set_pseudo_locale(true);

        // en-XA is not a language: the picker still has nine entries, the
        // process still reports English, and the atomic index is unchanged.
        assert_eq!(Language::ALL.len(), 9);
        assert_eq!(
            Language::ALL.iter().filter(|l| **l == Language::En).count(),
            1
        );
        assert_eq!(language(), Language::En);
        assert_eq!(language().index(), 1);

        let text = t(TextKey::PageLanguageLabel);
        assert!(text.contains('·'), "en-XA must append dots: {text}");
        assert!(
            text.contains("Ļáñĝúáĝé"),
            "letters must be accented: {text}"
        );
        assert!(!text.contains("Language"), "plain English leaked: {text}");

        // Placeholders survive pseudo-localization and `fill` still sees them.
        let filled = one(TextKey::LauncherAppCount, 12);
        assert!(
            filled.contains("12"),
            "the value must be inserted: {filled}"
        );
        assert!(
            !filled.contains("12·"),
            "the inserted value must not be accented or dotted: {filled}"
        );
        assert!(
            filled.contains('·'),
            "the template itself must be pseudo-localized: {filled}"
        );

        // Dates take the same path.
        let date = month_day(12, 5, 5);
        assert!(date.contains('Ð'), "date words must be accented: {date}");
        assert!(date.contains('5'), "the digits must stay: {date}");

        // App catalogues use the same flag.
        let app = crate::i18n_apps::files::t(crate::i18n_apps::files::Key::AppName);
        assert!(
            app.contains('·'),
            "app catalogue must be pseudo-localized: {app}"
        );

        set_pseudo_locale(false);
        assert_eq!(t(TextKey::PageLanguageLabel), "Language");
        set_language(Language::ZhCn);
    }

    #[test]
    fn pseudo_words_grow_by_about_forty_percent() {
        // The transformation is pure, so it needs no language state.
        assert_eq!(pseudo_expand("{count}"), "{count}");
        assert_eq!(pseudo_expand("{} of {}"), "{} óƒ· {}");
        assert_eq!(pseudo_expand("12 月"), "12 月");
        // "Files" is five characters: round(5 * 0.4) = 2 dots.
        assert_eq!(pseudo_expand("Files"), "Ƒíļéš··");
        // A three-letter word still gets the minimum of one dot.
        assert_eq!(pseudo_expand("Set"), "Šéţ·");
        // CJK words keep their width and get nothing appended.
        assert_eq!(pseudo_expand("已锁定"), "已锁定");
    }

    #[test]
    fn the_language_switch_changes_the_visible_label() {
        let _guard = TEST_LOCK
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        assert_eq!(text(Language::ZhCn, TextKey::PageLanguageLabel), "语言");
        assert_eq!(text(Language::En, TextKey::PageLanguageLabel), "Language");
        assert_eq!(Language::ZhCn.code(), "zh-CN");
        assert_eq!(Language::En.code(), "en");
        assert_eq!(Language::ZhCn.label(), "简体中文");

        set_language(Language::En);
        assert_eq!(t(TextKey::PageLanguageLabel), "Language");
        assert_eq!(page_label(crate::pages::PageId::Language), "Language");
        set_language(Language::ZhCn);
        assert_eq!(t(TextKey::PageLanguageLabel), "语言");
    }

    #[test]
    fn the_default_is_the_desktop_s_language() {
        let _guard = TEST_LOCK
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        assert_eq!(Language::default(), Language::ZhCn);
        // The global starts at the default; tests that change it set it back.
        assert_eq!(language(), Language::ZhCn);
    }
}
