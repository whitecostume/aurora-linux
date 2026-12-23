//! Dedicated render thread that replays immutable [`Snapshot`]s with
//! latest-wins coalescing so UI input never stalls on painting.

use crate::Snapshot;
use std::{
    sync::{
        Arc, Condvar, Mutex,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    thread::{self, JoinHandle},
    time::Instant,
};

/// One frame handed from the UI thread to the render thread.
#[derive(Clone)]
pub struct FrameJob {
    pub revision: u64,
    pub snapshot: Snapshot,
    pub logical_width: i32,
    pub logical_height: i32,
    pub scale_120: u32,
}

/// Snapshot of render-thread progress and coalescing metrics.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct WorkerStats {
    pub submitted_frames: u64,
    pub presented_frames: u64,
    pub coalesced_frames: u64,
    pub skipped_idle_frames: u64,
    pub last_presented_revision: u64,
    pub last_render_ns: u64,
}

struct Shared {
    pending: Mutex<Option<FrameJob>>,
    wake: Condvar,
    done: Condvar,
    shutdown: AtomicBool,
    submitted: AtomicU64,
    presented: AtomicU64,
    coalesced: AtomicU64,
    skipped_idle: AtomicU64,
    last_revision: AtomicU64,
    last_render_ns: AtomicU64,
    in_flight: Mutex<bool>,
}

/// Background renderer receiving immutable snapshots from the UI thread.
///
/// Submitting a new snapshot while the worker is busy replaces any queued
/// unpainted snapshot (latest-wins), keeping input latency bounded under rapid
/// pointer/scroll/animation bursts.
pub struct RenderWorker {
    shared: Arc<Shared>,
    thread: Option<JoinHandle<()>>,
}

impl RenderWorker {
    /// Spawn a render thread that owns `render_fn`. `render_fn` receives each
    /// coalesced [`FrameJob`] and returns `Ok(true)` when a frame was actually
    /// painted/presented or `Ok(false)` when an identical stationary snapshot
    /// was skipped.
    pub fn spawn<F>(mut render_fn: F) -> Self
    where
        F: FnMut(&FrameJob) -> Result<bool, String> + Send + 'static,
    {
        let shared = Arc::new(Shared {
            pending: Mutex::new(None),
            wake: Condvar::new(),
            done: Condvar::new(),
            shutdown: AtomicBool::new(false),
            submitted: AtomicU64::new(0),
            presented: AtomicU64::new(0),
            coalesced: AtomicU64::new(0),
            skipped_idle: AtomicU64::new(0),
            last_revision: AtomicU64::new(0),
            last_render_ns: AtomicU64::new(0),
            in_flight: Mutex::new(false),
        });
        let worker_shared = Arc::clone(&shared);
        let thread = thread::Builder::new()
            .name("aurora-render".to_string())
            .spawn(move || {
                let mut last_presented: Option<(Snapshot, i32, i32, u32)> = None;
                loop {
                    let job = {
                        let mut guard = worker_shared.pending.lock().unwrap();
                        loop {
                            if let Some(job) = guard.take() {
                                break job;
                            }
                            if worker_shared.shutdown.load(Ordering::Acquire) {
                                return;
                            }
                            guard = worker_shared.wake.wait(guard).unwrap();
                        }
                    };
                    {
                        *worker_shared.in_flight.lock().unwrap() = true;
                    }
                    let same_as_last = last_presented.as_ref().is_some_and(|(prev, w, h, s)| {
                        *w == job.logical_width
                            && *h == job.logical_height
                            && *s == job.scale_120
                            && job.snapshot.damage_since(prev).is_empty()
                    });
                    if same_as_last {
                        worker_shared.skipped_idle.fetch_add(1, Ordering::Relaxed);
                        worker_shared
                            .last_revision
                            .store(job.revision, Ordering::Release);
                    } else {
                        let started = Instant::now();
                        match render_fn(&job) {
                            Ok(true) => {
                                let elapsed = started.elapsed().as_nanos() as u64;
                                worker_shared
                                    .last_render_ns
                                    .store(elapsed, Ordering::Relaxed);
                                worker_shared.presented.fetch_add(1, Ordering::Relaxed);
                                worker_shared
                                    .last_revision
                                    .store(job.revision, Ordering::Release);
                                last_presented = Some((
                                    job.snapshot,
                                    job.logical_width,
                                    job.logical_height,
                                    job.scale_120,
                                ));
                            }
                            Ok(false) => {
                                worker_shared.skipped_idle.fetch_add(1, Ordering::Relaxed);
                                worker_shared
                                    .last_revision
                                    .store(job.revision, Ordering::Release);
                            }
                            Err(_) => {
                                worker_shared
                                    .last_revision
                                    .store(job.revision, Ordering::Release);
                            }
                        }
                    }
                    {
                        let mut busy = worker_shared.in_flight.lock().unwrap();
                        *busy = false;
                        worker_shared.done.notify_all();
                    }
                }
            })
            .expect("spawning aurora render thread");
        Self {
            shared,
            thread: Some(thread),
        }
    }

