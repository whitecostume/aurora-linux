//! Compatibility for sandboxed clients that read a private X root or launch
//! grim. Flatpak's normal bus and its application identity remain untouched.
use super::*;

const ADAPTER: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/x11-capture.so"));
const IO: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/capture-io.so"));
const GRIM: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/grim"));

fn stage_x11(dir: &Path) -> Result<()> {
    fs::write(dir.join("x11-capture.so"), ADAPTER)?;
    fs::write(dir.join("capture-io.so"), IO)?;
    Ok(())
}

impl Sandbox {
    pub fn enable_capture_compat(&mut self) -> Result<()> {
        let dir = tempfile::Builder::new()
            .prefix("aurora-capture-")
            .tempdir()?;
        fs::set_permissions(dir.path(), fs::Permissions::from_mode(0o700))?;
        stage_x11(dir.path())?;
        self.capture_compat = Some(dir);
        Ok(())
    }
}

/// The deployment marker works for scripts, symlinks and extra-data apps alike.
/// Keep the active link in the path so upgrades invalidate running grants too.
pub fn installed(id: &AppId, target: FlatpakTarget<'_>) -> Option<PathBuf> {
    if !aurora_apps::flatpak::valid_id(id.as_str()) {
        return None;
    }
    let user = env::var_os("FLATPAK_USER_DIR")
        .map(PathBuf::from)
        .or_else(|| {
            env::var_os("XDG_DATA_HOME")
                .map(PathBuf::from)
                .or_else(|| env::var_os("HOME").map(|p| PathBuf::from(p).join(".local/share")))
                .map(|p| p.join("flatpak"))
        });
    let system = env::var_os("FLATPAK_SYSTEM_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("/var/lib/flatpak"));
    user.into_iter()
        .filter(|_| !target.system)
        .chain((!target.user).then_some(system))
        .find_map(|root| deployment(&root, id, target))
}

fn deployment(root: &Path, id: &AppId, target: FlatpakTarget<'_>) -> Option<PathBuf> {
    let base = root.join("app").join(id.as_str());
    let current = fs::read_link(base.join("current")).ok();
    let selected = current
        .as_ref()
        .and_then(|link| link.to_str()?.split_once('/'));
    let arch = target.arch.or(selected.map(|p| p.0))?;
    let branch = target.branch.or(selected.map(|p| p.1))?;
    if [arch, branch]
        .iter()
        .any(|v| matches!(*v, "" | "." | "..") || v.contains('/'))
    {
        return None;
    }
    let path = base.join(arch).join(branch).join("active/deploy");
    (path.is_absolute() && path.is_file()).then_some(path)
}

#[derive(Default, Debug, PartialEq)]
struct Tools {
    x11: bool,
    xvfb: bool,
    zypak: bool,
    path: Option<String>,
    preload: Option<String>,
    zypak_preload: Option<String>,
}

impl Tools {
    fn inspect(dir: &Path) -> Result<Self> {
        let entries = aurora_apps::flatpak::parse_ini(&fs::read_to_string(dir.join("metadata"))?);
        let get = |group: &str, key: &str| {
            entries
                .iter()
                .find(|(g, _)| g == group)?
                .1
                .iter()
                .find(|(k, _)| k == key)
                .map(|(_, v)| v.clone())
        };
        let bin = dir.join("files/bin");
        let xvfb = bin.join("Xvfb").is_file();
        let x11 = xvfb
            || get("Context", "sockets")
                .is_some_and(|s| s.split(';').any(|v| matches!(v, "x11" | "fallback-x11")));
        Ok(Self {
            x11,
            xvfb,
            zypak: bin.join("zypak-helper").is_file(),
            path: get("Environment", "PATH"),
            preload: get("Environment", "LD_PRELOAD"),
            zypak_preload: get("Environment", "ZYPAK_LD_PRELOAD"),
        })
    }
}

pub struct FlatpakCapture {
    proxy: DbusProxy,
    tools: Tools,
}

pub fn flatpak(
    id: &AppId,
    policy: &AppPolicy,
    target: FlatpakTarget<'_>,
) -> Result<Option<FlatpakCapture>> {
    if !policy.wayland {
        return Ok(None);
    }
    let (Some(runtime), Some(address), Some(image)) = (
        env::var_os("XDG_RUNTIME_DIR"),
        env::var_os("DBUS_SESSION_BUS_ADDRESS"),
        installed(id, target),
    ) else {
        return Ok(None);
    };
    let tools = Tools::inspect(image.parent().context("missing deployment")?)?;
    let dir = tempfile::Builder::new()
        .prefix("aurora-capture-")
        .tempdir_in(runtime)?;
    fs::set_permissions(dir.path(), fs::Permissions::from_mode(0o700))?;
    let grim = dir.path().join("grim");
    fs::write(&grim, GRIM)?;
    fs::set_permissions(grim, fs::Permissions::from_mode(0o700))?;
    if tools.x11 {
        stage_x11(dir.path())?;
    }
    if tools.xvfb
        && let Some((w, h)) = output_size()
    {
        // Keep authentication and transport options from xvfb-run.
        let server = dir.path().join("Xvfb");
        fs::write(
            &server,
            format!("#!/bin/sh\nexec /app/bin/Xvfb \"$@\" -screen 0 {w}x{h}x24\n"),
        )?;
        fs::set_permissions(server, fs::Permissions::from_mode(0o700))?;
    }
    let socket = dir.path().join("bus");
    let mut command = Command::new("/usr/bin/xdg-dbus-proxy");
    command.arg(address).arg(&socket).arg("--filter");
    super::capture_method(&mut command, id, &image)?;
    let child = super::start_proxy(command, &socket)?;
    let proxy = DbusProxy {
        child,
        socket,
        gate: None,
        _private_dir: Some(dir),
    };
    Ok(Some(FlatpakCapture { proxy, tools }))
}

fn output_size() -> Option<(i32, i32)> {
    use aurora_common::ipc::{CONTROL_SOCKET_NAME, ControlRequest, OutputInfo, control_call};
    let path = PathBuf::from(env::var_os("XDG_RUNTIME_DIR")?).join(CONTROL_SOCKET_NAME);
    let reply = control_call(
        &path,
        &ControlRequest::DisplayList,
        Duration::from_millis(400),
    )
    .ok()?;
    let outputs: Vec<OutputInfo> = serde_json::from_str(&reply.data).ok()?;
    let o = outputs.first()?;
    ((1..=16384).contains(&o.width) && (1..=16384).contains(&o.height))
        .then_some((o.width, o.height))
}

impl FlatpakCapture {
    pub(super) fn options(&self, cmd: &mut Command) {
        if let Some(dir) = self.proxy.socket().parent() {
            options(cmd, dir, &self.tools);
        }
    }
}

fn options(cmd: &mut Command, dir: &Path, tools: &Tools) {
    let Some(name) = dir.file_name().and_then(OsStr::to_str).filter(|v| {
        v.starts_with("aurora-capture-")
            && v.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'-')
    }) else {
        return;
    };
    let Some(dir) = dir
        .to_str()
        .filter(|v| v.starts_with('/') && !v.contains([' ', ':', ',', ';', '%']))
    else {
        return;
    };
    let path = tools.path.as_deref().unwrap_or("/app/bin:/usr/bin");
    cmd.arg(format!("--filesystem=xdg-run/{name}:ro"))
        .arg(format!("--env=AURORA_CAPTURE_BUS=unix:path={dir}/bus"))
        .arg(format!("--env=PATH={dir}:{path}"));
    if !tools.x11 {
        return;
    }
    cmd.arg(format!("--env=AURORA_CAPTURE_IO={dir}/capture-io.so"));
    // Zypak constructs its own preload list for Electron. Other X11 launchers
    // use the normal loader. Never replace a package-provided preload list.
    let (key, prior) = if tools.zypak {
        ("ZYPAK_LD_PRELOAD", &tools.zypak_preload)
    } else {
        ("LD_PRELOAD", &tools.preload)
    };
    let suffix = prior.as_ref().map(|s| format!(":{s}")).unwrap_or_default();
    cmd.arg(format!("--env={key}={dir}/x11-capture.so{suffix}"));
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::symlink;

    #[test]
    fn deployment_follows_selected_ref_and_invalidates_replacements() {
        let tmp = tempfile::tempdir().unwrap();
        let id = AppId::parse("org.example.Editor").unwrap();
        let base = tmp.path().join("app").join(id.as_str());
        for branch in ["stable", "testing"] {
            let path = base.join("x86_64").join(branch).join("active");
            fs::create_dir_all(&path).unwrap();
            fs::write(path.join("deploy"), branch).unwrap();
        }
        symlink("x86_64/stable", base.join("current")).unwrap();
        let active = deployment(tmp.path(), &id, FlatpakTarget::default()).unwrap();
        let branch = |name| {
            deployment(
                tmp.path(),
                &id,
                FlatpakTarget {
                    branch: Some(name),
                    ..Default::default()
                },
            )
        };
        assert_ne!(active, branch("testing").unwrap());
        assert!(branch("../stable").is_none());
        assert!(branch("missing").is_none());
        let before = screenshot_grants::generation(&active).unwrap();
        assert!(before.starts_with("flatpak:"));
        let new = active.with_extension("new");
        fs::write(&new, "stable").unwrap();
        fs::rename(new, &active).unwrap();
        assert_ne!(screenshot_grants::generation(&active).unwrap(), before);
    }

    #[test]
    fn launcher_uses_runtime_capabilities_and_preserves_package_environment() {
        let dir = tempfile::tempdir().unwrap();
        let metadata = dir.path().join("metadata");
        let bin = dir.path().join("files/bin");
        fs::create_dir_all(&bin).unwrap();
        let args = || {
            let tools = Tools::inspect(dir.path()).unwrap();
            let mut cmd = Command::new("flatpak");
            options(
                &mut cmd,
                Path::new("/run/user/1000/aurora-capture-test"),
                &tools,
            );
            cmd.get_args()
                .map(|a| a.to_string_lossy().into_owned())
                .collect::<Vec<_>>()
        };
        fs::write(
            &metadata,
            "[Context]\nsockets=wayland;\n[Environment]\nPATH=/custom/bin:/usr/bin\n",
        )
        .unwrap();
        let native = args();
        assert!(native.iter().any(|a| a.ends_with(":/custom/bin:/usr/bin")));
        assert!(
            native
                .iter()
                .all(|a| !a.contains("PRELOAD") && !a.contains("talk-name"))
        );
        fs::write(
            &metadata,
            "[Context]\nsockets=wayland;fallback-x11;\n[Environment]\nLD_PRELOAD=libexample.so\n",
        )
        .unwrap();
        assert!(
            args().iter().any(|a| a.starts_with("--env=LD_PRELOAD=")
                && a.ends_with("x11-capture.so:libexample.so"))
        );
        fs::write(&metadata, "[Context]\nsockets=wayland;\n").unwrap();
        fs::write(bin.join("Xvfb"), "").unwrap();
        fs::write(bin.join("zypak-helper"), "").unwrap();
        assert!(
            args()
                .iter()
                .any(|a| a.starts_with("--env=ZYPAK_LD_PRELOAD="))
        );
        for path in [
            "/run/user/1000/other",
            "/tmp/aurora-capture-test:rw",
            "relative/aurora-capture-test",
        ] {
            let mut cmd = Command::new("flatpak");
            options(&mut cmd, Path::new(path), &Tools::default());
            assert_eq!(cmd.get_args().count(), 0);
        }
    }
}
