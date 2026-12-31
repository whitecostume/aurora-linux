//! CLI for the Aurora application sandbox.

use std::{
    ffi::{OsStr, OsString},
    os::unix::process::CommandExt,
    path::{Path, PathBuf},
    process::{Command as ProcessCommand, exit},
};

use anyhow::{Context, Result, bail};
use aurora_appd::{
    APPIMAGE_PAYLOAD, AppId, AppPolicy, AppSpace, AuditLog, DbusProxy, Sandbox, SignatureState,
    apply_seccomp, flatpak_command,
};
use aurora_apps::{AppSource, Registry, appimage, appimage_dir, read_appimage_manifest};
use aurora_common::trust::SignedBinary;
use clap::{Parser, Subcommand};

mod appimage_fallback;
mod appimage_x11;
mod autostart;
mod glycin;
mod ime_bus;
mod lifetime;
mod network_consent;
mod screenshot;
mod web_link;
mod wechat_appimage;

#[derive(Parser)]
#[command(
    name = "aurora-appd",
    about = "Launch applications inside their app space"
)]
struct Args {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Start this account's login applications through the usual sandboxes.
    Autostart,
    /// Request a single safe login from a recovery console.
    SafeMode,
    #[command(hide = true)]
    SessionBegin,
    #[command(hide = true)]
    SessionClean,
    #[command(hide = true)]
    NetworkEnter {
        #[arg(long)]
        channel: std::os::fd::RawFd,
        #[arg(long)]
        flatpak: bool,
        #[arg(last = true, required = true)]
        command: Vec<OsString>,
    },
    /// Run a command inside the app-space sandbox.
    Run {
        /// Application identifier (reverse-DNS style).
        #[arg(long)]
        id: String,
        /// Optional JSON policy manifest; defaults to deny-network.
        #[arg(long)]
        policy: Option<PathBuf>,
        /// Command and arguments, after `--`.
        #[arg(last = true, required = true)]
        command: Vec<OsString>,
    },
    /// Launch an installed AppImage inside its app-space sandbox.
    AppImage {
        #[arg(long)]
        id: String,
        #[arg(last = true)]
        arguments: Vec<OsString>,
    },
    #[command(hide = true)]
    WechatPayload {
        #[arg(last = true)]
        arguments: Vec<OsString>,
    },
    /// Print the resolved policy and app-space paths.
    Policy {
        #[arg(long)]
        id: String,
        #[arg(long)]
        policy: Option<PathBuf>,
    },
    /// Launch a Flatpak application through its own sandbox.
    Flatpak {
        /// Application identifier (also the Flatpak app id).
        #[arg(long)]
        id: String,
        /// Select the current account's installation.
        #[arg(long)]
        user: bool,
        /// Select the system installation, even when the app also has a user ref.
        #[arg(long, conflicts_with = "user")]
        system: bool,
        /// Architecture of the installed ref.
        #[arg(long)]
        arch: Option<String>,
        /// Branch of the installed ref.
        #[arg(long)]
        branch: Option<String>,
        /// Optional JSON policy manifest; defaults to deny-network.
        #[arg(long)]
        policy: Option<PathBuf>,
        /// Open a selected file using Flatpak's document portal.
        #[arg(long)]
        file: Option<PathBuf>,
        /// Arguments passed to the application, after `--`.
        #[arg(last = true)]
        arguments: Vec<OsString>,
    },
    /// Sign a policy manifest with an Ed25519 seed (image/development tool).
    SignPolicy {
        /// File containing a 32-byte hex seed.
        #[arg(long)]
        key: PathBuf,
        /// Manifest JSON; the exact file bytes are signed.
        #[arg(long)]
        policy: PathBuf,
        /// Signature output; defaults to `<policy>.sig`.
        #[arg(long)]
        out: Option<PathBuf>,
        /// Also write the public key here as hex.
        #[arg(long)]
        public: Option<PathBuf>,
    },
    /// Sign a trusted binary's digest (image/development tool).
    SignTrust {
        /// File containing a 32-byte hex seed.
        #[arg(long)]
        key: PathBuf,
        /// Binary whose contents are pinned.
        #[arg(long)]
        binary: PathBuf,
        /// Trusted component name, for example `aurora-shell`.
        #[arg(long)]
        name: String,
        /// Manifest output; defaults to `<binary>.trust`.
        #[arg(long)]
        out: Option<PathBuf>,
        /// Also write the public key here as hex.
        #[arg(long)]
        public: Option<PathBuf>,
    },
    /// Check a binary against its trust manifest.
    VerifyTrust {
        /// Public key file (hex).
        #[arg(long)]
        public_key: PathBuf,
        /// Trusted component name.
        #[arg(long)]
        name: String,
        /// Binary to check.
        #[arg(long)]
        binary: PathBuf,
        /// Manifest; defaults to `<binary>.trust`.
        #[arg(long)]
        manifest: Option<PathBuf>,
    },
    /// Verify the audit log's hash chain.
    Audit {
        /// Audit log; defaults to the per-user state path.
        #[arg(long)]
        path: Option<PathBuf>,
    },
    /// Internal: install the syscall filter and exec the payload.
    #[command(hide = true)]
    SeccompExec {
        #[arg(long)]
        exec_result: Option<OsString>,
        #[arg(last = true, required = true)]
        command: Vec<OsString>,
    },
    #[command(hide = true)]
    AppImageExec {
        #[arg(long)]
        exec_result: Option<OsString>,
        #[arg(last = true, required = true)]
        command: Vec<OsString>,
    },
    #[command(hide = true)]
    Supervise {
        #[arg(long)]
        exec_result: Option<OsString>,
        #[arg(last = true, required = true)]
        command: Vec<OsString>,
    },
    /// Internal: raise the OOM score and exec the payload.
    #[command(hide = true)]
    OomExec {
        #[arg(last = true, required = true)]
        command: Vec<OsString>,
    },
    /// Run the trusted input method (fcitx5) in its sandbox.
    ///
    /// Started by `aurora-ime.service`. It is deliberately not an app scope:
    /// the compositor only grants input-method and virtual-keyboard to a
    /// trusted IME outside `aurora-app-*` scopes, and an application cannot
    /// start a user unit. Engines are pinned to the signed image.
    Ime {
        /// Arguments passed to the input method (test hook).
        #[arg(last = true)]
        arguments: Vec<OsString>,
    },
    /// Manage and launch sandboxed third-party IME engines (IM2).
    ImeEngine {
        #[command(subcommand)]
        action: ImeEngineAction,
    },
}

