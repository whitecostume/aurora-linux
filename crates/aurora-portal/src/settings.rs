use std::collections::HashMap;

use zbus::zvariant::{OwnedValue, Str, Value};

const GNOME_WM: &str = "org.gnome.desktop.wm.preferences";
const APPEARANCE: &str = "org.freedesktop.appearance";
const BUTTONS: [&str; 3] = ["minimize", "maximize", "close"];

pub struct SettingsBackend;

fn value(namespace: &str, key: &str) -> Option<OwnedValue> {
    match (namespace, key) {
        // GTK 3 (including Chromium's Flatpak runtime) falls back to the host
        // schema's close-only layout when the desktop publishes no value.
        (GNOME_WM, "button-layout") => {
            Some(OwnedValue::from(Str::from(":minimize,maximize,close")))
        }
        (APPEARANCE, "button-placement") => {
            OwnedValue::try_from(Value::new((Vec::<&str>::new(), BUTTONS.to_vec()))).ok()
        }
        _ => None,
    }
}

#[zbus::interface(name = "org.freedesktop.impl.portal.Settings")]
impl SettingsBackend {
    fn read_all(&self, namespaces: Vec<String>) -> HashMap<String, HashMap<String, OwnedValue>> {
        let mut result = HashMap::new();
        for (namespace, key) in [
            (GNOME_WM, "button-layout"),
            (APPEARANCE, "button-placement"),
        ] {
            let matches = namespaces.is_empty()
                || namespaces.iter().any(|pattern| {
                    pattern == namespace
                        || pattern
                            .strip_suffix('*')
                            .is_some_and(|prefix| namespace.starts_with(prefix))
                });
            if matches && let Some(value) = value(namespace, key) {
                result.insert(
                    namespace.to_owned(),
                    HashMap::from([(key.to_owned(), value)]),
                );
            }
        }
        result
    }

    fn read(&self, namespace: &str, key: &str) -> zbus::fdo::Result<OwnedValue> {
        value(namespace, key)
            .ok_or_else(|| zbus::fdo::Error::Failed(format!("unknown setting {namespace}.{key}")))
    }
}
