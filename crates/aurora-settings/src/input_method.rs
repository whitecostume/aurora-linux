//! Fcitx Controller1 on appd's private bus. Read again before each change:
//! key lists, layout overrides and engines outside the Studio UI must survive.
use anyhow::{Context, Result, ensure};
use std::{collections::HashMap, time::Duration};
use zbus::{
    blocking::{Proxy, connection::Builder},
    zvariant::{OwnedValue, Str},
};

mod phrases;
type Map = HashMap<String, OwnedValue>;
type Schema = Vec<(String, Vec<(String, String, String, OwnedValue, Map)>)>;
type Group = (String, Vec<(String, String)>);
type Engine = (String, String, String, String, String, String, bool);
const GLOBAL: &str = "fcitx://config/global";
const PINYIN: &str = "fcitx://config/addon/pinyin";
const PUNCT: &str = "fcitx://config/addon/punctuation";
const TRANS: &str = "fcitx://config/addon/chttrans";
const FUZZY: [&str; 6] = ["Z_ZH", "C_CH", "S_SH", "IN_ING", "AN_ANG", "EN_ENG"];

#[derive(Clone, Debug, PartialEq, Eq)]
#[allow(dead_code)]
pub enum Change {
    Add(String),
    Move(String, bool),
    Remove(String),
    Shortcut,
    Program,
    Fuzzy,
    Count,
    Punctuation,
    Conversion,
    Dictionary(bool, String),
    EngineToggle(String, bool),
    EngineNetwork(String, bool),
    EngineRollback(String),
    SafeMode,
    RimeSchema(String),
    SogouShiftSwitch,
    SogouMixedEn,
    SogouSmartDecimal,
    CandidateOrientation,
    CloudPinyin(bool, bool),
    CloudProvider(String),
}

#[derive(Debug, PartialEq, Eq)]
#[allow(dead_code)]
pub struct Snapshot {
    pub active: Vec<String>,
    pub available: Vec<String>,
    pub shortcut: String,
    pub program: String,
    pub fuzzy: bool,
    pub count: u8,
    pub punctuation: Option<bool>,
    pub conversion: Option<bool>,
    pub third_party: Vec<aurora_appd::ime_engine::EngineSummary>,
    pub safe_mode: bool,
    pub habits: aurora_ime::rime::SogouHabits,
    pub rime_status: aurora_ime::rime::RimeStatus,
    pub cloud: aurora_ime::cloud::CloudPinyinConfig,
}

fn string(value: &str) -> OwnedValue {
    Str::from(value.to_owned()).into()
}
fn get(map: &Map, key: &str) -> Result<String> {
    Ok(String::try_from(
        map.get(key).context("missing Fcitx option")?.try_clone()?,
    )?)
}
fn section(map: &Map, key: &str) -> Result<Map> {
    Ok(Map::try_from(
        map.get(key).context("missing Fcitx section")?.try_clone()?,
    )?)
}
// Fcitx serializes a cleared list either as an empty string or a map.
// Reject malformed nonempty values rather than overwriting unknown bindings.
fn trigger_keys(hotkey: &Map) -> Result<Map> {
    if get(hotkey, "TriggerKeys").is_ok_and(|s| s.is_empty()) {
        return Ok(Map::new());
    }
    section(hotkey, "TriggerKeys")
}
fn config(proxy: &Proxy<'_>, path: &str) -> Result<Map> {
    let (value, _): (OwnedValue, Schema) = proxy.call("GetConfig", &(path,))?;
    Ok(value.try_into()?)
}
fn enabled(map: &Map, key: &str) -> Result<bool> {
    match get(map, key)?.as_str() {
        "True" => Ok(true),
        "False" => Ok(false),
        _ => anyhow::bail!("invalid Fcitx boolean"),
    }
}
fn boolean(on: bool) -> OwnedValue {
    string(if on { "True" } else { "False" })
}
fn converted(map: &Map) -> Result<Vec<String>> {
    if get(map, "EnabledIM").is_ok_and(|s| s.is_empty()) {
        return Ok(vec![]);
    }
    let list = section(map, "EnabledIM")?;
    (0..list.len())
        .map(|i| get(&list, &i.to_string()))
        .collect()
}
fn connect() -> Result<Proxy<'static>> {
    let addr = format!("unix:path={}", aurora_appd::ime_bus_path()?.display());
    let conn = Builder::address(addr.as_str())?
        .method_timeout(Duration::from_secs(4))
        .build()?;
    Ok(Proxy::new_owned(
        conn,
        "org.fcitx.Fcitx5",
        "/controller",
        "org.fcitx.Fcitx.Controller1",
    )?)
}

