//! Built-in flagship `fcitx5-rime` + `rime-ice` (雾凇拼音) configuration,
//! Sogou typing-habit preferences, full Shuangpin schemes, offline Octagram
//! language model status, and login background warmup (UF22 stages I2–I4).

use std::{
    env, fs,
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

use anyhow::{Context, Result};
use aurora_appd::{AppId, AppSpace};
use serde::{Deserialize, Serialize};

/// System-installed read-only Rime data directory (rime-ice + Octagram LM).
pub const SYSTEM_RIME_DATA_DIR: &str = "/usr/share/aurora/rime-data";
/// Offline Octagram language model basename installed alongside rime-ice.
pub const GRAMMAR_MODEL_FILE: &str = "wanxiang-lts-zh-hans.gram";

/// Supported built-in Chinese Pinyin & Shuangpin schemas shipped in Aurora.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RimeSchema {
    /// 雾凇拼音（全拼 · 默认）
    #[default]
    RimeIce,
    /// 小鹤双拼
    DoublePinyinFlypy,
    /// 搜狗双拼
    DoublePinyin,
    /// 微软双拼
    DoublePinyinMspy,
    /// 自然码双拼
    DoublePinyinAbc,
}

impl RimeSchema {
    pub const ALL: [Self; 5] = [
        Self::RimeIce,
        Self::DoublePinyinFlypy,
        Self::DoublePinyin,
        Self::DoublePinyinMspy,
        Self::DoublePinyinAbc,
    ];

    pub const fn schema_id(self) -> &'static str {
        match self {
            Self::RimeIce => "rime_ice",
            Self::DoublePinyinFlypy => "double_pinyin_flypy",
            Self::DoublePinyin => "double_pinyin",
            Self::DoublePinyinMspy => "double_pinyin_mspy",
            Self::DoublePinyinAbc => "double_pinyin_abc",
        }
    }

    pub fn from_schema_id(id: &str) -> Option<Self> {
        match id.trim() {
            "rime_ice" => Some(Self::RimeIce),
            "double_pinyin_flypy" => Some(Self::DoublePinyinFlypy),
            "double_pinyin" => Some(Self::DoublePinyin),
            "double_pinyin_mspy" => Some(Self::DoublePinyinMspy),
            "double_pinyin_abc" => Some(Self::DoublePinyinAbc),
            _ => None,
        }
    }

    pub const fn next(self) -> Self {
        match self {
            Self::RimeIce => Self::DoublePinyinFlypy,
            Self::DoublePinyinFlypy => Self::DoublePinyin,
            Self::DoublePinyin => Self::DoublePinyinMspy,
            Self::DoublePinyinMspy => Self::DoublePinyinAbc,
            Self::DoublePinyinAbc => Self::RimeIce,
        }
    }
}

/// Sogou-aligned typing preferences persisted to
/// `$XDG_CONFIG_HOME/aurora/ime-preferences.json` and materialized into Rime
/// `.custom.yaml` overlays.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SogouHabits {
    pub schema: RimeSchema,
    /// Single-tap Left Shift toggles Chinese/English; combo keys never trigger.
    pub shift_single_tap_switch: bool,
    /// Seamless Chinese/English mixed input (e.g. `vscode`, `API`, `iPhone`).
    pub mixed_cn_en: bool,
    /// Pressing Enter while composing commits the raw ASCII preedit.
    pub enter_commits_raw_ascii: bool,
    /// Smart punctuation and automatic half-width decimal point after digits (`3.14`).
    pub smart_decimal_after_digit: bool,
    /// Fuzzy pinyin (`z/zh`, `c/ch`, `s/sh`, `an/ang`, `en/eng`, `in/ing`) + typo tolerance.
    pub fuzzy_pinyin: bool,
    /// Candidate count per page (3..=9, default 7).
    pub page_size: u8,
    /// Horizontal vs vertical candidate panel orientation.
    pub vertical_candidates: bool,
    /// Enable offline Octagram language model when installed.
    pub offline_lm_enabled: bool,
}

