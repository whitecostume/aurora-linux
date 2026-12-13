//! Read-only boot diagnostics for a live installer.

use std::{
    path::Path,
    process::Command,
    sync::{Arc, Mutex},
};

use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};

use super::human_size;

pub(crate) const ESP: &str = "c12a7328-f81f-11d2-ba4b-00a0c93ec93b";
pub(crate) const ROOT_TYPES: [&str; 2] = [
    "4f68bce3-e8cd-4db1-96e7-fbcaf984b709",
    "b921b045-1df0-41c3-af44-4c6f280d3fae",
];

#[derive(Default)]
pub enum Scan {
    #[default]
    Idle,
    Reading(Arc<Mutex<Option<Result<Report>>>>),
    Ready(Report),
    Failed,
}

impl Scan {
    pub fn start(&mut self) {
        if matches!(self, Self::Reading(_)) {
            return;
        }
        let result = Arc::new(Mutex::new(None));
        let writer = Arc::clone(&result);
        *self = Self::Reading(result);
        std::thread::spawn(move || {
            *writer.lock().unwrap() = Some(inspect());
        });
    }

    pub fn poll(&mut self) -> bool {
        let Self::Reading(result) = self else {
            return false;
        };
        let Some(result) = result.lock().unwrap().take() else {
            return false;
        };
        *self = match result {
            Ok(report) => Self::Ready(report),
            Err(error) => {
                eprintln!("startup recovery: {error:#}");
                Self::Failed
            }
        };
        true
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Firmware {
    Uefi,
    Legacy,
}

#[derive(Debug, Serialize)]
pub struct Report {
    pub firmware: Firmware,
    pub disks: Vec<Disk>,
}

#[derive(Debug, Serialize)]
pub struct Disk {
    pub path: String,
    pub table: String,
    pub esp: Option<Partition>,
    pub system: Option<Partition>,
    pub entry: Entry,
}

#[derive(Debug, Serialize)]
pub struct Partition {
    path: String,
    size: u64,
    filesystem: String,
}

impl Partition {
    pub fn label(&self) -> String {
        format!(
            "{} · {} · {}",
            self.path,
            human_size(self.size),
            self.filesystem
        )
    }
}

#[derive(Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Entry {
    Found(String),
    Missing,
    NoEsp,
    Unavailable,
    Legacy,
}

impl Entry {
    pub fn label(&self) -> &str {
        match self {
            Self::Found(line) => line,
            Self::Missing => "No firmware entry for this partition",
            Self::NoEsp => "No EFI System Partition found",
            Self::Unavailable => "Firmware entries could not be read",
            Self::Legacy => "Firmware is in legacy mode",
        }
    }
}

#[derive(Deserialize)]
pub(crate) struct BlockInventory {
    pub(crate) blockdevices: Vec<Block>,
}

#[derive(Deserialize)]
pub(crate) struct Block {
    pub(crate) path: String,
    #[serde(rename = "type")]
    pub(crate) kind: String,
    pub(crate) size: Option<u64>,
    pub(crate) fstype: Option<String>,
    pub(crate) uuid: Option<String>,
    pub(crate) pttype: Option<String>,
    pub(crate) parttype: Option<String>,
    pub(crate) partuuid: Option<String>,
    #[serde(default)]
    pub(crate) children: Vec<Block>,
}

impl Block {
    fn partition(&self) -> Partition {
        Partition {
            path: self.path.clone(),
            size: self.size.unwrap_or_default(),
            filesystem: self
                .fstype
                .clone()
                .unwrap_or_else(|| "Unknown filesystem".into()),
        }
    }
}

fn firmware_entry(guid: &str, entries: &str) -> Option<String> {
    entries.lines().find_map(|line| {
        let (label, path) = line.split_once("HD(")?;
        let (_, after_table) = path.split_once(',')?;
        let (table, after_table) = after_table.split_once(',')?;
        let (listed_guid, _) = after_table.split_once(',')?;
        let number = label.strip_prefix("Boot")?.get(..4)?;
        if !table.eq_ignore_ascii_case("GPT")
            || !listed_guid.eq_ignore_ascii_case(guid)
            || !number.bytes().all(|byte| byte.is_ascii_hexdigit())
        {
            return None;
        }
        let name = label.get(8..)?.trim_start_matches('*').trim();
        Some(if name.is_empty() {
            format!("Boot{number}")
        } else {
            format!(
                "Boot{number} · {}",
                name.chars().take(100).collect::<String>()
            )
        })
    })
}

fn make_report(inventory: BlockInventory, firmware: Firmware, entries: Option<&str>) -> Report {
    let mut disks = Vec::new();
    for disk in inventory.blockdevices {
        let name = disk.path.rsplit('/').next().unwrap_or_default();
        if disk.kind != "disk"
            || disk.size.unwrap_or_default() == 0
            || super::disks::ignored_block_name(name)
        {
            continue;
        }
        let find = |types: &[&str]| {
            disk.children.iter().find(|child| {
                child.kind == "part"
                    && child.parttype.as_deref().is_some_and(|kind| {
                        types
                            .iter()
                            .any(|candidate| kind.eq_ignore_ascii_case(candidate))
                    })
            })
        };
        let esp = find(&[ESP]);
        let system = find(&ROOT_TYPES);
        let entry = match (firmware, esp, entries) {
            (Firmware::Legacy, _, _) => Entry::Legacy,
            (Firmware::Uefi, None, _) => Entry::NoEsp,
            (Firmware::Uefi, Some(partition), entries) => {
                if let (Some(guid), Some(entries)) = (&partition.partuuid, entries) {
                    firmware_entry(guid, entries).map_or(Entry::Missing, Entry::Found)
                } else {
                    Entry::Unavailable
                }
            }
        };
        disks.push(Disk {
            path: disk.path.clone(),
            table: disk
                .pttype
                .as_deref()
                .map(str::to_uppercase)
                .unwrap_or_else(|| "No partition table".to_string()),
            esp: esp.map(Block::partition),
            system: system.map(Block::partition),
            entry,
        });
    }
    disks.sort_by(|a, b| a.path.cmp(&b.path));
    Report { firmware, disks }
}

pub(crate) fn read(program: &str, args: &[&str]) -> Result<String> {
    let time_limit = if matches!(program, "mount" | "umount") {
        // Cold XFS metadata on a slow USB or virtual disk can take longer
        // than firmware and inventory reads while the live system starts.
        "30s"
    } else {
        "8s"
    };
    let output = Command::new("timeout")
        .args(["--kill-after=1s", time_limit, program])
        .args(args)
        .env("LC_ALL", "C")
        .output()
        .with_context(|| format!("running {program}"))?;
    ensure!(
        output.status.success(),
        "{program} exited with {}: {}",
        output.status,
        String::from_utf8_lossy(&output.stderr).trim()
    );
    String::from_utf8(output.stdout).with_context(|| format!("reading {program} output"))
}

pub(crate) fn inventory() -> Result<BlockInventory> {
    // Block inventory is independent of mounting, so recovery works without
    // modifying the installed file systems.
    let data = read(
        "lsblk",
        &[
            "--json",
            "--bytes",
            "--tree",
            "--output",
            "PATH,TYPE,SIZE,FSTYPE,UUID,PTTYPE,PARTTYPE,PARTUUID",
        ],
    )?;
    serde_json::from_str(&data).context("decoding block inventory")
}

pub fn inspect() -> Result<Report> {
    let inventory = inventory()?;
    let firmware = if Path::new("/sys/firmware/efi").is_dir() {
        Firmware::Uefi
    } else {
        Firmware::Legacy
    };
    let entries = (firmware == Firmware::Uefi)
        .then(|| read("efibootmgr", &["--verbose"]).ok())
        .flatten();
    Ok(make_report(inventory, firmware, entries.as_deref()))
}

#[cfg(test)]
mod tests {
    use super::*;