#[derive(Subcommand)]
enum ImeEngineAction {
    /// Print JSON status of all registered third-party IME engines.
    Status,
    /// Register or upgrade a third-party IME engine.
    Register {
        id: String,
        #[arg(long)]
        name: String,
        #[arg(long)]
        version: String,
        #[arg(long)]
        binary: PathBuf,
    },
    /// Re-enable an engine (clearing crash counter).
    Enable { id: String },
    /// Disable an engine.
    Disable { id: String },
    /// Grant or revoke explicit network permission for an engine (audited).
    Network {
        id: String,
        #[arg(value_parser = ["on", "off"])]
        state: String,
    },
    /// Roll back an engine to its previous version.
    Rollback { id: String },
    /// Validate offline dictionaries and Rime schemas in a directory.
    ValidateData { dir: PathBuf },
    /// Enable or disable IME login safe mode (built-in Pinyin only).
    SafeMode {
        #[arg(value_parser = ["on", "off"])]
        state: String,
    },
    /// Launch a registered third-party IME engine inside its isolated sandbox.
    Run {
        id: String,
        #[arg(last = true)]
        arguments: Vec<OsString>,
    },
}

fn main() -> Result<()> {
    if std::env::args_os()
        .next()
        .is_some_and(|arg| Path::new(&arg).file_name() == Some(OsStr::new("xdg-open")))
    {
        return web_link::run();
    }
    if std::env::args_os()
        .next()
        .is_some_and(|arg| Path::new(&arg).file_name() == Some(OsStr::new("grim")))
    {
        return screenshot::run();
    }
    if std::env::args_os().next().as_deref() == Some(OsStr::new("/run/aurora-tools/bwrap"))
        || (std::env::args_os().next().as_deref() == Some(OsStr::new("bwrap"))
            && Path::new("/run/aurora-tools/bwrap").exists())
    {
        return glycin::run();
    }
    if std::env::args_os()
        .next()
        .as_deref()
        .and_then(|name| Path::new(name).file_name())
        == Some(OsStr::new(network_consent::FLATPAK_BWRAP))
    {
        return network_consent::flatpak_bwrap(true);
    }
    // Ordinary launches use this executable directly. Only the network
    // helper above may substitute the isolated network namespace.
    if std::env::args_os().nth(1).as_deref() == Some(OsStr::new("--args")) {
        return network_consent::flatpak_bwrap(false);
    }
    let args = Args::parse();
    match args.command {
        Command::Autostart => autostart::start(),
        Command::SafeMode => {
            aurora_common::settings::data::edit_session(|settings| {
                settings.safe_mode_next = true;
                Ok(())
            })?;
            Ok(())
        }
        Command::SessionBegin => {
            aurora_common::settings::data::migrate();
            let safe = aurora_common::settings::data::edit_session(|settings| {
                let safe = settings.unfinished_sessions >= 2 || settings.safe_mode_next;
                settings.safe_mode_next = false;
                settings.unfinished_sessions = settings.unfinished_sessions.saturating_add(1);
                Ok(safe)
            })?;
            println!("{}", u8::from(safe));
            Ok(())
        }
        Command::SessionClean => {
            aurora_common::settings::data::edit_session(|settings| {
                settings.unfinished_sessions = 0;
                Ok(())
            })?;
            Ok(())
        }
        Command::NetworkEnter {
            channel,
            flatpak,
            command,
        } => network_consent::enter(channel, flatpak, &command),
        Command::Run {
            id,
            policy,
            command,
        } => run(&id, policy.as_deref(), &command, None),
        Command::AppImage { id, arguments } => run_appimage(&id, arguments),
        Command::WechatPayload { arguments } => wechat_appimage::run(&arguments),
        Command::Policy { id, policy } => show_policy(&id, policy.as_deref()),
        Command::Flatpak {
            id,
            user,
            system,
            arch,
            branch,
            policy,
            file,
            arguments,
        } => run_flatpak(
            &id,
            policy.as_deref(),
            arguments,
            file,
            aurora_appd::FlatpakTarget {
                capture: None,
                user,
                system,
                arch: arch.as_deref(),
                branch: branch.as_deref(),
            },
        ),
        Command::SignPolicy {
            key,
            policy,
            out,
            public,
        } => sign_policy(&key, &policy, out.as_deref(), public.as_deref()),
        Command::SignTrust {
            key,
            binary,
            name,
            out,
            public,
        } => sign_trust(&key, &binary, &name, out.as_deref(), public.as_deref()),
        Command::VerifyTrust {
            public_key,
            name,
            binary,
            manifest,
        } => verify_trust(&public_key, &name, &binary, manifest.as_deref()),
        Command::Audit { path } => show_audit(path.as_deref()),
        Command::SeccompExec {
            command,
            exec_result,
        } => exec_sandboxed(command, exec_result),
        Command::Supervise {
            command,
            exec_result,
        } => {
            let marker = take_exec_result(exec_result.as_deref());
            let (program, args) = command.split_first().context("missing payload")?;
            let status = appimage_fallback::supervise(program, args).inspect_err(|err| {
                if let Some(error) = err.downcast_ref::<std::io::Error>() {
                    report_exec_error(error, marker.as_ref());
                }
            })?;
            exit(lifetime::exit_code(status))
        }
        Command::AppImageExec {
            command,
            exec_result,
        } => {
            let result = take_exec_result(exec_result.as_deref());
            let status = appimage_x11::run(&command).inspect_err(|err| {
                if let Some(error) = err.downcast_ref::<std::io::Error>() {
                    report_exec_error(error, result.as_ref());
                }
            })?;
            match status.code() {
                Some(code) => exit(code),
                None => bail!("AppImage terminated by a signal"),
            }
        }
        Command::OomExec { command } => exec_with_oom_priority(command),
        Command::Ime { arguments } => run_ime(arguments),
        Command::ImeEngine { action } => run_ime_engine_action(action),
    }
}

