//! Inspect local Flatpak inputs and install through a user-scoped transaction.
use std::{
    cell::Cell,
    fs::{File, OpenOptions},
    io::Read,
    os::{
        fd::AsRawFd,
        unix::fs::{MetadataExt, OpenOptionsExt},
    },
    path::{Path, PathBuf},
    rc::Rc,
};

use anyhow::{Context, Result, bail, ensure};
use aurora_apps::flatpak::{FlatpakRef, parse_ref};
use libflatpak::{BundleRef, Installation, RefKind, Transaction, gio, glib, prelude::*};

use crate::backend::{Launch, Progress, Stage};

pub struct Source {
    input: Input,
    pub reference: FlatpakRef,
    arch: String,
    installed_size: u64,
}

enum Input {
    Reference(Vec<u8>),
    Bundle {
        file: File,
        stat: std::fs::Metadata,
        commit: String,
    },
}

impl Source {
    pub fn icon_bytes(&self) -> Option<Vec<u8>> {
        if let Input::Bundle { file, .. } = &self.input
            && let Ok(bundle) = BundleRef::new(&open_bundle(file))
            && let Some(icon) = bundle.icon(64).or_else(|| bundle.icon(128))
        {
            return (icon.len() <= crate::backend::MAX_ICON_BYTES).then(|| icon.to_vec());
        }
        // References lack embedded artwork. First resolve an installed
        // export, then look at the matching remote's local AppStream cache.
        let registry = aurora_apps::Registry::load();
        if let Some(icon) = registry
            .get(&self.reference.name)
            .and_then(|app| registry.app_icon_path(app, 64))
            .and_then(|path| crate::backend::read_icon(&path).ok().flatten())
        {
            return Some(icon);
        }
        let url = self.reference.url.as_deref()?.trim_end_matches('/');
        let user = user_installation_dir()
            .join("repo/config")
            .is_file()
            .then(|| Installation::new_user(gio::Cancellable::NONE).ok())
            .flatten();
        let system = Path::new("/var/lib/flatpak/repo/config")
            .is_file()
            .then(|| Installation::new_system(gio::Cancellable::NONE).ok())
            .flatten();
        let filename = format!("{}.png", self.reference.name);
        [user, system]
            .into_iter()
            .flatten()
            .filter_map(|installation| installation.list_remotes(gio::Cancellable::NONE).ok())
            .flatten()
            .filter(|remote| {
                remote
                    .url()
                    .is_some_and(|value| value.trim_end_matches('/') == url)
            })
            .filter_map(|remote| remote.appstream_dir(Some(&self.arch))?.path())
            .find_map(|path| {
                ["64x64", "128x128"].into_iter().find_map(|size| {
                    crate::backend::read_icon(&path.join("icons").join(size).join(&filename))
                        .ok()
                        .flatten()
                })
            })
    }

