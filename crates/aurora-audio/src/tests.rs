use super::*;

#[test]
fn sink_labels_prefer_descriptions_and_ignore_unrelated_nodes() {
    let properties = " * node.name = \"alsa_output.0\"\n * node.description = \"USB 耳机\"";
    assert_eq!(sink_label(properties), Some("USB 耳机"));
    assert_eq!(
        sink_label("node.description = \"\"\nnode.nick = HDMI"),
        Some("HDMI")
    );
    assert_eq!(sink_label("node.name = output.1"), Some("output.1"));
    assert_eq!(sink_label("device.name = card.0"), None);
}

#[test]
fn a_plain_volume_line_parses() {
    assert_eq!(
        parse_get_volume("Volume: 0.42\n"),
        Some(Snapshot {
            volume: 42,
            muted: false
        })
    );
    assert_eq!(
        parse_get_volume("Volume: 1.00"),
        Some(Snapshot {
            volume: 100,
            muted: false
        })
    );
    assert_eq!(
        parse_get_volume("Volume: 0.00"),
        Some(Snapshot {
            volume: 0,
            muted: false
        })
    );
}

#[test]
fn the_muted_marker_is_recognised() {
    assert_eq!(
        parse_get_volume("Volume: 0.30 [MUTED]\n"),
        Some(Snapshot {
            volume: 30,
            muted: true
        })
    );
}

#[test]
fn a_fraction_above_one_is_clamped() {
    assert_eq!(
        parse_get_volume("Volume: 1.50"),
        Some(Snapshot {
            volume: 100,
            muted: false
        })
    );
}

#[test]
fn garbage_is_not_a_level() {
    assert_eq!(parse_get_volume(""), None);
    assert_eq!(parse_get_volume("no such object"), None);
    assert_eq!(parse_get_volume("0.5"), None);
    assert_eq!(parse_get_volume("Volume: loud"), None);
    assert_eq!(parse_get_volume("Volume: NaN"), None);
}

#[test]
fn percentages_accept_a_trailing_sign_but_not_a_fraction() {
    assert_eq!(parse_percent("50"), Some(50));
    assert_eq!(parse_percent(" 50% "), Some(50));
    assert_eq!(parse_percent("0"), Some(0));
    assert_eq!(
        parse_percent("250"),
        Some(100),
        "a hand-edited value clamps"
    );
    assert_eq!(parse_percent("0.5"), None, "a fraction is not a percentage");
    assert_eq!(parse_percent(""), None);
    assert_eq!(parse_percent("loud"), None);
}

#[test]
fn the_summary_says_muted_rather_than_a_number() {
    let muted = Snapshot {
        volume: 30,
        muted: true,
    };
    assert_eq!(muted.summary(), "已静音");
    assert_eq!(
        Snapshot {
            volume: 30,
            muted: false
        }
        .summary(),
        "30%"
    );
}

#[test]
fn a_missing_sink_is_an_error_not_a_zero_level() {
    let audio = Audio {
        program: PathBuf::from("/nonexistent/wpctl-for-test"),
        pw_dump: PathBuf::from("/nonexistent/pw-dump-for-test"),
    };
    assert!(audio.status().is_err());
    assert!(audio.set_volume(50).is_err());
    assert!(audio.full_state().is_err());
}