fn run_ime_engine_action(action: ImeEngineAction) -> Result<()> {
    use aurora_appd::ime_engine::{
        EngineRegistry, engine_command, is_safe_mode, set_safe_mode, validate_engine_data,
    };
    match action {
        ImeEngineAction::Status => {
            let reg = EngineRegistry::load()?;
            let out = serde_json::json!({
                "safe_mode": is_safe_mode(),
                "engines": reg.summaries(),
            });
            println!("{}", serde_json::to_string_pretty(&out)?);
            Ok(())
        }
        ImeEngineAction::Register {
            id,
            name,
            version,
            binary,
        } => {
            let mut reg = EngineRegistry::load()?;
            reg.register(&id, &name, &version, binary)?;
            reg.save()?;
            Ok(())
        }
        ImeEngineAction::Enable { id } => {
            let mut reg = EngineRegistry::load()?;
            reg.set_enabled(&id, true)?;
            reg.save()?;
            Ok(())
        }
        ImeEngineAction::Disable { id } => {
            let mut reg = EngineRegistry::load()?;
            reg.set_enabled(&id, false)?;
            reg.save()?;
            Ok(())
        }
        ImeEngineAction::Network { id, state } => {
            let mut reg = EngineRegistry::load()?;
            reg.set_network_allowed(&id, state == "on")?;
            reg.save()?;
            Ok(())
        }
        ImeEngineAction::Rollback { id } => {
            let mut reg = EngineRegistry::load()?;
            let (old, new) = reg.rollback(&id)?;
            reg.save()?;
            println!("rolled back {id}: {old} -> {new}");
            Ok(())
        }
        ImeEngineAction::ValidateData { dir } => {
            let report = validate_engine_data(&dir)?;
            println!("{}", serde_json::to_string_pretty(&report)?);
            Ok(())
        }
        ImeEngineAction::SafeMode { state } => set_safe_mode(state == "on"),
        ImeEngineAction::Run { id, arguments } => {
            if is_safe_mode() {
                bail!("IME safe mode active; refusing to launch third-party engine {id}");
            }
            let reg = EngineRegistry::load()?;
            let record = reg
                .engines
                .get(&id)
                .with_context(|| format!("unknown IME engine {id}"))?;
            let data_dir = EngineRegistry::root_dir()?.join(&id).join("data");
            let runtime = std::env::var_os("XDG_RUNTIME_DIR")
                .map(PathBuf::from)
                .context("XDG_RUNTIME_DIR is not set")?;
            let bridge_dir = runtime.join("aurora-ime-bridge");
            std::fs::create_dir_all(&bridge_dir)?;
            let bridge_sock = bridge_dir.join(format!("{id}.sock"));
            if !bridge_sock.exists() {
                std::fs::write(&bridge_sock, [])?;
            }
            let status = engine_command(record, &data_dir, &bridge_sock, &arguments)?
                .status()
                .with_context(|| format!("starting sandboxed IME engine {id}"))?;
            match status.code() {
                Some(code) => exit(code),
                None => bail!("IME engine {id} terminated by a signal"),
            }
        }
    }
}