    /// Hand an immutable snapshot to the render thread without blocking on the
    /// paint. If an older unpainted snapshot is still queued, it is replaced.
    pub fn submit(&self, job: FrameJob) {
        self.shared.submitted.fetch_add(1, Ordering::Relaxed);
        let mut guard = self.shared.pending.lock().unwrap();
        if guard.replace(job).is_some() {
            self.shared.coalesced.fetch_add(1, Ordering::Relaxed);
        }
        self.shared.wake.notify_one();
    }

    /// Wait until all currently queued work has finished painting. Useful for
    /// tests and clean resize handshakes.
    pub fn flush(&self) {
        let mut busy = self.shared.in_flight.lock().unwrap();
        loop {
            let has_pending = self.shared.pending.lock().unwrap().is_some();
            if !*busy && !has_pending {
                break;
            }
            busy = self.shared.done.wait(busy).unwrap();
        }
    }

    pub fn stats(&self) -> WorkerStats {
        WorkerStats {
            submitted_frames: self.shared.submitted.load(Ordering::Relaxed),
            presented_frames: self.shared.presented.load(Ordering::Relaxed),
            coalesced_frames: self.shared.coalesced.load(Ordering::Relaxed),
            skipped_idle_frames: self.shared.skipped_idle.load(Ordering::Relaxed),
            last_presented_revision: self.shared.last_revision.load(Ordering::Acquire),
            last_render_ns: self.shared.last_render_ns.load(Ordering::Relaxed),
        }
    }
}

impl Drop for RenderWorker {
    fn drop(&mut self) {
        self.shared.shutdown.store(true, Ordering::Release);
        {
            let _guard = self.shared.pending.lock().unwrap();
            self.shared.wake.notify_all();
        }
        if let Some(handle) = self.thread.take() {
            let _ = handle.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Fill, Node, Rect, Scene};
    use aurora_common::{settings::Settings, theme::Theme};
    use std::time::Duration;

    #[test]
    fn ui_input_stays_unblocked_during_paint_and_burst_displays_latest() {
        let theme = Theme::from(&Settings::default());
        let mut root = Node::new(0, Rect::xywh(0, 0, 100, 100));
        root.fill = Some(Fill::Surface);
        let mut tile = Node::new(1, Rect::xywh(0, 0, 20, 20));
        tile.fill = Some(Fill::Accent);
        root.children.push(tile);
        let mut scene = Scene::new(root, theme);

        let painted_revs = Arc::new(Mutex::new(Vec::<u64>::new()));
        let painted_clone = Arc::clone(&painted_revs);
        let worker = RenderWorker::spawn(move |job| {
            // Simulate a slow GPU/CPU paint (30 ms) while the UI thread keeps
            // handling rapid pointer/key input.
            thread::sleep(Duration::from_millis(30));
            painted_clone.lock().unwrap().push(job.revision);
            Ok(true)
        });

        let ui_started = Instant::now();
        let mut handled_inputs = 0u32;
        for rev in 1..=12u64 {
            let x = (rev as i32) * 5;
            scene
                .edit(&[0], |n| n.bounds = Rect::xywh(x, 0, 20, 20))
                .unwrap();
            worker.submit(FrameJob {
                revision: rev,
                snapshot: scene.snapshot(),
                logical_width: 100,
                logical_height: 100,
                scale_120: 120,
            });
            handled_inputs += 1;
            thread::sleep(Duration::from_millis(1));
        }
        let ui_elapsed = ui_started.elapsed();
        assert_eq!(handled_inputs, 12);
        // If submit blocked on the 30 ms paint, 12 frames would take >= 360 ms.
        assert!(
            ui_elapsed < Duration::from_millis(150),
            "UI thread blocked during rendering: {ui_elapsed:?}"
        );

        worker.flush();
        let stats = worker.stats();
        assert_eq!(stats.submitted_frames, 12);
        assert_eq!(stats.last_presented_revision, 12);
        assert!(
            stats.coalesced_frames >= 6,
            "expected rapid burst to coalesce intermediate snapshots: {stats:?}"
        );
        let revs = painted_revs.lock().unwrap();
        assert_eq!(*revs.last().unwrap(), 12);
    }

    #[test]
    fn stationary_resubmission_is_skipped_without_repainting() {
        let theme = Theme::from(&Settings::default());
        let mut root = Node::new(0, Rect::xywh(0, 0, 64, 64));
        root.fill = Some(Fill::Surface);
        let snap = root.snapshot(&theme);

        let paints = Arc::new(AtomicU64::new(0));
        let paints_clone = Arc::clone(&paints);
        let worker = RenderWorker::spawn(move |_job| {
            paints_clone.fetch_add(1, Ordering::Relaxed);
            Ok(true)
        });

        for rev in 1..=5 {
            worker.submit(FrameJob {
                revision: rev,
                snapshot: snap.clone(),
                logical_width: 64,
                logical_height: 64,
                scale_120: 120,
            });
            worker.flush();
        }
        let stats = worker.stats();
        assert_eq!(paints.load(Ordering::Relaxed), 1);
        assert_eq!(stats.presented_frames, 1);
        assert_eq!(stats.skipped_idle_frames, 4);
    }
}
