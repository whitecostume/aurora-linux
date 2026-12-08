//! Read Flatpak reference and bundle metadata.
//!
//! The application installer reads the package and owns the transaction.
//!
//! A `.flatpakref` is a small INI file:
//!
//! ```ini
//! [Flatpak Ref]
//! Name=org.example.App
//! Title=Example App
//! Url=https://dl.flathub.org/repo/
//! Branch=stable
//! RuntimeRepo=https://dl.flathub.org/repo/flathub.flatpakrepo
//! IsRuntime=false
//! ```
//!
//! A `.flatpak` bundle is a binary; the installer reads its embedded INI
//! metadata with libflatpak before showing the confirmation.

/// What a reference or bundle says it will install.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FlatpakRef {
    /// `Name=` — the application (or runtime) id.
    pub name: String,
    /// `Title=` — the human name, when present.
    pub title: Option<String>,
    /// `Comment=`/`Summary=` from the metadata, when present.
    pub summary: Option<String>,
    /// `Url=` — the remote to install the app from.
    pub url: Option<String>,
    /// `RuntimeRepo=` — the remote to fetch the runtime from.
    pub runtime_repo: Option<String>,
    /// `Branch=` (defaults to `master` for a reference file).
    pub branch: String,
    /// `IsRuntime=true` means this is a runtime, not an application.
    pub is_runtime: bool,
    /// True when the source was a `.flatpak` bundle rather than a `.flatpakref`.
    pub from_bundle: bool,
    /// The metadata itself, kept because the finish arguments are derived from
    /// it (`[Application] Runtime=`, `[Extension ...]`).
    metadata: Vec<(String, Vec<(String, String)>)>,
}

impl FlatpakRef {
    pub fn for_remote(name: String) -> Self {
        Self {
            name,
            branch: "master".into(),
            ..Self::default()
        }
    }

    /// `name/branch`, the form `flatpak` reports progress with.
    pub fn ref_string(&self) -> String {
        format!("{}/{}", self.name, self.branch)
    }

    /// Whether the id looks like a reverse-DNS application id. A malformed id
    /// would make `flatpak install` fail with a confusing message, so the UI
    /// rejects it first.
    pub fn is_valid(&self) -> bool {
        valid_id(&self.name)
    }

    /// The runtime this application needs, as `id/branch`.
    ///
    /// The spec's key is `Runtime=`, but `flatpak build-finish` writes
    /// `runtime=`, and its value is the full `id/arch/branch` path. Both forms
    /// are accepted; the architecture is dropped because a runtime id is unique
    /// per branch on one machine.
    pub fn runtime(&self) -> Option<String> {
        let app = self.section("Application")?;
        let runtime = app.get("Runtime").or_else(|| app.get("runtime"))?;
        let parts: Vec<&str> = runtime.split('/').collect();
        if parts.len() == 3 {
            // `id/arch/branch`
            return Some(format!("{}/{}", parts[0], parts[2]));
        }
        let branch = app
            .get("RuntimeBranch")
            .or_else(|| app.get("runtimebranch"))
            .map(String::as_str)
            .unwrap_or("stable");
        Some(format!("{runtime}/{branch}"))
    }