// The shim cannot reach the host notification socket. Open and unlink the
// per-launch marker before exec so the payload neither sees it nor inherits
// a writable descriptor. The supervisor checks its original inode, never a
// path a concurrent launch could replace.
fn take_exec_result(name: Option<&OsStr>) -> Option<std::fs::File> {
    use std::os::unix::fs::OpenOptionsExt;
    let name = name?;
    if Path::new(name).file_name() != Some(name) || !name.as_encoded_bytes().starts_with(b".exec-")
    {
        return None;
    }
    let path = Path::new("/run/app").join(name);
    let file = std::fs::OpenOptions::new()
        .write(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(&path)
        .ok()?;
    std::fs::remove_file(path).ok()?;
    Some(file)
}

fn report_exec_error(error: &std::io::Error, result: Option<&std::fs::File>) {
    use std::os::unix::fs::FileExt;
    if matches!(error.raw_os_error(), Some(libc::ENOEXEC | libc::EACCES)) {
        if let Some(file) = result {
            let _ = file.write_all_at(b"!", 0);
        }
        eprintln!("AppImage exec: {error}");
        exit(126);
    }
}

fn exec_sandboxed(command: Vec<OsString>, exec_result: Option<OsString>) -> Result<()> {
    apply_seccomp()?;
    raise_oom_score();
    let Some((program, args)) = command.split_first() else {
        bail!("no command supplied");
    };
    let result = take_exec_result(exec_result.as_deref());
    let error = appimage_x11::payload_command(program, args)?.exec();
    if program == APPIMAGE_PAYLOAD {
        report_exec_error(&error, result.as_ref());
    }
    Err(error).with_context(|| format!("executing {}", program.to_string_lossy()))
}

/// Raise this process (and everything it execs) to `oom_score_adj=500`.
///
/// The score is inherited across fork/exec, so this covers the app and its
/// children. The transient scope cannot carry `OOMScoreAdjust` on systemd
/// 255 (it is not a scope property), so the shim is the portable place.
fn raise_oom_score() {
    if let Err(err) = std::fs::write("/proc/self/oom_score_adj", "500") {
        eprintln!("aurora-appd: could not raise the OOM score: {err}");
    }
}

/// Internal wrapper for commands that must not get the seccomp profile
/// (Flatpak's own bwrap needs mount/unshare).
fn exec_with_oom_priority(command: Vec<OsString>) -> Result<()> {
    raise_oom_score();
    let Some((program, args)) = command.split_first() else {
        bail!("no command supplied");
    };
    let error = ProcessCommand::new(program).args(args).exec();
    Err(error).with_context(|| format!("executing {}", program.to_string_lossy()))
}

use aurora_apps::compatibility::{self, Issue};
use aurora_common::ipc::{LaunchFailure, report_launch_failure};

fn check_architecture(id: &str, issue: Option<Issue>) -> Result<()> {
    if let Some(issue) = issue {
        let failure = match issue {
            Issue::Architecture(arch) => LaunchFailure::Architecture(arch),
            Issue::Damaged => LaunchFailure::Damaged,
            Issue::Space => LaunchFailure::Space,
        };
        report_launch_failure(id, failure.clone());
        bail!("cannot launch {id}: {failure:?}");
    }
    Ok(())
}

fn run_appimage(id: &str, arguments: Vec<OsString>) -> Result<()> {
    let directory = appimage_dir().context("no AppImage installation directory")?;
    let registry = Registry::load_from(&[], Some(&directory));
    let Some(entry) = registry.get(id) else {
        bail!("AppImage {id} is not installed");
    };
    let AppSource::AppImage { path } = &entry.source else {
        bail!("AppImage {id} is not installed");
    };
    use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
    let image = std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)
        .inspect_err(|_| report_launch_failure(id, LaunchFailure::Execution))?;
    let metadata = image.metadata()?;
    if !metadata.is_file()
        || metadata.permissions().mode() & 0o111 == 0
        || !compatibility::filesystem(path)?.1
    {
        report_launch_failure(id, LaunchFailure::Execution);
        bail!("installed AppImage {} is not executable", path.display());
    }
    check_architecture(id, compatibility::elf_issue(&image))?;
    let manifest = read_appimage_manifest(path);
    let wrapped = manifest
        .as_ref()
        .and_then(|metadata| metadata.has_system_wrapper)
        .unwrap_or_else(|| wechat_appimage::has_system_wrapper(path).unwrap_or(false));
    if wrapped {
        let mut command = vec![
            "/run/aurora-exec".into(),
            "wechat-payload".into(),
            "--".into(),
        ];
        command.extend(arguments);
        return run(id, None, &command, Some(path));
    }
    let mut command = vec![APPIMAGE_PAYLOAD.into(), "--appimage-extract-and-run".into()];
    // Some Electron packages explicitly rely on the outer application
    // sandbox in their desktop entry. Forward that option to AppRun only
    // after appd has installed the filesystem, namespace and seccomp policy.
    let no_sandbox = manifest
        .and_then(|manifest| manifest.app_run_no_sandbox)
        .unwrap_or_else(|| appimage::legacy_app_run_no_sandbox(path).unwrap_or(false));
    if no_sandbox && !arguments.iter().any(|arg| arg == "--no-sandbox") {
        command.push("--no-sandbox".into());
    }
    command.extend(arguments);
    run(id, None, &command, Some(path))
}

