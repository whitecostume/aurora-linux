//! A fake StatusNotifierItem + DBusMenu client for headless integration tests.
//!
//! Connects to the bus address passed as `argv[1]` (or `AURORA_SNI_BUS`),
//! serves `/StatusNotifierItem` and `/com/canonical/dbusmenu`, registers with
//! `org.kde.StatusNotifierWatcher`, and logs `activated` / `menu-clicked=<id>`
//! so scene tests can assert both ribbon icon clicks and menu actions.

use std::{
    collections::HashMap,
    env,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    thread,
    time::Duration,
};

use anyhow::{Context, Result};
use aurora_sni::{DEFAULT_ITEM_PATH, WATCHER_INTERFACE, WATCHER_NAME, WATCHER_PATH};
use zbus::{
    interface,
    zvariant::{OwnedObjectPath, OwnedValue, Value},
};

type PixmapList = Vec<(i32, i32, Vec<u8>)>;

struct MockItem {
    id: String,
    title: String,
    pixmap: PixmapList,
}

#[interface(name = "org.kde.StatusNotifierItem")]
impl MockItem {
    fn activate(&self, x: i32, y: i32) {
        println!("activated id={} x={} y={}", self.id, x, y);
    }

    #[zbus(property)]
    fn id(&self) -> String {
        self.id.clone()
    }

    #[zbus(property)]
    fn title(&self) -> String {
        self.title.clone()
    }

    #[zbus(property)]
    fn status(&self) -> String {
        "Active".to_string()
    }

    #[zbus(property)]
    fn category(&self) -> String {
        "ApplicationStatus".to_string()
    }

    #[zbus(property)]
    fn icon_name(&self) -> String {
        String::new()
    }

    #[zbus(property)]
    fn icon_pixmap(&self) -> PixmapList {
        self.pixmap.clone()
    }

    #[zbus(property)]
    fn tool_tip(&self) -> (String, PixmapList, String, String) {
        (String::new(), Vec::new(), self.title.clone(), String::new())
    }

    #[zbus(property)]
    fn menu(&self) -> OwnedObjectPath {
        OwnedObjectPath::try_from("/com/canonical/dbusmenu").expect("valid menu path")
    }

    #[zbus(property)]
    fn item_is_menu(&self) -> bool {
        false
    }
}

struct MockMenu {
    id: String,
    quit_requested: Arc<AtomicBool>,
    labels: Vec<String>,
}

type MockMenuNode = (i32, HashMap<String, OwnedValue>, Vec<OwnedValue>);

#[interface(name = "com.canonical.dbusmenu")]
impl MockMenu {
    fn about_to_show(&self, id: i32) -> bool {
        println!("about-to-show id={} parent={id}", self.id);
        false
    }

    fn get_layout(
        &self,
        parent_id: i32,
        _recursion_depth: i32,
        _property_names: Vec<String>,
    ) -> (u32, MockMenuNode) {
        let mut children = Vec::new();
        let lazy = env::var_os("AURORA_SNI_MOCK_SUBMENU").is_some();
        if lazy && parent_id == 2 {
            for (id, label) in [(21, "Online"), (22, "Away"), (23, "Busy")] {
                let mut props = HashMap::new();
                props.insert(
                    "label".to_string(),
                    OwnedValue::try_from(Value::from(label)).unwrap(),
                );
                props.insert("enabled".to_string(), OwnedValue::from(id != 22));
                props.insert(
                    "toggle-state".to_string(),
                    OwnedValue::from(i32::from(id == 21)),
                );
                children.push(
                    OwnedValue::try_from(Value::from((id, props, Vec::<OwnedValue>::new())))
                        .unwrap(),
                );
            }
            return (2, (parent_id, HashMap::new(), children));
        }
        for (idx, label) in self.labels.iter().enumerate() {
            let mut props = HashMap::new();
            if label == "---" {
                props.insert(
                    "type".to_string(),
                    OwnedValue::try_from(Value::from("separator")).unwrap(),
                );
            } else {
                props.insert(
                    "label".to_string(),
                    OwnedValue::try_from(Value::from(label.clone())).unwrap(),
                );
                props.insert(
                    "enabled".to_string(),
                    OwnedValue::try_from(Value::from(true)).unwrap(),
                );
            }
            if lazy && idx == 1 {
                props.insert(
                    "children-display".to_string(),
                    OwnedValue::try_from(Value::from("submenu")).unwrap(),
                );
            }
            let empty: Vec<OwnedValue> = Vec::new();
            children
                .push(OwnedValue::try_from(Value::from(((idx + 1) as i32, props, empty))).unwrap());
        }
        let mut root_props = HashMap::new();
        root_props.insert(
            "children-display".to_string(),
            OwnedValue::try_from(Value::from("submenu")).unwrap(),
        );
        (1, (0, root_props, children))
    }

    fn event(&self, id: i32, event_id: &str, _data: Value<'_>, _timestamp: u32) {
        println!("menu-event id={} item={} event={}", self.id, id, event_id);
        if id == self.labels.len() as i32 && event_id == "clicked" {
            self.quit_requested.store(true, Ordering::SeqCst);
        }
    }
}

fn solid_argb_icon(argb: [u8; 4]) -> Vec<(i32, i32, Vec<u8>)> {
    let mut bytes = Vec::with_capacity(16 * 16 * 4);
    for _ in 0..(16 * 16) {
        bytes.extend_from_slice(&argb);
    }
    vec![(16, 16, bytes)]
}

fn main() -> Result<()> {
    let address = env::args()
        .nth(1)
        .or_else(|| env::var("AURORA_SNI_BUS").ok())
        .context("pass the private D-Bus address as argv[1] or AURORA_SNI_BUS")?;
    let id = env::var("AURORA_SNI_MOCK_ID").unwrap_or_else(|_| "mock_music".to_string());
    let title = env::var("AURORA_SNI_MOCK_TITLE").unwrap_or_else(|_| "Mock Music".to_string());
    let color = env::var("AURORA_SNI_MOCK_COLOR").unwrap_or_else(|_| "ff3ddba0".to_string());
    let argb = u32::from_str_radix(color.trim(), 16)
        .unwrap_or(0xFF3D_DBA0)
        .to_be_bytes();
    let labels: Vec<String> = env::var("AURORA_SNI_MOCK_MENU")
        .unwrap_or_else(|_| "About Mock|Check Updates|---|Quit Mock".to_string())
        .split('|')
        .map(str::to_string)
        .collect();
    let quit = Arc::new(AtomicBool::new(false));
    let well_known = format!("org.kde.StatusNotifierItem-{}-1", std::process::id());

    let conn = zbus::blocking::connection::Builder::address(address.as_str())?
        .name(well_known.as_str())?
        .serve_at(
            DEFAULT_ITEM_PATH,
            MockItem {
                id: id.clone(),
                title,
                pixmap: solid_argb_icon(argb),
            },
        )?
        .serve_at(
            "/com/canonical/dbusmenu",
            MockMenu {
                id: id.clone(),
                quit_requested: Arc::clone(&quit),
                labels,
            },
        )?
        .build()?;

    conn.call_method(
        Some(WATCHER_NAME),
        WATCHER_PATH,
        Some(WATCHER_INTERFACE),
        "RegisterStatusNotifierItem",
        &(well_known.as_str(),),
    )
    .context("registering mock SNI item with watcher")?;
    println!("ready id={id} name={well_known}");

    while !quit.load(Ordering::SeqCst) {
        thread::sleep(Duration::from_millis(50));
    }
    println!("exiting id={id}");
    Ok(())
}
