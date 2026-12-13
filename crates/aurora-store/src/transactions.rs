use std::collections::VecDeque;

use serde::{Deserialize, Serialize};
use zbus::{blocking, fdo};

use super::*;

const SERVICE: &str = "org.aurora.Store1";
const PATH: &str = "/org/aurora/Store1";

struct RunningJob {
    view: Job,
    receiver: Receiver<JobEvent>,
    cancel: Arc<AtomicBool>,
}

struct Queue {
    epoch: u64,
    revision: u64,
    jobs: Vec<RunningJob>,
    queued: VecDeque<QueuedJob>,
    failures: HashMap<String, InstallFailure>,
    outcomes: VecDeque<(u64, JobOutcome)>,
}

impl Queue {
    fn start_queued_jobs(&mut self) {
        // Removals change the dependency set the installs resolve against.
        while let Some(next) = self.queued.front() {
            if self.jobs.len() >= INSTALL_SLOTS
                || self.jobs.iter().any(|job| job.view.kind == JobKind::Remove)
                || (next.kind == JobKind::Remove && !self.jobs.is_empty())
            {
                break;
            }
            let request = self.queued.pop_front().expect("a request was queued");
            self.start_job(request);
        }
    }

    fn start_job(
        &mut self,
        QueuedJob {
            kind,
            app,
            target,
            name,
        }: QueuedJob,
    ) {
        let scope = Scope::User;
        let appimage = target
            .as_ref()
            .and_then(|target| store::appimage_stem(&target.reference));
        let (program, arguments) = match kind {
            JobKind::Install => store::install_command(&app),
            JobKind::Remove if let Some(stem) = appimage => {
                let program = env::current_exe()
                    .map(|path| path.with_file_name("aurora-appimage"))
                    .unwrap_or_else(|_| PathBuf::from("/usr/bin/aurora-appimage"));
                (
                    program.to_string_lossy().into_owned(),
                    vec!["remove".into(), stem.into()],
                )
            }
            JobKind::Remove => {
                let (program, mut arguments) = store::uninstall_command(&app, scope);
                if let Some(target) = target {
                    *arguments.last_mut().expect("ref argument") = target.reference;
                }
                (program, arguments)
            }
        };
        let id = app.id.clone();
        let worker_name = name;
        let worker_id = id.clone();
        let prepare_flathub = kind == JobKind::Install && app.remote() == "flathub";
        let (sender, receiver) = mpsc::channel();
        let cancel = Arc::new(AtomicBool::new(false));
        let worker_cancel = Arc::clone(&cancel);
        let log_path = store_log_path((kind == JobKind::Install).then_some(&id));
        std::thread::spawn(move || {
            run_flatpak_worker(
                program,
                arguments,
                kind,
                worker_id,
                worker_name,
                sender,
                worker_cancel,
                log_path,
                scope,
                prepare_flathub,
            );
        });
        self.jobs.push(RunningJob {
            view: Job {
                kind,
                id,
                app,
                started: SystemTime::now(),
                percent: None,
                cancelling: false,
            },
            receiver,
            cancel,
        });
    }

    fn finish(&mut self, outcome: JobOutcome) {
        self.revision += 1;
        self.outcomes.push_back((self.revision, outcome));
        if self.outcomes.len() > 32 {
            self.outcomes.pop_front();
        }
    }

    fn tick(&mut self) {
        let mut completed = Vec::new();
        self.jobs.retain_mut(|job| {
            loop {
                match job.receiver.try_recv() {
                    Ok(JobEvent::Progress { percent }) => {
                        if job.view.percent != percent {
                            job.view.percent = percent;
                            self.revision += 1;
                        }
                    }
                    Ok(JobEvent::Finished(outcome)) => {
                        if let JobOutcome::InstallFailed { id, line, .. } = &outcome {
                            self.failures.insert(
                                id.clone(),
                                InstallFailure {
                                    app: job.view.app.clone(),
                                    line: line.clone(),
                                },
                            );
                        }
                        completed.push(outcome);
                        break false;
                    }
                    Err(TryRecvError::Empty) => break true,
                    Err(TryRecvError::Disconnected) => {
                        completed.push(JobOutcome::FinishedWithoutMessage(job.view.kind));
                        break false;
                    }
                }
            }
        });
        for outcome in completed {
            self.finish(outcome);
        }
        self.start_queued_jobs();
    }
}

struct Transactions(Arc<Mutex<Queue>>);

#[derive(Serialize)]
struct SnapshotRef<'a> {
    epoch: u64,
    revision: u64,
    jobs: Vec<&'a Job>,
    queued: &'a VecDeque<QueuedJob>,
    failures: &'a HashMap<String, InstallFailure>,
    outcomes: &'a VecDeque<(u64, JobOutcome)>,
}

#[derive(Deserialize)]
pub(super) struct Snapshot {
    epoch: u64,
    revision: u64,
    pub jobs: Vec<Job>,
    pub queued: Vec<QueuedJob>,
    pub failures: HashMap<String, InstallFailure>,
    pub outcomes: Vec<(u64, JobOutcome)>,
}

fn valid_request(request: &QueuedJob) -> bool {
    if request.kind == JobKind::Remove
        && let Some(target) = &request.target
        && let Some(stem) = store::appimage_stem(&target.reference)
    {
        return target.scope == Scope::User && aurora_apps::appimage_id(stem) == request.app.id;
    }
    if !aurora_apps::flatpak::valid_id(&request.app.id) {
        return false;
    }
    match request.kind {
        JobKind::Install => {
            let remote = request.app.remote();
            request.target.is_none()
                && remote.len() <= 255
                && remote
                    .as_bytes()
                    .first()
                    .is_some_and(u8::is_ascii_alphanumeric)
                && remote
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || b"._-".contains(&c))
        }
        JobKind::Remove => request.target.as_ref().is_none_or(|target| {
            target.scope == Scope::User
                && store::app_ref(&target.reference).as_deref() == Some(target.reference.as_str())
                && target.reference.split('/').nth(1) == Some(request.app.id.as_str())
        }),
    }
}