fn run(
    id: &str,
    policy: Option<&Path>,
    command: &[OsString],
    appimage: Option<&Path>,
) -> Result<()> {
    let id = AppId::parse(id)?;
    let resolved = AppPolicy::resolve(&id, policy)?;
    let ask_network = network_consent::enabled(&resolved);
    let policy = resolved.policy;
    // Keep X11-only AppImages on their private X server after the user saves
    // a network grant. Sharing the host network would expose abstract sockets.
    let forward_network = appimage.is_some()
        && policy.network
        && policy.wayland
        && std::env::var_os("WAYLAND_DISPLAY").is_some();
    if resolved.tier_denied {
        eprintln!(
            "aurora-appd: system tier denied for {} (signature {})",
            id,
            resolved.signature.label()
        );
    }
    let space = AppSpace::for_current_user(&id)?;
    space.ensure()?;

    let Some((program, args)) = command.split_first() else {
        bail!("no command supplied");
    };
    AuditLog::record(
        &space,
        &id,
        &policy,
        appimage.map_or(program, Path::as_os_str),
        &resolved.signature,
    )?;
    let dbus_proxy = if let Some(path) = appimage {
        let desktop_id = read_appimage_manifest(path).and_then(|m| m.desktop_id);
        DbusProxy::start_for_appimage(&id, desktop_id.as_deref(), path, &policy)?
    } else if policy.portals {
        Some(DbusProxy::start(&space, &policy.dbus_talk)?)
    } else {
        None
    };

    let mut sandbox = Sandbox::new(
        space,
        AppPolicy {
            network: policy.network && !forward_network,
            ..policy.clone()
        },
    );
    if let Some(proxy) = dbus_proxy.as_ref() {
        sandbox.set_bus_socket(Some(proxy.socket().to_path_buf()));
        if policy.wayland
            && appimage.is_some()
            && let Err(err) = sandbox.enable_capture_compat()
        {
            eprintln!("capture compatibility unavailable: {err:#}");
        }
    }
    eprintln!(
        "aurora-appd: launching {} with app space {} ({}, signature {})",
        id,
        sandbox.space().root().display(),
        resolved
            .source
            .as_ref()
            .map(|path| path.display().to_string())
            .unwrap_or_else(|| "default policy".to_string()),
        resolved.signature.label()
    );
    let marker = (program == APPIMAGE_PAYLOAD && appimage.is_some())
        .then(|| {
            tempfile::Builder::new()
                .prefix(".exec-")
                .tempfile_in(sandbox.space().runtime())
        })
        .transpose()?;
    let result_name = marker.as_ref().and_then(|file| file.path().file_name());
    let status = match (|| {
        if ask_network || forward_network {
            sandbox.set_managed_network(true);
            let process = sandbox.command_with_appimage(program, args, appimage, result_name)?;
            let managed = network_consent::run(&id, &policy, &process, false, dbus_proxy.as_ref())?;
            sandbox.set_managed_network(false);
            if let Some(status) = managed {
                return Ok(status);
            }
            if forward_network {
                eprintln!(
                    "aurora-appd: launching {id} offline because isolated forwarding is unavailable"
                );
            }
        }
        sandbox
            .command_with_appimage(program, args, appimage, result_name)?
            .status()
            .with_context(|| format!("starting {} in the sandbox", program.to_string_lossy()))
    })() {
        Ok(status) => status,
        Err(err) => {
            sandbox.cleanup_document_binding();
            if appimage.is_some() {
                let cause = err
                    .downcast_ref::<std::io::Error>()
                    .and_then(std::io::Error::raw_os_error);
                report_launch_failure(
                    id.as_str(),
                    if cause == Some(libc::ENOSPC) {
                        LaunchFailure::Space
                    } else {
                        LaunchFailure::Execution
                    },
                );
            }
            return Err(err);
        }
    };
    // Closing the documents before appd exits keeps the portal's view
    // consistent even if the app's process tree is already gone.
    sandbox.cleanup_document_binding();
    drop(dbus_proxy);
    use std::os::unix::fs::FileExt;
    if status.code() == Some(126)
        && marker.as_ref().is_some_and(|file| {
            let mut byte = [0];
            file.as_file().read_exact_at(&mut byte, 0).is_ok() && byte == *b"!"
        })
    {
        report_launch_failure(id.as_str(), LaunchFailure::Execution);
    }
    drop(marker);
    report_crash(&id, status);
    match status.code() {
        Some(code) => exit(code),
        None => bail!("sandboxed command terminated by a signal"),
    }
}

fn show_policy(id: &str, policy: Option<&std::path::Path>) -> Result<()> {
    let id = AppId::parse(id)?;
    let resolved = AppPolicy::resolve(&id, policy)?;
    let space = AppSpace::for_current_user(&id)?;
    let report = serde_json::json!({
        "id": id.as_str(),
        "app_space": space.root(),
        "home": space.home(),
        "data": space.data(),
        "cache": space.cache(),
        "config": space.config(),
        "runtime": space.runtime(),
        "policy": resolved.policy,
        "policy_source": resolved.source,
        "policy_signature": resolved.signature.label(),
        "tier_denied": resolved.tier_denied,
        "policy_dir": AppPolicy::system_dir(),
        "admin_policy_dir": AppPolicy::admin_dir(),
        "policy_key": AppPolicy::public_key_path(),
        "audit_log": AuditLog::path(),
    });
    println!("{}", serde_json::to_string_pretty(&report)?);
    Ok(())
}

/// Launch a Flatpak app. Flatpak performs the filesystem sandboxing; appd
/// adds the network policy, the cgroup scope and the audit record.
fn run_flatpak(
    id: &str,
    policy: Option<&Path>,
    arguments: Vec<OsString>,
    file: Option<PathBuf>,
    target: aurora_appd::FlatpakTarget<'_>,
) -> Result<()> {
    // Flatpak's forwarding mode interprets these tokens as additional
    // exports, so ordinary application arguments cannot supply them.
    if file.is_some() && arguments.iter().any(|arg| arg == "@@" || arg == "@@u") {
        bail!("file forwarding markers are reserved");
    }
    let file = file.map(std::path::absolute).transpose()?;
    let id = AppId::parse(id)?;
    check_architecture(
        id.as_str(),
        match target.arch {
            Some(arch) => compatibility::architecture_issue(arch),
            None => {
                compatibility::flatpak_issue(id.as_str(), target.user, target.system, target.branch)
            }
        },
    )?;
    let resolved = AppPolicy::resolve(&id, policy)?;
    if resolved.tier_denied {
        eprintln!(
            "aurora-appd: system tier denied for {} (signature {})",
            id,
            resolved.signature.label()
        );
    }
    let space = AppSpace::flatpak_for_current_user(&id)?;
    AuditLog::record(
        &space,
        &id,
        &resolved.policy,
        OsStr::new("flatpak"),
        &resolved.signature,
    )?;
    eprintln!(
        "aurora-appd: launching flatpak {} with app space {} (signature {})",
        id,
        space.root().display(),
        resolved.signature.label()
    );
    let capture = aurora_appd::capture_compat::flatpak(&id, &resolved.policy, target)
        .unwrap_or_else(|err| {
            eprintln!("capture compatibility unavailable: {err:#}");
            None
        });
    let target = aurora_appd::FlatpakTarget {
        capture: capture.as_ref(),
        ..target
    };
    let mut command = flatpak_command(&id, &resolved.policy, &arguments, file.as_deref(), target);
    if network_consent::enabled(&resolved) {
        let managed = aurora_appd::isolated_flatpak_command(
            &id,
            &resolved.policy,
            &arguments,
            file.as_deref(),
            target,
        );
        if let Some(status) = network_consent::run(&id, &resolved.policy, &managed, true, None)? {
            drop(capture);
            report_crash(&id, status);
            match status.code() {
                Some(code) => exit(code),
                None => bail!("flatpak app terminated by a signal"),
            }
        }
    }
    let status = command
        .status()
        .with_context(|| format!("starting flatpak app {id}"))?;
    drop(capture);
    report_crash(&id, status);
    match status.code() {
        Some(code) => exit(code),
        None => bail!("flatpak app terminated by a signal"),
    }
}