    pub fn open(path: &Path) -> Result<Self> {
        let file = OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
            .open(path)
            .with_context(|| format!("reading {}", path.display()))?;
        let stat = file.metadata()?;
        ensure!(stat.is_file(), "selected file is not a regular file");
        let extension = path.extension().unwrap_or_default();
        if extension.eq_ignore_ascii_case("flatpakref") {
            const MAX_REF_BYTES: u64 = 1024 * 1024;
            let mut data = Vec::new();
            file.take(MAX_REF_BYTES + 1).read_to_end(&mut data)?;
            ensure!(
                data.len() as u64 <= MAX_REF_BYTES,
                "Flatpak reference is too large"
            );
            // Read identity using the same key-file rules as the transaction.
            // Duplicate sections and escape sequences must preview the ref
            // that Flatpak will actually deploy.
            let keyfile = glib::KeyFile::new();
            let text = std::str::from_utf8(&data)?;
            ensure!(!text.contains('\0'), "invalid Flatpak reference");
            keyfile.load_from_data(text, glib::KeyFileFlags::NONE)?;
            let section = "Flatpak Ref";
            let mut reference = FlatpakRef::for_remote(keyfile.string(section, "Name")?.into());
            if let Ok(branch) = keyfile.string(section, "Branch") {
                reference.branch = branch.into();
            }
            reference.url = Some(keyfile.string(section, "Url")?.into());
            reference.runtime_repo = keyfile.string(section, "RuntimeRepo").ok().map(Into::into);
            reference.title = keyfile.string(section, "Title").ok().map(Into::into);
            reference.summary = keyfile.string(section, "Comment").ok().map(Into::into);
            reference.is_runtime = keyfile.boolean(section, "IsRuntime").unwrap_or(false);
            ensure!(
                reference.url.as_deref().is_some_and(|url| !url.is_empty()),
                "missing repository URL"
            );
            let arch: String = keyfile
                .string(section, "Arch")
                .ok()
                .or_else(libflatpak::default_arch)
                .context("Flatpak has no default architecture")?
                .into();
            let kind = if reference.is_runtime {
                "runtime"
            } else {
                "app"
            };
            let parsed = libflatpak::Ref::parse(&format!(
                "{kind}/{}/{arch}/{}",
                reference.name, reference.branch
            ))?;
            ensure!(
                parsed.name().as_deref() == Some(reference.name.as_str())
                    && parsed.arch().as_deref() == Some(arch.as_str())
                    && parsed.branch().as_deref() == Some(reference.branch.as_str()),
                "invalid Flatpak ref components"
            );
            return Ok(Self {
                input: Input::Reference(data),
                installed_size: 0,
                reference,
                arch,
            });
        }
        ensure!(
            extension.eq_ignore_ascii_case("flatpak"),
            "expected a Flatpak bundle"
        );
        let bundle = BundleRef::new(&open_bundle(&file)).context("reading Flatpak bundle")?;
        let metadata = bundle.metadata().context("bundle has no metadata")?;
        let mut reference = parse_ref(std::str::from_utf8(&metadata)?)
            .filter(|reference| reference.from_bundle)
            .context("bundle has no usable metadata")?;
        reference.name = bundle.name().context("bundle has no ref name")?.into();
        reference.branch = bundle.branch().context("bundle has no ref branch")?.into();
        reference.is_runtime = bundle.kind() == RefKind::Runtime;
        reference.runtime_repo = bundle.runtime_repo_url().map(Into::into);
        let arch = bundle.arch().context("bundle has no architecture")?.into();
        let commit = bundle.commit().context("bundle has no commit")?.into();
        Ok(Self {
            input: Input::Bundle { file, stat, commit },
            installed_size: bundle.installed_size(),
            reference,
            arch,
        })
    }

    pub fn issues(&self) -> Result<Vec<aurora_apps::compatibility::Issue>> {
        use aurora_apps::compatibility::{architecture_issue, check_space};
        let mut issues: Vec<_> = architecture_issue(&self.arch).into_iter().collect();
        // A remote reference has no local size estimate. Flatpak checks the
        // resolved deployment and missing runtimes during its transaction.
        check_space(&mut issues, &user_installation_dir(), self.installed_size)?;
        Ok(issues)
    }

    fn kind(&self) -> RefKind {
        if self.reference.is_runtime {
            RefKind::Runtime
        } else {
            RefKind::App
        }
    }

    fn installed_in(
        &self,
        installation: &Installation,
        cancel: Option<&gio::Cancellable>,
    ) -> Result<Option<libflatpak::InstalledRef>> {
        match installation.installed_ref(
            self.kind(),
            &self.reference.name,
            Some(&self.arch),
            Some(&self.reference.branch),
            cancel,
        ) {
            Ok(installed) => Ok(Some(installed)),
            Err(error) if error.matches(libflatpak::Error::NotInstalled) => Ok(None),
            Err(error) => Err(error).context("checking the user Flatpak installation"),
        }
    }