    fn section(&self, name: &str) -> Option<Section<'_>> {
        self.metadata
            .iter()
            .find(|(section, _)| section == name)
            .map(|(_, values)| Section { values })
    }

    /// Sandbox permissions the app requests, in the words a person reads in a
    /// Flatpak permission list (`Network`, `Home folder`, `Wayland socket`, ...).
    pub fn permissions(&self) -> Vec<Permission> {
        // The remote commit supplies a reference's permissions. Extra INI
        // sections in a local .flatpakref place no constraints on that commit.
        if !self.from_bundle {
            return Vec::new();
        }
        let Some(context) = self.section("Context") else {
            return Vec::new();
        };
        let mut permissions = Vec::new();
        if let Some(shared) = context.get("shared") {
            for item in split_list(shared) {
                let permission = match item.as_str() {
                    "network" => Permission::new("Network access", Risk::High),
                    "ipc" => Permission::new("Inter-process communication", Risk::Medium),
                    _ => continue,
                };
                permissions.push(permission);
            }
        }
        if let Some(sockets) = context.get("sockets") {
            for item in split_list(sockets) {
                let permission = match item.as_str() {
                    "wayland" => Permission::new("Wayland display", Risk::Low),
                    "x11" => Permission::new("X11 display (full desktop access)", Risk::High),
                    "fallback-x11" => Permission::new("X11 fallback", Risk::Low),
                    "pulseaudio" => Permission::new("Audio output", Risk::Low),
                    "session-bus" => {
                        Permission::new("Session bus (can control other apps)", Risk::High)
                    }
                    "system-bus" => {
                        Permission::new("System bus (can control the system)", Risk::High)
                    }
                    "ssh-auth" => Permission::new("SSH agent", Risk::High),
                    _ => continue,
                };
                permissions.push(permission);
            }
        }
        // Filesystem access: a bare `host`/`home`/`/` is broad; a
        // `:ro` suffix is read-only and less alarming.
        if let Some(filesystems) = context.get("filesystems") {
            for item in split_list(filesystems) {
                let read_only = item.ends_with(":ro");
                let path = item.split(':').next().unwrap_or(&item);
                let (label, risk) = match path {
                    "host" => (
                        if read_only {
                            "Read-only access to the whole filesystem"
                        } else {
                            "Full access to the whole filesystem"
                        },
                        Risk::High,
                    ),
                    "home" => (
                        if read_only {
                            "Read-only access to your home folder"
                        } else {
                            "Full access to your home folder"
                        },
                        if read_only { Risk::Medium } else { Risk::High },
                    ),
                    "~" => (
                        if read_only {
                            "Read-only access to your home folder"
                        } else {
                            "Full access to your home folder"
                        },
                        if read_only { Risk::Medium } else { Risk::High },
                    ),
                    other if other.starts_with('/') => (
                        if read_only {
                            "Read-only access to a system folder"
                        } else {
                            "Write access to a system folder"
                        },
                        if read_only { Risk::Low } else { Risk::High },
                    ),
                    _ => continue,
                };
                permissions.push(Permission::new(label, risk));
            }
        }
        permissions
    }

    /// One line summarising the risk, for the install button's caption.
    pub fn risk_summary(&self) -> &'static str {
        if !self.from_bundle {
            return "Permissions are set by the remote package.";
        }
        let permissions = self.permissions();
        if permissions
            .iter()
            .any(|permission| permission.risk == Risk::High)
        {
            "This app asks for broad access."
        } else if permissions.is_empty() {
            "No permissions listed in this preview."
        } else {
            "This app asks for limited access."
        }
    }
}

struct Section<'a> {
    values: &'a [(String, String)],
}

impl Section<'_> {
    fn get(&self, key: &str) -> Option<&String> {
        self.values
            .iter()
            .find(|(name, _)| name == key)
            .map(|(_, value)| value)
    }
}

/// One sandbox permission the app requests.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Permission {
    pub label: &'static str,
    pub risk: Risk,
}

