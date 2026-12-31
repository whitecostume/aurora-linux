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
    let text = "# comment\n[Flatpak Ref]\nName=org.example.A\nName=org.example.B\nBranch=beta\n";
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