    pub fn is_installed(&self) -> Result<bool> {
        // Opening an Installation can initialize its OSTree repository.
        // A first-run preview should leave the user's store untouched.
        if !user_installation_dir().join("repo/config").try_exists()? {
            return Ok(false);
        }
        Ok(self
            .installed_in(&Installation::new_user(gio::Cancellable::NONE)?, None)?
            .is_some())
    }

    fn launch_target(&self) -> Option<Launch> {
        (!self.reference.is_runtime).then(|| Launch::Flatpak {
            id: self.reference.name.clone(),
            arch: self.arch.clone(),
            branch: self.reference.branch.clone(),
        })
    }

    pub fn install(
        &self,
        replace: bool,
        cancel: &gio::Cancellable,
        report: impl Fn(Progress) + 'static,
    ) -> Result<Option<Launch>> {
        ensure!(self.issues()?.is_empty(), "incompatible Flatpak");
        // Flatpak and OSTree dispatch progress on the worker's thread-default
        // context. The GUI can cancel without killing a deployment process.
        glib::MainContext::new().with_thread_default(|| {
            let user = Installation::new_user(Some(cancel))?;
            let installed = self.installed_in(&user, Some(cancel))?;
            ensure!(
                replace || installed.is_none(),
                "the package was installed after inspection; reopen it to confirm replacement"
            );
            let transaction = Transaction::for_installation(&user, Some(cancel))?;
            transaction.set_no_interaction(true);
            transaction.set_default_arch(&self.arch);
            transaction.set_reinstall(replace);
            transaction.add_default_dependency_sources();
            transaction.connect_add_new_remote(|_, _, _, _, _| true);
            match &self.input {
                Input::Reference(data) => {
                    transaction.add_install_flatpakref(&glib::Bytes::from(data.as_slice()))?;
                }
                Input::Bundle {
                    file,
                    stat: before,
                    commit,
                } => {
                    let after = file.metadata()?;
                    ensure!(
                        before.len() == after.len()
                            && before.mtime() == after.mtime()
                            && before.mtime_nsec() == after.mtime_nsec()
                            && before.ctime() == after.ctime()
                            && before.ctime_nsec() == after.ctime_nsec(),
                        "the bundle changed after inspection"
                    );
                    // Libflatpak treats the same commit as already installed,
                    // even with reinstall enabled.
                    if installed
                        .as_ref()
                        .and_then(|value| value.commit())
                        .as_deref()
                        == Some(commit.as_str())
                    {
                        return Ok(self.launch_target());
                    }
                    transaction.add_install_bundle(&open_bundle(file), None)?;
                }
            }
            report(Progress {
                stage: Stage::Resolve,
                fraction: 0.0,
                target: None,
            });
            let report = Rc::new(report);
            let completed = Cell::new(0);
            let total = Rc::new(Cell::new(1));
            let ready_total = Rc::clone(&total);
            let kind = if self.reference.is_runtime {
                "runtime"
            } else {
                "app"
            };
            let expected = format!(
                "{kind}/{}/{}/{}",
                self.reference.name, self.arch, self.reference.branch
            );
            let completed_target = Rc::new(Cell::new(false));
            let done = Rc::clone(&completed_target);
            let done_ref = expected.clone();
            transaction.connect_operation_done(move |_, operation, _, _| {
                if operation.get_ref().as_deref() == Some(done_ref.as_str()) {
                    done.set(true);
                }
            });
            let expected_commit = match &self.input {
                Input::Bundle { commit, .. } => Some(commit.clone()),
                Input::Reference(_) => None,
            };
            let ready_cancel = cancel.clone();
            transaction.connect_ready(move |transaction| {
                let operations = transaction.operations();
                ready_total.set(operations.len().max(1));
                !ready_cancel.is_cancelled()
                    && expected_commit.as_ref().is_none_or(|commit| {
                        operations.iter().any(|op| {
                            op.get_ref().as_deref() == Some(expected.as_str())
                                && op.commit().as_deref() == Some(commit.as_str())
                        })
                    })
            });
            transaction.connect_new_operation(move |_, operation, progress| {
                let index = completed.get();
                completed.set(index + 1);
                let total = total.get().max(index + 1);
                let target = operation
                    .get_ref()
                    .and_then(|value| value.split('/').nth(1).map(str::to_owned));
                let report = Rc::clone(&report);
                let report_progress = move |progress: &libflatpak::TransactionProgress| {
                    let percent = progress.progress().clamp(0, 100);
                    report(Progress {
                        stage: if percent == 100 {
                            Stage::Deploy
                        } else {
                            Stage::Download
                        },
                        fraction: ((index as f32 + percent as f32 / 100.0) / total as f32)
                            .min(0.95),
                        target: target.clone(),
                    });
                };
                report_progress(progress);
                progress.connect_changed(report_progress);
            });
            let result = transaction.run(Some(cancel));
            // A late cancellation can stop a related operation after the
            // requested app was already deployed. Report the actual result.
            if !cancel.is_cancelled() || !completed_target.get() {
                result?;
            }
            ensure!(
                self.installed_in(&user, None)?.is_some(),
                "the Flatpak ref was not deployed"
            );
            Ok(self.launch_target())
        })?
    }
}