impl Default for SogouHabits {
    fn default() -> Self {
        Self {
            schema: RimeSchema::RimeIce,
            shift_single_tap_switch: true,
            mixed_cn_en: true,
            enter_commits_raw_ascii: true,
            smart_decimal_after_digit: true,
            fuzzy_pinyin: true,
            page_size: 7,
            vertical_candidates: false,
            offline_lm_enabled: true,
        }
    }
}

/// Runtime inventory of the installed Rime + rime-ice + offline LM stack.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RimeStatus {
    pub rime_addon_installed: bool,
    pub rime_ice_installed: bool,
    pub grammar_model_installed: bool,
    pub grammar_model_bytes: u64,
    pub user_imported_entries: usize,
}

impl SogouHabits {
    pub fn path() -> Result<PathBuf> {
        let base = env::var_os("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .or_else(|| env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))
            .context("neither XDG_CONFIG_HOME nor HOME is set")?;
        Ok(base.join("aurora/ime-preferences.json"))
    }

    pub fn load() -> Self {
        Self::path()
            .ok()
            .and_then(|p| fs::read_to_string(p).ok())
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default()
    }

    pub fn save(&self) -> Result<()> {
        let path = Self::path()?;
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        let tmp = path.with_extension("json.tmp");
        fs::write(&tmp, format!("{}\n", serde_json::to_string_pretty(self)?))?;
        fs::rename(&tmp, &path)?;
        Ok(())
    }

    /// Render `default.custom.yaml` ordering the active schema first, binding
    /// single-tap `Shift_L` without combo mis-triggers, Enter raw-ASCII commit,
    /// and `Ctrl+1..9` user-phrase deletion.
    pub fn render_default_custom_yaml(&self) -> String {
        let page_size = self.page_size.clamp(3, 9);
        let shift_l = if self.shift_single_tap_switch {
            "commit_code"
        } else {
            "noop"
        };
        let mut schemas = String::new();
        schemas.push_str(&format!("    - schema: {}\n", self.schema.schema_id()));
        for other in RimeSchema::ALL {
            if other != self.schema {
                schemas.push_str(&format!("    - schema: {}\n", other.schema_id()));
            }
        }
        let enter_action = if self.enter_commits_raw_ascii {
            "commit_raw_input"
        } else {
            "commit_composition"
        };
        format!(
            "# Managed by Aurora IME preferences (UF22)\n\
             patch:\n\
             \x20 schema_list:\n\
             {schemas}\
             \x20 menu/page_size: {page_size}\n\
             \x20 ascii_composer/good_old_caps_lock: true\n\
             \x20 ascii_composer/switch_key:\n\
             \x20   Shift_L: {shift_l}\n\
             \x20   Shift_R: noop\n\
             \x20   Control_L: noop\n\
             \x20   Control_R: noop\n\
             \x20 editor/bindings/Return: {enter_action}\n\
             \x20 editor/bindings/KP_Enter: {enter_action}\n\
             \x20 key_binder/bindings/+:\n\
             \x20   - {{ when: has_menu, accept: Up, send: Up }}\n\
             \x20   - {{ when: has_menu, accept: Down, send: Down }}\n\
             \x20   - {{ when: has_menu, accept: minus, send: Page_Up }}\n\
             \x20   - {{ when: has_menu, accept: equal, send: Page_Down }}\n\
             \x20   - {{ when: has_menu, accept: Page_Up, send: Page_Up }}\n\
             \x20   - {{ when: has_menu, accept: Page_Down, send: Page_Down }}\n\
             \x20   - {{ when: has_menu, accept: Control+1, send: Shift+Delete }}\n"
        )
    }

    /// Render a schema-specific `.custom.yaml` overlay enabling mixed CN/EN,
    /// smart digits/decimal punctuation, fuzzy pinyin, user-imported `.scel`
    /// dictionary, and offline Octagram language model (when present).
    pub fn render_schema_custom_yaml(&self, lm_available: bool) -> String {
        let mut out = String::from(
            "# Managed by Aurora IME preferences (UF22)\n\
             patch:\n\
             \x20 recognizer/patterns/number: \"^[0-9]+([.:/-][0-9]+)*$\"\n\
             \x20 recognizer/patterns/email: \"^[A-Za-z][-_.0-9A-Za-z]*@.*$\"\n\
             \x20 recognizer/patterns/url: \"^(www[.]|https?:|ftp[.:]|mailto:|file:).*$|^[a-z]+[.].+$\"\n\
             \x20 recognizer/patterns/calc: \"^=.*$\"\n\
             \x20 translator/enable_user_dict: true\n\
             \x20 translator/enable_sentence: true\n\
             \x20 translator/enable_completion: true\n\
             \x20 translator/dictionary: rime_ice\n\
             \x20 custom_phrase/user_dict: custom_phrase\n",
        );

        if self.mixed_cn_en {
            out.push_str(
                "  melt_eng/enable_sentence: false\n\
                 \x20 melt_eng/initial_quality: 1.1\n\
                 \x20 cn_en/initial_quality: 0.9\n",
            );
        }
        if self.smart_decimal_after_digit {
            out.push_str("  punctuator/half_shape/'.': { commit: '.' }\n");
        }
        if self.fuzzy_pinyin {
            out.push_str(
                "  speller/algebra/+:\n\
                 \x20   - derive/^([zcs])h/$1/\n\
                 \x20   - derive/^([zcs])([^h])/$1h$2/\n\
                 \x20   - derive/([aei])n$/$1ng/\n\
                 \x20   - derive/([aei])ng$/$1n/\n\
                 \x20   - derive/^n/l/\n\
                 \x20   - derive/^l/n/\n\
                 \x20   - abbrev/^([a-z]).+$/$1/\n",
            );
        }
        if self.offline_lm_enabled && lm_available {
            out.push_str(
                "  grammar/language: wanxiang-lts-zh-hans\n\
                 \x20 grammar/collocation_max_length: 5\n\
                 \x20 grammar/collocation_min_length: 2\n\
                 \x20 grammar/collocation_penalty: -12\n\
                 \x20 grammar/non_collocation_penalty: -12\n\
                 \x20 grammar/weak_collocation_penalty: -24\n\
                 \x20 grammar/rear_penalty: -18\n\
                 \x20 translator/contextual_suggestions: true\n\
                 \x20 translator/max_homophones: 7\n\
                 \x20 translator/max_homographs: 7\n",
            );
        }
        out
    }

    fn default_matches_prebuilt(&self) -> bool {
        let def = Self::default();
        self.schema == def.schema
            && self.shift_single_tap_switch == def.shift_single_tap_switch
            && self.enter_commits_raw_ascii == def.enter_commits_raw_ascii
            && self.page_size.clamp(3, 9) == def.page_size
    }

    fn schema_matches_prebuilt(&self) -> bool {
        let def = Self::default();
        self.mixed_cn_en == def.mixed_cn_en
            && self.smart_decimal_after_digit == def.smart_decimal_after_digit
            && self.fuzzy_pinyin == def.fuzzy_pinyin
            && self.offline_lm_enabled == def.offline_lm_enabled
    }

    fn user_rime_dir() -> Result<PathBuf> {
        let data = AppSpace::for_current_user(&AppId::parse("org.freedesktop.fcitx5")?)?.data();
        let rime_dir = data.join("fcitx5/rime");
        fs::create_dir_all(&rime_dir)?;
        Ok(rime_dir)
    }

    fn prebuilt_dir() -> PathBuf {
        env::var_os("AURORA_RIME_DATA_DIR")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from(SYSTEM_RIME_DATA_DIR))
            .join("build")
    }