impl Permission {
    fn new(label: &'static str, risk: Risk) -> Self {
        Self { label, risk }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Risk {
    Low,
    Medium,
    High,
}

/// Parse `.flatpakref` text or a bundle's embedded metadata.
///
/// Both are INI documents; the reference has a `[Flatpak Ref]` section, the
/// metadata has `[Application]`, `[Context]` and friends. A document with
/// either is accepted so the installer can use one parser for both.
pub fn parse_ref(text: &str) -> Option<FlatpakRef> {
    let sections = parse_ini(text);
    if sections.is_empty() {
        return None;
    }
    let r#ref = sections
        .iter()
        .find(|(name, _)| name == "Flatpak Ref")
        .map(|(_, values)| values);
    let application = sections
        .iter()
        .find(|(name, _)| name == "Application" || name == "Runtime")
        .map(|(_, values)| values);

    let name = if let Some(values) = r#ref {
        value(values, "Name")
    } else {
        application.and_then(|values| value(values, "name").or_else(|| value(values, "Name")))
    }?;
    if !valid_id(&name) {
        return None;
    }
    let from_bundle = r#ref.is_none();
    // A bundle's `[Application] Name=` is a display name when it differs from
    // the id; the id itself is the fallback.
    let title = r#ref.and_then(|values| value(values, "Title")).or_else(|| {
        application
            .and_then(|values| value(values, "Name"))
            .filter(|candidate| *candidate != name)
    });
    // A bundle's authoritative branch is on the binary ref. Its runtime
    // branch can differ from the application branch.
    let branch = r#ref
        .and_then(|values| value(values, "Branch"))
        .unwrap_or_else(|| "master".to_string());
    Some(FlatpakRef {
        name,
        title,
        summary: r#ref
            .and_then(|values| value(values, "Comment"))
            .or_else(|| application.and_then(|values| value(values, "Comment"))),
        url: r#ref.and_then(|values| value(values, "Url")),
        runtime_repo: r#ref.and_then(|values| value(values, "RuntimeRepo")),
        branch,
        is_runtime: r#ref
            .and_then(|values| value(values, "IsRuntime"))
            .map(|value| value == "true")
            .unwrap_or_else(|| sections.iter().any(|(name, _)| name == "Runtime")),
        from_bundle,
        metadata: sections,
    })
}

fn value(values: &[(String, String)], key: &str) -> Option<String> {
    values
        .iter()
        .find(|(name, _)| name == key)
        .map(|(_, value)| value.clone())
}

/// Minimal INI parser: `[Section]` headers and `Key=Value` lines. Comments start
/// with `#`, and duplicate keys keep the last value (Flatpak does the same).
pub fn parse_ini(text: &str) -> Vec<(String, Vec<(String, String)>)> {
    let mut sections: Vec<(String, Vec<(String, String)>)> = Vec::new();
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if let Some(header) = line
            .strip_prefix('[')
            .and_then(|rest| rest.strip_suffix(']'))
        {
            sections.push((header.trim().to_string(), Vec::new()));
            continue;
        }
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        let Some(section) = sections.last_mut() else {
            continue;
        };
        let key = key.trim().to_string();
        if let Some(existing) = section.1.iter_mut().find(|(name, _)| *name == key) {
            existing.1 = value.trim().to_string();
        } else {
            section.1.push((key, value.trim().to_string()));
        }
    }
    sections
}

pub fn valid_id(id: &str) -> bool {
    // Flatpak allows dashes only in the last component, as in GPU extensions
    // such as org.freedesktop.Platform.GL.nvidia-550-54-14.
    let parts: Vec<&str> = id.split('.').collect();
    id.len() <= 255
        && parts.len() >= 3
        && parts.iter().enumerate().all(|(index, part)| {
            let mut bytes = part.bytes();
            let initial = |byte: u8| {
                byte.is_ascii_alphabetic()
                    || byte == b'_'
                    || (index == parts.len() - 1 && byte == b'-')
            };
            bytes.next().is_some_and(initial)
                && bytes.all(|byte| initial(byte) || byte.is_ascii_digit())
        })
}

