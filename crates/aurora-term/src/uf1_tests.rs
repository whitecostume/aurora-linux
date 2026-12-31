use super::*;

#[test]
fn scrollbar_geometry_tracks_viewport_and_inverts_drag_offset() {
    assert!(ScrollbarGeometry::compute(900, 600, 24, 0, 0).is_none());
    let bottom = ScrollbarGeometry::compute(900, 600, 24, 100, 0).unwrap();
    assert_eq!(
        bottom.thumb_y + bottom.thumb_h,
        bottom.track_y + bottom.track_h
    );
    let top = ScrollbarGeometry::compute(900, 600, 24, 100, 100).unwrap();
    assert_eq!(top.thumb_y, top.track_y);
    let mid = ScrollbarGeometry::compute(900, 600, 24, 100, 50).unwrap();
    assert!(mid.thumb_y > top.thumb_y && mid.thumb_y < bottom.thumb_y);
    assert_eq!(
        bottom.offset_for_thumb_top(f64::from(top.thumb_y), 100),
        100
    );
    assert_eq!(
        bottom.offset_for_thumb_top(f64::from(bottom.thumb_y), 100),
        0
    );
    assert!((bottom.offset_for_thumb_top(f64::from(mid.thumb_y), 100) as i32 - 50).abs() <= 1);
}

#[test]
fn edge_auto_scroll_triggers_at_top_and_bottom_and_stops_at_extents() {
    assert_eq!(
        edge_scroll_direction_for(Some((200.0, 2.0)), 900, 600, 50, 0, false),
        1
    );
    assert_eq!(
        edge_scroll_direction_for(Some((200.0, 2.0)), 900, 600, 50, 50, false),
        0
    );
    assert_eq!(
        edge_scroll_direction_for(Some((200.0, 596.0)), 900, 600, 50, 20, false),
        -1
    );
    assert_eq!(
        edge_scroll_direction_for(Some((200.0, 596.0)), 900, 600, 50, 0, false),
        0
    );
    assert_eq!(
        edge_scroll_direction_for(Some((200.0, 300.0)), 900, 600, 50, 20, false),
        0
    );
    // Dragging a selection into the top-right / bottom-right corner still auto-scrolls.
    assert_eq!(
        edge_scroll_direction_for(Some((895.0, 2.0)), 900, 600, 50, 0, false),
        0
    );
    assert_eq!(
        edge_scroll_direction_for(Some((895.0, 2.0)), 900, 600, 50, 0, true),
        1
    );
    assert_eq!(edge_scroll_direction_for(None, 900, 600, 50, 20, false), 0);
}

#[test]
fn cross_screen_drag_selection_extends_with_scroll_and_copies_complete_text() {
    let dims = TermDims { cols: 40, rows: 10 };
    let events = TermEvents {
        title: Arc::new(Mutex::new(None)),
        writer: Arc::new(Mutex::new(Box::new(std::io::sink()))),
    };
    let mut term = Term::new(Default::default(), &dims, events);
    let mut proc: Processor = Processor::new();
    for i in 1..=35 {
        let line = format!("LINE-{i:02}\r\n");
        proc.advance(&mut term, line.as_bytes());
    }
    assert!(term.grid().history_size() >= 20);
    select_all(&mut term);
    let all = term.selection_to_string().unwrap();
    assert!(all.starts_with("LINE-01\n"));
    assert_eq!(all.trim_end().lines().count(), 35);
    assert!(all.trim_end().ends_with("LINE-35"));
    // Start selection on bottom screen row 8 (LINE-34), then auto-scroll up 15 lines
    // and extend selection to top row 0 so the selection spans multiple screens.
    let start_offset = term.grid().display_offset() as i32;
    let start = Point::new(Line(8 - start_offset), Column(0));
    term.selection = Some(Selection::new(SelectionType::Simple, start, Side::Left));
    for _ in 0..15 {
        term.scroll_display(Scroll::Delta(1));
        let off = term.grid().display_offset() as i32;
        let end = Point::new(Line(-off), Column(0));
        term.selection.as_mut().unwrap().update(end, Side::Left);
    }
    let copied = term
        .selection_to_string()
        .expect("selection must produce text");
    let lines: Vec<&str> = copied.lines().collect();
    assert!(
        lines.len() >= 18,
        "expected cross-screen selection >= 18 lines, got {}",
        lines.len()
    );
    assert!(
        copied.contains("LINE-15"),
        "missing earlier scrolled line in: {copied}"
    );
    assert!(
        copied.contains("LINE-32"),
        "missing bottom line in: {copied}"
    );
}

#[test]
fn pty_echo_guard_detects_password_prompt_echo_off() {
    let pair = native_pty_system()
        .openpty(PtySize {
            rows: 24,
            cols: 80,
            pixel_width: 0,
            pixel_height: 0,
        })
        .expect("openpty");
    let fd = pair.master.as_raw_fd().expect("master raw fd");
    assert!(pty_echo_enabled(fd), "fresh PTY has ECHO enabled");

    let mut termios: libc::termios = unsafe { std::mem::zeroed() };
    assert_eq!(unsafe { libc::tcgetattr(fd, &mut termios) }, 0);
    termios.c_lflag &= !libc::ECHO;
    assert_eq!(unsafe { libc::tcsetattr(fd, libc::TCSANOW, &termios) }, 0);
    assert!(
        !pty_echo_enabled(fd),
        "PTY with ECHO cleared must disable IME text-input"
    );

    termios.c_lflag |= libc::ECHO;
    assert_eq!(unsafe { libc::tcsetattr(fd, libc::TCSANOW, &termios) }, 0);
    assert!(
        pty_echo_enabled(fd),
        "PTY with ECHO restored must re-enable IME text-input"
    );
}