fn group(proxy: &Proxy<'_>) -> Result<(String, Group)> {
    let name: String = proxy.call("CurrentInputMethodGroup", &())?;
    let data = proxy.call("InputMethodGroupInfo", &(&name,))?;
    Ok((name, data))
}
fn available(proxy: &Proxy<'_>) -> Result<Vec<String>> {
    let engines: Vec<Engine> = proxy.call("AvailableInputMethods", &())?;
    Ok(engines.into_iter().map(|e| e.0).collect())
}

pub fn read() -> Result<Snapshot> {
    snapshot(&connect()?)
}
fn snapshot(proxy: &Proxy<'_>) -> Result<Snapshot> {
    let global = config(proxy, GLOBAL)?;
    let pinyin = config(proxy, PINYIN)?;
    let fuzzy = section(&pinyin, "Fuzzy")?;
    let keys = trigger_keys(&section(&global, "Hotkey")?)?;
    let (_, (_, items)) = group(proxy)?;
    Ok(Snapshot {
        active: items.into_iter().map(|item| item.0).collect(),
        available: available(proxy)?,
        shortcut: if keys.is_empty() {
            String::new()
        } else {
            get(&keys, "0")?
        },
        program: get(&section(&global, "Behavior")?, "ShareInputState")?,
        fuzzy: FUZZY.iter().any(|k| enabled(&fuzzy, k).unwrap_or(false)),
        count: get(&pinyin, "PageSize")?.parse()?,
        punctuation: config(proxy, PUNCT)
            .and_then(|m| enabled(&m, "Enabled"))
            .ok(),
        conversion: config(proxy, TRANS)
            .and_then(|m| converted(&m))
            .ok()
            .map(|ids| {
                ids.iter()
                    .any(|id| matches!(id.as_str(), "pinyin" | "shuangpin"))
            }),
        third_party: aurora_appd::ime_engine::EngineRegistry::load()
            .map(|reg| reg.summaries())
            .unwrap_or_default(),
        safe_mode: aurora_appd::ime_engine::is_safe_mode(),
        habits: aurora_ime::rime::SogouHabits::load(),
        rime_status: aurora_ime::rime::detect_rime_status(),
        cloud: aurora_ime::cloud::CloudPinyinConfig::load(),
    })
}