fn split_list(value: &str) -> Vec<String> {
    value
        .split(';')
        .map(str::trim)
        .filter(|item| !item.is_empty())
        .map(str::to_string)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const REF: &str = "\
[Flatpak Ref]
Title=Example App
Name=org.example.App
Branch=stable
Url=https://dl.flathub.org/repo/
RuntimeRepo=https://dl.flathub.org/repo/flathub.flatpakrepo
IsRuntime=false
SuggestRemoteName=flathub
";

    const METADATA: &str = "\
[Application]
name=org.example.App
runtime=org.freedesktop.Platform/x86_64/24.08
sdk=org.freedesktop.Sdk/x86_64/24.08
RuntimeBranch=24.08

[Context]
shared=network;ipc;
sockets=wayland;fallback-x11;pulseaudio;
filesystems=home;host:ro;
";

    #[test]
    fn a_flatpakref_yields_the_id_branch_and_remote() {
        let reference = parse_ref(REF).expect("the reference parses");
        assert_eq!(reference.name, "org.example.App");
        assert_eq!(reference.title.as_deref(), Some("Example App"));
        assert_eq!(reference.branch, "stable");
        assert_eq!(reference.ref_string(), "org.example.App/stable");
        assert!(!reference.is_runtime);
        assert!(!reference.from_bundle);
        assert!(reference.is_valid());
        assert_eq!(
            reference.url.as_deref(),
            Some("https://dl.flathub.org/repo/")
        );
        assert_eq!(
            reference.runtime_repo.as_deref(),
            Some("https://dl.flathub.org/repo/flathub.flatpakrepo")
        );
    }

    #[test]
    fn metadata_yields_the_runtime_and_the_sandbox_permissions() {
        let reference = parse_ref(METADATA).expect("the metadata parses");
        assert_eq!(reference.name, "org.example.App");
        assert_eq!(reference.branch, "master");
        assert!(
            reference.from_bundle,
            "no [Flatpak Ref] means bundle metadata"
        );
        assert_eq!(
            reference.runtime().as_deref(),
            Some("org.freedesktop.Platform/24.08")
        );
        let permissions = reference.permissions();
        let labels: Vec<&str> = permissions.iter().map(|p| p.label).collect();
        assert!(labels.contains(&"Network access"));
        assert!(labels.contains(&"Wayland display"));
        assert!(labels.contains(&"Read-only access to the whole filesystem"));
        assert!(labels.contains(&"Full access to your home folder"));
        assert_eq!(reference.risk_summary(), "This app asks for broad access.");
    }

    #[test]
    fn a_sandbox_with_nothing_requested_says_so() {
        let reference = parse_ref("[Application]\nname=org.example.Minimal\n").unwrap();
        assert!(reference.permissions().is_empty());
        assert_eq!(
            reference.risk_summary(),
            "No permissions listed in this preview."
        );
    }

    #[test]
    fn a_reference_cannot_claim_the_remote_packages_permissions() {
        let reference = parse_ref(&format!("{REF}\n[Context]\nshared=network;\n")).unwrap();
        assert!(reference.permissions().is_empty());
        assert_eq!(
            reference.risk_summary(),
            "Permissions are set by the remote package."
        );
    }

    #[test]
    fn a_malformed_or_missing_id_is_rejected() {
        assert!(parse_ref("no ini here").is_none());
        assert!(parse_ref("[Flatpak Ref]\nTitle=No name\n").is_none());
        // Flatpak requires at least three components.
        assert!(parse_ref("[Flatpak Ref]\nName=App\n").is_none());
        assert!(parse_ref("[Flatpak Ref]\nName=org.example\n").is_none());
        // Only the last component can contain a hyphen.
        assert!(parse_ref("[Flatpak Ref]\nName=1org.example.App\n").is_none());
        assert!(parse_ref("[Flatpak Ref]\nName=org.ex-ample.App\n").is_none());
        assert!(parse_ref("[Flatpak Ref]\nName=org.example.App\n").is_some());
        assert!(parse_ref("[Flatpak Ref]\nName=org._example.App-beta\n").is_some());
    }

    #[test]
    fn comments_and_duplicate_keys_follow_flatpak() {
        let text =
            "# comment\n[Flatpak Ref]\nName=org.example.A\nName=org.example.B\nBranch=beta\n";
        let reference = parse_ref(text).unwrap();
        assert_eq!(reference.name, "org.example.B", "the last value wins");
        assert_eq!(
            reference.branch, "beta",
            "a missing branch defaults earlier"
        );
    }

    #[test]
    fn a_permission_list_maps_known_items_and_ignores_the_rest() {
        let reference = parse_ref(
            "[Application]\nname=org.example.App\n\n[Context]\nsockets=wayland;x11;ssh-auth;unknown-socket;\n",
        )
        .unwrap();
        let labels: Vec<&str> = reference.permissions().iter().map(|p| p.label).collect();
        assert!(labels.contains(&"X11 display (full desktop access)"));
        assert!(labels.contains(&"SSH agent"));
        assert!(!labels.iter().any(|label| label.contains("unknown")));
    }
}