    fn write_if_changed(path: &Path, content: &str) -> Result<()> {
        if fs::read_to_string(path).ok().as_deref() == Some(content) {
            return Ok(());
        }
        fs::write(path, content)?;
        Ok(())
    }

    /// Materialize only `default.custom.yaml` (schema order, page size, Shift/Enter
    /// keybindings) without rewriting `<schema>.custom.yaml`, so librime only
    /// rebuilds `default.yaml` instead of recompiling every schema dictionary.
    pub fn apply_default_to_user_rime_dir(&self) -> Result<PathBuf> {
        let rime_dir = Self::user_rime_dir()?;
        let status = detect_rime_status();
        self.apply_default_to_dir(
            &rime_dir,
            &Self::prebuilt_dir(),
            status.grammar_model_installed,
        )?;
        Ok(rime_dir)
    }

    /// Materialize schema-level preferences (mixed CN/EN, decimal punctuation,
    /// fuzzy pinyin, offline LM) for the active schema only (plus any already
    /// customized schema overlays), leaving untouched schemas on prebuilt data.
    pub fn apply_schema_to_user_rime_dir(&self) -> Result<PathBuf> {
        let rime_dir = Self::user_rime_dir()?;
        let status = detect_rime_status();
        self.apply_schema_to_dir(
            &rime_dir,
            &Self::prebuilt_dir(),
            status.grammar_model_installed,
        )?;
        Ok(rime_dir)
    }