fn report_crash(id: &AppId, status: std::process::ExitStatus) {
    let field = aurora_appd::cgroup_available().then(|| {
        format!(
            "COREDUMP_USER_UNIT={}",
            aurora_appd::app_scope_name(id.as_str())
        )
    });
    aurora_common::ipc::report_app_crash(id.as_str(), status, true, field.as_deref());
}

fn rime_addon_available() -> bool {
    if Path::new("/usr/lib64/fcitx5/librime.so").exists() {
        return true;
    }
    std::fs::read_dir("/usr/lib")
        .ok()
        .into_iter()
        .flatten()
        .filter_map(Result::ok)
        .any(|entry| entry.path().join("fcitx5/librime.so").exists())
}

fn rime_ice_available() -> bool {
    // Match the effective shared data directory inside Sandbox::ime.
    let bundled = Path::new("/usr/share/aurora/rime-data");
    let data = if bundled.is_dir() {
        bundled
    } else {
        Path::new("/usr/share/rime-data")
    };
    ["rime_ice.schema.yaml", "rime_ice.dict.yaml"]
        .into_iter()
        .all(|name| {
            data.join(name)
                .metadata()
                .is_ok_and(|m| m.is_file() && m.len() > 0)
        })
}

fn rime_prebuilt_available(shared_dir: &Path) -> bool {
    [
        "default.yaml",
        "rime_ice.schema.yaml",
        "rime_ice.prism.bin",
        "rime_ice.table.bin",
    ]
    .into_iter()
    .all(|name| {
        shared_dir
            .join("build")
            .join(name)
            .metadata()
            .is_ok_and(|m| m.is_file() && m.len() > 0)
    })
}

fn seed_rime_overlays(space: &AppSpace) {
    seed_rime_overlays_in(
        Path::new("/usr/share/aurora/ime/rime"),
        Path::new("/usr/share/aurora/rime-data"),
        &space.data().join("fcitx5/rime"),
    );
}

fn seed_rime_overlays_in(src_dir: &Path, shared_dir: &Path, dst_dir: &Path) {
    if !src_dir.is_dir() {
        return;
    }
    if std::fs::create_dir_all(dst_dir).is_err() {
        return;
    }
    if rime_prebuilt_available(shared_dir) {
        // The image's prebuilt Rime data already bakes in Aurora's default
        // overlays. Copying stock `*.custom.yaml` into the user directory
        // makes librime discard the prebuilt binaries and spend ~10 s / ~1 GiB
        // RSS recompiling on first login. Remove identical unmodified stock
        // copies left by an incomplete prior deployment, keeping any user edits.
        if !dst_dir.join("build/rime_ice.table.bin").exists()
            && let Ok(entries) = std::fs::read_dir(src_dir)
        {
            for entry in entries.flatten() {
                let src = entry.path();
                if src.is_file()
                    && let Some(name) = src.file_name()
                {
                    let dst = dst_dir.join(name);
                    if dst.is_file()
                        && let (Ok(stock), Ok(existing)) =
                            (std::fs::read(&src), std::fs::read(&dst))
                        && stock == existing
                    {
                        let _ = std::fs::remove_file(&dst);
                    }
                }
            }
        }
        return;
    }
    if let Ok(entries) = std::fs::read_dir(src_dir) {
        for entry in entries.flatten() {
            let src = entry.path();
            if src.is_file()
                && let Some(name) = src.file_name()
            {
                let dst = dst_dir.join(name);
                if !dst.exists() {
                    let _ = std::fs::copy(&src, &dst);
                }
            }
        }
    }
}

fn seed_fcitx_inline_preedit_config(config_dir: &Path) -> Result<()> {
    // Seed default Fcitx5 global and engine configs only when absent so user
    // overrides and test fixtures remain intact. Inline preedit renders the
    // composing pinyin inside the focused text field while Up/Down step
    // candidates and Page_Up/Page_Down turn pages.
    let conf_dir = config_dir.join("conf");
    std::fs::create_dir_all(&conf_dir)?;
    let write_if_absent = |path: PathBuf, content: &[u8]| -> Result<()> {
        match std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(path)
        {
            Ok(mut file) => {
                use std::io::Write;
                file.write_all(content)?;
                Ok(())
            }
            Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => Ok(()),
            Err(err) => Err(err.into()),
        }
    };
    write_if_absent(
        config_dir.join("config"),
        b"[Hotkey/PrevPage]\n0=Page_Up\n1=minus\n\n\
          [Hotkey/NextPage]\n0=Page_Down\n1=equal\n\n\
          [Hotkey/PrevCandidate]\n0=Up\n\n\
          [Hotkey/NextCandidate]\n0=Down\n\n\
          [Behavior]\nPreeditEnabledByDefault=True\nDefaultPageSize=7\n",
    )?;
    write_if_absent(
        conf_dir.join("rime.conf"),
        b"PreeditMode=ComposingText\nPreeditInApplication=True\n",
    )?;
    write_if_absent(
        conf_dir.join("pinyin.conf"),
        b"PageSize=7\nPreeditInApplication=True\nPreeditMode=Composing pinyin\nPinyinInPreedit=True\n",
    )?;
    Ok(())
}