#[zbus::interface(name = "org.aurora.Store1")]
impl Transactions {
    fn enqueue(&self, request: &str) -> fdo::Result<()> {
        let request: QueuedJob = serde_json::from_str(request)
            .map_err(|error| fdo::Error::InvalidArgs(error.to_string()))?;
        if !valid_request(&request) {
            return Err(fdo::Error::InvalidArgs(
                "Invalid Flatpak transaction".into(),
            ));
        }
        let mut queue = self.0.lock().unwrap();
        if queue.jobs.iter().any(|job| job.view.id == request.app.id)
            || queue.queued.iter().any(|job| job.app.id == request.app.id)
        {
            return Ok(());
        }
        queue.failures.remove(&request.app.id);
        queue.queued.push_back(request);
        queue.start_queued_jobs();
        queue.revision += 1;
        Ok(())
    }

    fn cancel(&self, id: &str) {
        let mut queue = self.0.lock().unwrap();
        if let Some(job) = queue.jobs.iter_mut().find(|job| job.view.id == id) {
            if !job.view.cancelling {
                job.view.cancelling = true;
                job.cancel.store(true, Ordering::Relaxed);
                queue.revision += 1;
            }
        } else if let Some(index) = queue.queued.iter().position(|job| job.app.id == id)
            && let Some(job) = queue.queued.remove(index)
        {
            queue.finish(JobOutcome::Cancelled(job.name));
        }
    }

    fn snapshot(&self, epoch: u64, revision: u64) -> fdo::Result<String> {
        let queue = self.0.lock().unwrap();
        if (epoch, revision) == (queue.epoch, queue.revision) {
            return Ok(String::new());
        }
        serde_json::to_string(&SnapshotRef {
            epoch: queue.epoch,
            revision: queue.revision,
            jobs: queue.jobs.iter().map(|job| &job.view).collect(),
            queued: &queue.queued,
            failures: &queue.failures,
            outcomes: &queue.outcomes,
        })
        .map_err(|error| fdo::Error::Failed(error.to_string()))
    }
}

/// A systemd user unit owns this process and its Flatpak children. Closing a
/// Wayland client leaves both the queue and the status of its transactions here.
pub(super) fn serve() -> Result<()> {
    let queue = Arc::new(Mutex::new(Queue {
        epoch: SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)?
            .as_nanos() as u64,
        revision: 1,
        jobs: Vec::new(),
        queued: VecDeque::new(),
        failures: HashMap::new(),
        outcomes: VecDeque::new(),
    }));
    let _connection = blocking::connection::Builder::session()?
        .serve_at(PATH, Transactions(Arc::clone(&queue)))?
        .name(SERVICE)?
        .build()?;
    loop {
        queue.lock().unwrap().tick();
        std::thread::sleep(Duration::from_millis(40));
    }
}

#[derive(Default)]
pub(super) struct Client {
    proxy: Option<blocking::Proxy<'static>>,
    next_poll: Option<Instant>,
    epoch: u64,
    revision: u64,
}

impl Client {
    fn proxy(&mut self) -> Result<&blocking::Proxy<'static>> {
        if self.proxy.is_none() {
            let connection = blocking::connection::Builder::session()?
                .method_timeout(Duration::from_millis(750))
                .build()?;
            self.proxy = Some(blocking::Proxy::new_owned(
                connection, SERVICE, PATH, SERVICE,
            )?);
        }
        Ok(self.proxy.as_ref().expect("store proxy connected"))
    }

    pub(super) fn enqueue(&mut self, request: &QueuedJob) -> Result<()> {
        self.proxy()?
            .call::<_, _, ()>("Enqueue", &serde_json::to_string(request)?)?;
        self.next_poll = None;
        Ok(())
    }

    pub(super) fn cancel(&mut self, id: &str) -> Result<()> {
        self.proxy()?.call::<_, _, ()>("Cancel", &id)?;
        self.next_poll = None;
        Ok(())
    }

    pub(super) fn poll(&mut self) -> Result<Option<Snapshot>> {
        let now = Instant::now();
        if self.next_poll.is_some_and(|next| next > now) {
            return Ok(None);
        }
        self.next_poll = Some(now + Duration::from_millis(120));
        let cursor = (self.epoch, self.revision);
        let response: String = match self
            .proxy()
            .and_then(|proxy| Ok(proxy.call("Snapshot", &cursor)?))
        {
            Ok(response) => response,
            Err(error) => {
                self.proxy = None;
                self.next_poll = Some(now + Duration::from_secs(2));
                return Err(error);
            }
        };
        if response.is_empty() {
            return Ok(None);
        }
        let mut snapshot: Snapshot = serde_json::from_str(&response)?;
        if self.epoch == snapshot.epoch {
            snapshot
                .outcomes
                .retain(|(revision, _)| *revision > self.revision);
        } else if snapshot.jobs.is_empty() && snapshot.queued.is_empty() {
            // A newly opened window can report what finished in its absence.
            let latest = snapshot.outcomes.pop();
            snapshot.outcomes.clear();
            snapshot.outcomes.extend(latest);
        } else {
            snapshot.outcomes.clear();
        }
        self.epoch = snapshot.epoch;
        self.revision = snapshot.revision;
        Ok(Some(snapshot))
    }
}