    /// Materialize changed Rime configuration overlays into the user's Fcitx5 Rime
    /// directory (`$XDG_DATA_HOME/aurora/apps/org.freedesktop.fcitx5/data/fcitx5/rime`).
    pub fn apply_to_user_rime_dir(&self) -> Result<PathBuf> {
        let rime_dir = Self::user_rime_dir()?;
        let prebuilt = Self::prebuilt_dir();
        let status = detect_rime_status();
        self.apply_default_to_dir(&rime_dir, &prebuilt, status.grammar_model_installed)?;
        self.apply_schema_to_dir(&rime_dir, &prebuilt, status.grammar_model_installed)?;
        Ok(rime_dir)
    }

    fn apply_default_to_dir(
        &self,
        rime_dir: &Path,
        prebuilt_dir: &Path,
        lm_available: bool,
    ) -> Result<()> {
        let default_path = rime_dir.join("default.custom.yaml");
        let has_prebuilt = prebuilt_dir.join("default.yaml").is_file();
        if has_prebuilt && self.default_matches_prebuilt() {
            if default_path.exists() {
                let _ = fs::remove_file(&default_path);
            }
        } else {
            Self::write_if_changed(&default_path, &self.render_default_custom_yaml())?;
        }
        // If the user previously customized schema-level habits and now
        // switches to another schema, sync that active schema's overlay too.
        if !self.schema_matches_prebuilt() {
            let active_path = rime_dir.join(format!("{}.custom.yaml", self.schema.schema_id()));
            let schema_yaml = self.render_schema_custom_yaml(lm_available);
            Self::write_if_changed(&active_path, &schema_yaml)?;
        }
        Ok(())
    }

    fn apply_schema_to_dir(
        &self,
        rime_dir: &Path,
        prebuilt_dir: &Path,
        lm_available: bool,
    ) -> Result<()> {
        let has_prebuilt = prebuilt_dir.join("rime_ice.table.bin").is_file();
        if has_prebuilt && self.schema_matches_prebuilt() {
            for schema in RimeSchema::ALL {
                let path = rime_dir.join(format!("{}.custom.yaml", schema.schema_id()));
                if path.exists() {
                    let _ = fs::remove_file(path);
                }
            }
            return Ok(());
        }
        let schema_yaml = self.render_schema_custom_yaml(lm_available);
        for schema in RimeSchema::ALL {
            let path = rime_dir.join(format!("{}.custom.yaml", schema.schema_id()));
            if schema == self.schema || path.exists() {
                Self::write_if_changed(&path, &schema_yaml)?;
            }
        }
        Ok(())
    }
}

/// Check whether `fcitx5-rime` shared library is installed on this system.
pub fn rime_addon_installed() -> bool {
    if Path::new("/usr/lib64/fcitx5/librime.so").exists() {
        return true;
    }
    fs::read_dir("/usr/lib")
        .ok()
        .into_iter()
        .flatten()
        .filter_map(Result::ok)
        .any(|entry| entry.path().join("fcitx5/librime.so").exists())
}