fn find_ime_panel_binary() -> Option<PathBuf> {
    if let Ok(exe) = std::env::current_exe()
        && let Some(sibling) = exe.parent().map(|p| p.join("aurora-ime-panel"))
        && sibling.is_file()
    {
        return Some(sibling);
    }
    let system = PathBuf::from("/usr/bin/aurora-ime-panel");
    system.is_file().then_some(system)
}

/// Run the trusted input method inside its sandbox.
///
/// The unit's cgroup, not an app scope, is what the compositor checks. The
/// sandbox still has no network, no GPU, a private /etc and an image-pinned
/// addon directory.
fn run_ime(mut arguments: Vec<OsString>) -> Result<()> {
    let id = AppId::parse("org.freedesktop.fcitx5")?;
    let space = AppSpace::for_current_user(&id)?;
    space.ensure()?;
    let config = space.config().join("fcitx5");
    std::fs::create_dir_all(&config)?;
    let safe_mode = aurora_appd::ime_engine::is_safe_mode();
    let use_rime = !safe_mode && rime_addon_available() && rime_ice_available();
    // Only select the bundled schema once both its addon and dictionary are
    // available. Keep existing profiles, including custom layouts.
    match std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(config.join("profile"))
    {
        Ok(mut profile) => {
            use std::io::Write;
            if use_rime {
                profile.write_all(
                    b"[Groups/0]\nName=Default\nDefault Layout=us\nDefaultIM=rime\n\n\
                      [Groups/0/Items/0]\nName=keyboard-us\nLayout=\n\n\
                      [Groups/0/Items/1]\nName=rime\nLayout=\n\n\
                      [Groups/0/Items/2]\nName=pinyin\nLayout=\n\n[GroupOrder]\n0=Default\n",
                )?;
            } else {
                profile.write_all(
                    b"[Groups/0]\nName=Default\nDefault Layout=us\nDefaultIM=pinyin\n\n\
                      [Groups/0/Items/0]\nName=keyboard-us\nLayout=\n\n\
                      [Groups/0/Items/1]\nName=pinyin\nLayout=\n\n[GroupOrder]\n0=Default\n",
                )?;
            }
        }
        Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {}
        Err(error) => return Err(error.into()),
    }
    if use_rime {
        seed_rime_overlays(&space);
    }
    seed_fcitx_inline_preedit_config(&config)?;
    let mut sandbox = Sandbox::ime(space);
    AuditLog::record(
        sandbox.space(),
        &id,
        sandbox.policy(),
        OsStr::new("fcitx5"),
        &SignatureState::Unsigned,
    )?;
    let binary = std::env::var_os("AURORA_APPD_IME_BINARY")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("/usr/bin/fcitx5"));
    if !binary.exists() {
        bail!("input method not installed: {}", binary.display());
    }
    let bus = ime_bus::Bus::start()?;
    sandbox.set_bus_socket(Some(bus.socket.clone()));

    let is_fcitx = binary.file_name() == Some(OsStr::new("fcitx5"));
    let use_classicui = std::env::var("AURORA_IME_USE_CLASSICUI").as_deref() == Ok("1");
    let no_panel = std::env::var("AURORA_IME_NO_PANEL").as_deref() == Ok("1");
    let mut panel_child: Option<std::process::Child> = None;

    if is_fcitx
        && !use_classicui
        && !no_panel
        && let Some(panel_bin) = find_ime_panel_binary()
    {
        // Spawn trusted `aurora-ime-panel` outside fcitx5's bwrap sandbox in
        // this systemd unit's cgroup so it owns org.kde.impanel on the private
        // IME bus and renders the native scene-tree candidate overlay.
        let mut pcmd = std::process::Command::new(&panel_bin);
        crate::network_consent::child_lifetime(&mut pcmd);
        if let Ok(child) = pcmd.spawn() {
            panel_child = Some(child);
            if !arguments
                .iter()
                .any(|a| a.to_string_lossy().contains("classicui"))
            {
                arguments.push(OsString::from("--disable=classicui"));
            }
        }
    }

    let mut command = sandbox
        .command(binary.as_os_str(), &arguments)
        .context("building the input-method sandbox")?;
    let status = command
        .status()
        .with_context(|| format!("starting {}", binary.display()))?;
    if let Some(mut child) = panel_child {
        let _ = child.kill();
        let _ = child.wait();
    }
    sandbox.cleanup_document_binding();
    drop(bus);
    match status.code() {
        Some(code) => exit(code),
        None => bail!("the input method terminated by a signal"),
    }
}