fn user_installation_dir() -> PathBuf {
    std::env::var_os("FLATPAK_USER_DIR")
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| glib::user_data_dir().join("flatpak"))
}

fn open_bundle(file: &File) -> gio::File {
    gio::File::for_path(format!("/proc/self/fd/{}", file.as_raw_fd()))
}

pub fn main() -> Result<()> {
    let arguments: Vec<_> = std::env::args_os().skip(1).collect();
    if arguments.iter().any(|arg| arg == "--help" || arg == "-h") {
        println!(
            "aurora-flatpak [--describe] <file.flatpakref|file.flatpak>\n\
             aurora-flatpak install [--replace] <file.flatpakref|file.flatpak>"
        );
        return Ok(());
    }
    let install_mode = arguments.first().is_some_and(|arg| arg == "install");
    let replace = arguments.iter().any(|arg| arg == "--replace");
    let path = arguments
        .iter()
        .skip(usize::from(install_mode))
        .find(|arg| !arg.as_encoded_bytes().starts_with(b"-"))
        .map(PathBuf::from)
        .context("no .flatpakref or .flatpak given")?;
    if !matches!(
        aurora_apps::PackageInstaller::for_path(&path),
        Some(aurora_apps::PackageInstaller::Flatpak)
    ) {
        bail!("{} is not a .flatpakref or .flatpak file", path.display());
    }
    if install_mode {
        let source = Source::open(&path)?;
        let issues = source.issues()?;
        ensure!(issues.is_empty(), "incompatible Flatpak: {issues:?}");
        let cancel = gio::Cancellable::new();
        source.install(replace, &cancel, |_| {})?;
        println!("installed {}", source.reference.name);
        return Ok(());
    }
    if arguments.iter().any(|arg| arg == "--describe") {
        print_summary(&Source::open(&path)?.reference, &path);
        return Ok(());
    }
    crate::open(path)
}

fn print_summary(reference: &FlatpakRef, path: &Path) {
    println!("file:      {}", path.display());
    println!("id:        {}", reference.name);
    println!("branch:    {}", reference.branch);
    if let Some(title) = &reference.title {
        println!("title:     {title}");
    }
    if let Some(summary) = &reference.summary {
        println!("summary:   {summary}");
    }
    if let Some(runtime) = reference.runtime() {
        println!("runtime:   {runtime}");
    }
    if let Some(repo) = &reference.runtime_repo {
        println!("runtime repository: {repo}");
    }
    let permissions = reference.permissions();
    if !reference.from_bundle {
        println!("access:    unavailable in the reference file");
    } else if permissions.is_empty() {
        println!("access:    none listed in preview");
    } else {
        println!("access:");
        for permission in permissions {
            println!(
                "  - {} ({})",
                permission.label,
                format!("{:?}", permission.risk).to_ascii_lowercase()
            );
        }
    }
    println!("verdict:   {}", reference.risk_summary());
}