/// Inspect installed Rime addon, `rime-ice` dictionary, offline Octagram LM,
/// and user-imported entry count.
pub fn detect_rime_status() -> RimeStatus {
    let data_root = env::var_os("AURORA_RIME_DATA_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(SYSTEM_RIME_DATA_DIR));

    let rime_ice_installed = data_root.join("rime_ice.schema.yaml").exists()
        || Path::new("/usr/share/rime-data/rime_ice.schema.yaml").exists();

    let gram_candidates = [
        data_root.join(GRAMMAR_MODEL_FILE),
        PathBuf::from("/usr/share/rime-data").join(GRAMMAR_MODEL_FILE),
    ];
    let grammar_model_bytes = gram_candidates
        .iter()
        .find_map(|p| fs::metadata(p).ok().map(|m| m.len()))
        .unwrap_or(0);

    let user_imported_entries =
        AppSpace::for_current_user(&AppId::parse("org.freedesktop.fcitx5").unwrap())
            .ok()
            .and_then(|s| {
                fs::read_to_string(s.data().join("fcitx5/rime/aurora_user_imported.dict.yaml")).ok()
            })
            .map(|text| {
                text.lines()
                    .filter(|l| {
                        !l.is_empty() && !l.starts_with(['#', '-', '.']) && l.contains('\t')
                    })
                    .count()
            })
            .unwrap_or(0);

    RimeStatus {
        rime_addon_installed: rime_addon_installed(),
        rime_ice_installed,
        grammar_model_installed: grammar_model_bytes > 0,
        grammar_model_bytes,
        user_imported_entries,
    }
}

/// Spawn a low-priority background warmup to pre-compile user-customized Rime
/// schemas when the image's prebuilt binaries cannot cover them directly.
pub fn spawn_background_warmup() {
    let _ = std::thread::Builder::new()
        .name("aurora-ime-warmup".into())
        .spawn(|| {
            let data_root = env::var_os("AURORA_RIME_DATA_DIR")
                .map(PathBuf::from)
                .unwrap_or_else(|| PathBuf::from(SYSTEM_RIME_DATA_DIR));

            let shared = if data_root.exists() {
                data_root
            } else {
                PathBuf::from("/usr/share/rime-data")
            };
            if !shared.exists() {
                return;
            }
            // Do not read the 384 MiB Octagram grammar file wholesale into the
            // IME service cgroup: librime-octagram mmaps only the pages it
            // touches, and prebuilt image artifacts in `shared/build` avoid
            // runtime compilation altogether unless the user wrote custom YAML.
            if let Ok(space) =
                AppSpace::for_current_user(&AppId::parse("org.freedesktop.fcitx5").unwrap())
            {
                let user_dir = space.data().join("fcitx5/rime");
                let has_prebuilt = shared.join("build/rime_ice.table.bin").is_file();
                let has_user_schema_custom = fs::read_dir(&user_dir)
                    .ok()
                    .into_iter()
                    .flatten()
                    .filter_map(Result::ok)
                    .any(|e| {
                        e.file_name().to_str().is_some_and(|n| {
                            n.ends_with(".custom.yaml") && n != "default.custom.yaml"
                        })
                    });
                if user_dir.exists()
                    && (!has_prebuilt || has_user_schema_custom)
                    && !user_dir.join("build/rime_ice.table.bin").exists()
                {
                    let _ = Command::new("rime_deployer")
                        .arg("--build")
                        .arg(&user_dir)
                        .arg(&shared)
                        .stdin(Stdio::null())
                        .stdout(Stdio::null())
                        .stderr(Stdio::null())
                        .status();
                }
            }
        });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn renders_sogou_habits_shuangpin_and_octagram_lm_yaml() {
        let habits = SogouHabits {
            schema: RimeSchema::DoublePinyinFlypy,
            page_size: 7,
            ..Default::default()
        };
        let def = habits.render_default_custom_yaml();
        assert!(def.contains("- schema: double_pinyin_flypy"));
        assert!(def.contains("- schema: rime_ice"));
        assert!(def.contains("- schema: double_pinyin\n"));
        assert!(def.contains("- schema: double_pinyin_mspy"));
        assert!(def.contains("- schema: double_pinyin_abc"));
        assert!(def.contains("menu/page_size: 7"));
        assert!(def.contains("Shift_L: commit_code"));
        assert!(def.contains("editor/bindings/Return: commit_raw_input"));
        assert!(def.contains("editor/bindings/KP_Enter: commit_raw_input"));
        assert!(!def.contains("accept: Return, send: Escape"));
        assert!(def.contains("accept: Page_Up, send: Page_Up"));
        assert!(def.contains("accept: Page_Down, send: Page_Down"));
        assert!(def.contains("accept: Up, send: Up"));
        assert!(def.contains("accept: Down, send: Down"));

        let schema_lm = habits.render_schema_custom_yaml(true);
        assert!(schema_lm.contains("grammar/language: wanxiang-lts-zh-hans"));
        assert!(schema_lm.contains("melt_eng/initial_quality"));
        assert!(schema_lm.contains("derive/^([zcs])h/$1/"));

        let schema_no_lm = habits.render_schema_custom_yaml(false);
        assert!(!schema_no_lm.contains("grammar/language:"));
    }

    #[test]
    fn default_changes_leave_schema_overlays_untouched_and_revert_to_prebuilt() {
        let base = env::temp_dir().join(format!("aurora-rime-apply-{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        let user_dir = base.join("user");
        let prebuilt = base.join("prebuilt");
        fs::create_dir_all(&user_dir).unwrap();
        fs::create_dir_all(&prebuilt).unwrap();
        fs::write(prebuilt.join("default.yaml"), "prebuilt").unwrap();
        fs::write(prebuilt.join("rime_ice.table.bin"), "prebuilt").unwrap();

        // Changing Shift_L or schema order writes only default.custom.yaml.
        let mut habits = SogouHabits {
            shift_single_tap_switch: false,
            ..Default::default()
        };
        habits
            .apply_default_to_dir(&user_dir, &prebuilt, true)
            .unwrap();
        assert!(user_dir.join("default.custom.yaml").is_file());
        for schema in RimeSchema::ALL {
            assert!(
                !user_dir
                    .join(format!("{}.custom.yaml", schema.schema_id()))
                    .exists()
            );
        }

        // Reverting Shift_L removes default.custom.yaml so prebuilt data is reused.
        habits.shift_single_tap_switch = true;
        habits
            .apply_default_to_dir(&user_dir, &prebuilt, true)
            .unwrap();
        assert!(!user_dir.join("default.custom.yaml").exists());

        // Changing mixed CN/EN writes only the active schema overlay, not all 5.
        habits.mixed_cn_en = false;
        habits
            .apply_schema_to_dir(&user_dir, &prebuilt, true)
            .unwrap();
        assert!(user_dir.join("rime_ice.custom.yaml").is_file());
        assert!(!user_dir.join("double_pinyin_flypy.custom.yaml").exists());
        assert!(!user_dir.join("default.custom.yaml").exists());

        // Switching active schema while schema habits are customized syncs that schema.
        habits.schema = RimeSchema::DoublePinyinFlypy;
        habits
            .apply_default_to_dir(&user_dir, &prebuilt, true)
            .unwrap();
        assert!(user_dir.join("default.custom.yaml").is_file());
        assert!(user_dir.join("double_pinyin_flypy.custom.yaml").is_file());
        assert!(!user_dir.join("double_pinyin_abc.custom.yaml").exists());

        // Restoring default schema habits cleans up user schema overlays.
        habits.mixed_cn_en = true;
        habits
            .apply_schema_to_dir(&user_dir, &prebuilt, true)
            .unwrap();
        for schema in RimeSchema::ALL {
            assert!(
                !user_dir
                    .join(format!("{}.custom.yaml", schema.schema_id()))
                    .exists()
            );
        }

        let _ = fs::remove_dir_all(&base);
    }
}