fn sign_policy(
    key: &std::path::Path,
    policy: &std::path::Path,
    out: Option<&std::path::Path>,
    public: Option<&std::path::Path>,
) -> Result<()> {
    let seed = std::fs::read_to_string(key)
        .with_context(|| format!("reading signing key {}", key.display()))?;
    let bytes =
        std::fs::read(policy).with_context(|| format!("reading policy {}", policy.display()))?;
    let (signature, public_key) = AppPolicy::sign_manifest(&seed, &bytes)?;
    let out = out
        .map(PathBuf::from)
        .unwrap_or_else(|| policy.with_extension("sig"));
    std::fs::write(&out, format!("{signature}\n"))
        .with_context(|| format!("writing signature {}", out.display()))?;
    if let Some(path) = public {
        std::fs::write(path, format!("{public_key}\n"))
            .with_context(|| format!("writing public key {}", path.display()))?;
    }
    println!("{public_key}");
    Ok(())
}

/// Pin a trusted binary by signing its SHA-256. The manifest is a two-line
/// file next to the binary (`<name>.trust`): digest, then signature.
fn sign_trust(
    key: &Path,
    binary: &Path,
    name: &str,
    out: Option<&Path>,
    public: Option<&Path>,
) -> Result<()> {
    let seed = std::fs::read_to_string(key)
        .with_context(|| format!("reading signing key {}", key.display()))?;
    let digest = aurora_common::trust::sha256_file(binary)
        .with_context(|| format!("hashing {}", binary.display()))?;
    let (signature, public_key) = aurora_common::trust::sign_binary(seed.trim(), name, &digest)?;
    let manifest = SignedBinary {
        sha256: digest,
        signature,
    };
    let out = out
        .map(PathBuf::from)
        .unwrap_or_else(|| binary.with_extension("trust"));
    std::fs::write(&out, manifest.render())
        .with_context(|| format!("writing trust manifest {}", out.display()))?;
    if let Some(path) = public {
        std::fs::write(path, format!("{public_key}\n"))
            .with_context(|| format!("writing public key {}", path.display()))?;
    }
    println!("{public_key}");
    Ok(())
}

/// Check a binary against its signed digest.
fn verify_trust(
    public_key: &Path,
    name: &str,
    binary: &Path,
    manifest: Option<&Path>,
) -> Result<()> {
    let key = std::fs::read_to_string(public_key)
        .with_context(|| format!("reading public key {}", public_key.display()))?;
    let manifest = manifest
        .map(PathBuf::from)
        .unwrap_or_else(|| binary.with_extension("trust"));
    let signed = SignedBinary::read(&manifest)?;
    signed.verify_binary(key.trim(), name, binary)?;
    println!("trust ok: {name} {}", binary.display());
    Ok(())
}

/// Walk the audit log's hash chain; exit 1 on the first mismatch so a tamper
/// check can be scripted.
fn show_audit(path: Option<&Path>) -> Result<()> {
    let path = path
        .map(PathBuf::from)
        .or_else(AuditLog::path)
        .context("no audit log path: XDG_STATE_HOME and HOME are unset")?;
    let report = AuditLog::verify_file(&path)?;
    let output = serde_json::json!({
        "path": path,
        "entries": report.entries,
        "ok": report.is_ok(),
        "broken_at": report.broken_at,
        "reason": report.reason,
    });
    println!("{}", serde_json::to_string_pretty(&output)?);
    if !report.is_ok() {
        exit(1);
    }
    Ok(())
}

#[cfg(test)]
mod ime_overlay_tests {
    use super::*;

    #[test]
    fn skips_seeding_stock_overlays_and_cleans_unbuilt_duplicates_when_prebuilt() {
        let tmp = tempfile::tempdir().unwrap();
        let src = tmp.path().join("overlays");
        let shared = tmp.path().join("rime-data");
        let dst = tmp.path().join("user-rime");
        std::fs::create_dir_all(&src).unwrap();
        std::fs::create_dir_all(shared.join("build")).unwrap();
        std::fs::create_dir_all(&dst).unwrap();

        std::fs::write(
            src.join("default.custom.yaml"),
            b"patch:\n  menu/page_size: 7\n",
        )
        .unwrap();
        std::fs::write(src.join("rime_ice.custom.yaml"), b"patch:\n  a: 1\n").unwrap();
        for name in [
            "default.yaml",
            "rime_ice.schema.yaml",
            "rime_ice.prism.bin",
            "rime_ice.table.bin",
        ] {
            std::fs::write(shared.join("build").join(name), b"prebuilt").unwrap();
        }
        // Unmodified stock copy from a prior incomplete deploy is cleaned up;
        // customized user overlay is preserved.
        std::fs::write(
            dst.join("default.custom.yaml"),
            b"patch:\n  menu/page_size: 7\n",
        )
        .unwrap();
        std::fs::write(
            dst.join("rime_ice.custom.yaml"),
            b"patch:\n  custom: true\n",
        )
        .unwrap();

        seed_rime_overlays_in(&src, &shared, &dst);

        assert!(!dst.join("default.custom.yaml").exists());
        assert_eq!(
            std::fs::read(dst.join("rime_ice.custom.yaml")).unwrap(),
            b"patch:\n  custom: true\n"
        );
    }

    #[test]
    fn seeds_stock_overlays_when_prebuilt_artifacts_are_absent() {
        let tmp = tempfile::tempdir().unwrap();
        let src = tmp.path().join("overlays");
        let shared = tmp.path().join("rime-data");
        let dst = tmp.path().join("user-rime");
        std::fs::create_dir_all(&src).unwrap();
        std::fs::create_dir_all(&shared).unwrap();
        std::fs::write(src.join("default.custom.yaml"), b"patch:\n").unwrap();

        seed_rime_overlays_in(&src, &shared, &dst);

        assert_eq!(
            std::fs::read(dst.join("default.custom.yaml")).unwrap(),
            b"patch:\n"
        );
    }
}