    const INVENTORY: &str = r#"{"blockdevices":[
        {"path":"/dev/vda","type":"disk","size":68719476736,"pttype":"gpt","children":[
          {"path":"/dev/vda1","type":"part","size":536870912,"fstype":"vfat","parttype":"c12a7328-f81f-11d2-ba4b-00a0c93ec93b","partuuid":"00000000-1111-2222-3333-444444444444"},
          {"path":"/dev/vda2","type":"part","size":65000000000,"fstype":"xfs","parttype":"4f68bce3-e8cd-4db1-96e7-fbcaf984b709"}
        ]},
        {"path":"/dev/loop0","type":"loop","size":10000},
        {"path":"/dev/vdb","type":"disk","size":0}
    ]}"#;

    #[test]
    fn firmware_is_matched_to_the_selected_esp_by_gpt_uuid() {
        let entries = "Boot0001* Other\tHD(1,GPT,11111111-1111-2222-3333-444444444444,0x800,0x100000)\n\
                       Boot0002* Aurora\tHD(1,GPT,00000000-1111-2222-3333-444444444444,0x800,0x100000)";
        let report = make_report(
            serde_json::from_str(INVENTORY).unwrap(),
            Firmware::Uefi,
            Some(entries),
        );
        assert_eq!(report.disks.len(), 1);
        assert_eq!(
            report.disks[0].entry,
            Entry::Found("Boot0002 · Aurora".into())
        );
        assert_eq!(report.disks[0].system.as_ref().unwrap().path, "/dev/vda2");
    }

    #[test]
    fn a_firmware_command_failure_is_distinct_from_a_missing_entry() {
        for (firmware, entries, expected) in [
            (Firmware::Uefi, None, Entry::Unavailable),
            (Firmware::Uefi, Some("BootOrder: 0002"), Entry::Missing),
            (Firmware::Legacy, None, Entry::Legacy),
        ] {
            let report = make_report(serde_json::from_str(INVENTORY).unwrap(), firmware, entries);
            assert_eq!(report.disks[0].entry, expected);
        }
    }
}