pub fn apply(change: Change) -> Result<Snapshot> {
    use Change::*;
    let proxy = connect()?;
    let mut expected = snapshot(&proxy)?;
    let (path, values) = match change {
        Add(_) | Move(..) | Remove(_) => {
            let (name, (layout, mut items)) = group(&proxy)?;
            let index = |id: &str| {
                items
                    .iter()
                    .position(|item| item.0 == id)
                    .context("engine no longer active")
            };
            match change {
                Add(id) => {
                    ensure!(
                        matches!(id.as_str(), "keyboard-us" | "rime" | "pinyin" | "shuangpin")
                            && expected.available.contains(&id)
                            && index(&id).is_err(),
                        "invalid engine"
                    );
                    items.push((id, String::new()));
                }
                Move(id, up) => {
                    let i = index(&id)?;
                    let j = if up { i.checked_sub(1) } else { Some(i + 1) }
                        .filter(|j| *j < items.len())
                        .context("no adjacent engine")?;
                    items.swap(i, j);
                }
                Remove(id) => {
                    ensure!(
                        id != "keyboard-us" && items.len() > 1,
                        "cannot remove fallback"
                    );
                    items.remove(index(&id)?);
                }
                _ => unreachable!(),
            }
            proxy.call::<_, _, ()>("SetInputMethodGroupInfo", &(&name, &layout, &items))?;
            let actual = group(&proxy)?;
            ensure!(
                actual == (name, (layout, items)),
                "group change was rejected"
            );
            proxy.call::<_, _, ()>("Save", &())?;
            return snapshot(&proxy);
        }
        Shortcut => {
            let mut global = config(&proxy, GLOBAL)?;
            let mut hotkey = section(&global, "Hotkey")?;
            let mut keys = trigger_keys(&hotkey)?;
            expected.shortcut = if expected.shortcut == "Control+space" {
                "Control+Shift+space"
            } else {
                "Control+space"
            }
            .into();
            keys.insert("0".into(), string(&expected.shortcut));
            hotkey.insert("TriggerKeys".into(), keys.into());
            global.insert("Hotkey".into(), hotkey.into());
            (GLOBAL, global)
        }
        Program => {
            let mut global = config(&proxy, GLOBAL)?;
            let mut behavior = section(&global, "Behavior")?;
            expected.program = if expected.program == "Program" {
                "No"
            } else {
                "Program"
            }
            .into();
            behavior.insert("ShareInputState".into(), string(&expected.program));
            global.insert("Behavior".into(), behavior.into());
            (GLOBAL, global)
        }
        Count => {
            let mut map = config(&proxy, PINYIN)?;
            expected.count = if (3..10).contains(&expected.count) {
                expected.count + 1
            } else {
                3
            };
            map.insert("PageSize".into(), string(&expected.count.to_string()));
            (PINYIN, map)
        }
        Fuzzy => {
            let mut map = config(&proxy, PINYIN)?;
            let mut fuzzy = section(&map, "Fuzzy")?;
            expected.fuzzy = !expected.fuzzy;
            for k in FUZZY {
                fuzzy.insert(k.into(), boolean(expected.fuzzy));
            }
            map.insert("Fuzzy".into(), fuzzy.into());
            (PINYIN, map)
        }
        Punctuation => {
            let mut map = config(&proxy, PUNCT)?;
            expected.punctuation = Some(!enabled(&map, "Enabled")?);
            map.insert("Enabled".into(), boolean(expected.punctuation.unwrap()));
            (PUNCT, map)
        }
        Conversion => {
            let mut map = config(&proxy, TRANS)?;
            let mut list = converted(&map)?;
            list.retain(|id| !matches!(id.as_str(), "pinyin" | "shuangpin"));
            let on = !expected.conversion.context("conversion unavailable")?;
            if on {
                list.extend(["pinyin".to_owned(), "shuangpin".to_owned()]);
            }
            expected.conversion = Some(on);
            let entries: Map = list
                .iter()
                .enumerate()
                .map(|(i, id)| (i.to_string(), string(id)))
                .collect();
            map.insert(
                "EnabledIM".into(),
                if entries.is_empty() {
                    string("")
                } else {
                    entries.into()
                },
            );
            (TRANS, map)
        }
        Dictionary(import, file) => {
            if import && file.to_ascii_lowercase().ends_with(".scel") {
                aurora_ime::dict::import_dictionary_file(std::path::Path::new(&file))?;
                let _ = proxy.call::<_, _, ()>("ReloadConfig", &());
            } else {
                phrases::transfer(import, file.as_ref(), || {
                    proxy.call::<_, _, ()>(
                        "SetConfig",
                        &("fcitx://config/addon/pinyin/customphrase", string("")),
                    )?;
                    Ok(())
                })?;
            }
            return snapshot(&proxy);
        }
        RimeSchema(id) => {
            let schema = aurora_ime::rime::RimeSchema::from_schema_id(&id)
                .context("unsupported Rime schema")?;
            let mut habits = aurora_ime::rime::SogouHabits::load();
            habits.schema = schema;
            habits.save()?;
            habits.apply_default_to_user_rime_dir()?;
            let _ = proxy.call::<_, _, ()>("ReloadConfig", &());
            return snapshot(&proxy);
        }
        SogouShiftSwitch => {
            let mut habits = aurora_ime::rime::SogouHabits::load();
            habits.shift_single_tap_switch = !habits.shift_single_tap_switch;
            habits.save()?;
            habits.apply_default_to_user_rime_dir()?;
            let _ = proxy.call::<_, _, ()>("ReloadConfig", &());
            return snapshot(&proxy);
        }
        SogouMixedEn => {
            let mut habits = aurora_ime::rime::SogouHabits::load();
            habits.mixed_cn_en = !habits.mixed_cn_en;
            habits.save()?;
            habits.apply_schema_to_user_rime_dir()?;
            let _ = proxy.call::<_, _, ()>("ReloadConfig", &());
            return snapshot(&proxy);
        }
        SogouSmartDecimal => {
            let mut habits = aurora_ime::rime::SogouHabits::load();
            habits.smart_decimal_after_digit = !habits.smart_decimal_after_digit;
            habits.save()?;
            habits.apply_schema_to_user_rime_dir()?;
            let _ = proxy.call::<_, _, ()>("ReloadConfig", &());
            return snapshot(&proxy);
        }
        CandidateOrientation => {
            let mut habits = aurora_ime::rime::SogouHabits::load();
            habits.vertical_candidates = !habits.vertical_candidates;
            habits.save()?;
            return snapshot(&proxy);
        }
        CloudPinyin(enable, confirmed) => {
            let mut cloud = aurora_ime::cloud::CloudPinyinConfig::load();
            cloud.set_enabled(enable, confirmed)?;
            cloud.save()?;
            return snapshot(&proxy);
        }
        CloudProvider(name) => {
            let mut cloud = aurora_ime::cloud::CloudPinyinConfig::load();
            cloud.provider = match name.to_ascii_lowercase().as_str() {
                "baidu" => aurora_ime::cloud::CloudProvider::Baidu,
                "custom" => aurora_ime::cloud::CloudProvider::Custom,
                _ => aurora_ime::cloud::CloudProvider::Google,
            };
            cloud.save()?;
            return snapshot(&proxy);
        }
        EngineToggle(id, on) => {
            let mut reg = aurora_appd::ime_engine::EngineRegistry::load()?;
            reg.set_enabled(&id, on)?;
            reg.save()?;
            return snapshot(&proxy);
        }
        EngineNetwork(id, on) => {
            let mut reg = aurora_appd::ime_engine::EngineRegistry::load()?;
            reg.set_network_allowed(&id, on)?;
            reg.save()?;
            return snapshot(&proxy);
        }
        EngineRollback(id) => {
            let mut reg = aurora_appd::ime_engine::EngineRegistry::load()?;
            reg.rollback(&id)?;
            reg.save()?;
            return snapshot(&proxy);
        }
        SafeMode => {
            let next = !aurora_appd::ime_engine::is_safe_mode();
            aurora_appd::ime_engine::set_safe_mode(next)?;
            return snapshot(&proxy);
        }
    };
    proxy.call::<_, _, ()>("SetConfig", &(path, OwnedValue::from(values)))?;
    let actual = snapshot(&proxy)?;
    ensure!(
        actual == expected,
        "Fcitx did not confirm the requested configuration"
    );
    Ok(actual)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn cleared_shortcut_is_editable_but_malformed_bindings_are_protected() {
        let mut hotkey = Map::new();
        for empty in [string(""), Map::new().into()] {
            hotkey.insert("TriggerKeys".into(), empty);
            assert!(trigger_keys(&hotkey).unwrap().is_empty());
        }
        hotkey.insert("TriggerKeys".into(), string("unexpected"));
        assert!(trigger_keys(&hotkey).is_err());
    }
    #[test]
    #[ignore = "requires the isolated appd ime fixture"]
    fn live_controller() {
        assert_eq!(std::env::var("AURORA_IME_TEST").as_deref(), Ok("isolated"));
        let initial = read().unwrap();
        assert_eq!(initial.active, ["keyboard-us", "pinyin"]);
        assert!(initial.available.iter().any(|id| id == "shuangpin"));
        for change in [
            Change::Shortcut,
            Change::Program,
            Change::Fuzzy,
            Change::Punctuation,
        ] {
            assert_ne!(apply(change.clone()).unwrap(), initial);
            assert_eq!(apply(change).unwrap(), initial);
        }
        if initial.conversion.is_some() {
            apply(Change::Conversion).unwrap();
            assert_eq!(apply(Change::Conversion).unwrap(), initial);
        }
        apply(Change::Count).unwrap();
        apply(Change::Add("shuangpin".into())).unwrap();
        assert_eq!(
            apply(Change::Move("shuangpin".into(), true))
                .unwrap()
                .active[1],
            "shuangpin"
        );
        assert_eq!(
            apply(Change::Remove("shuangpin".into())).unwrap().active,
            initial.active
        );
        let root = std::env::var("XDG_RUNTIME_DIR").unwrap();
        let input = format!("{root}/phrases");
        std::fs::write(&input, "abc,1=Example\n").unwrap();
        apply(Change::Dictionary(true, input)).unwrap();
        let output = format!("{root}/export");
        apply(Change::Dictionary(false, output.clone())).unwrap();
        assert_eq!(std::fs::read_to_string(output).unwrap(), "abc,1=Example\n");
    }
}
