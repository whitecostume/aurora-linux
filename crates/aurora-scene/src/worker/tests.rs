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
