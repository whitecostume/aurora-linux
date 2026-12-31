use super::*;
use std::io::{Read, Write};
use std::net::TcpListener;

#[test]
fn disabled_by_default_and_requires_explicit_consent() {
    let mut cfg = CloudPinyinConfig::default();
    assert!(!cfg.enabled);
    assert!(!cfg.is_active(false));
    assert!(cfg.set_enabled(true, false).is_err());
    assert!(!cfg.enabled);
    cfg.set_enabled(true, true).unwrap();
    assert!(cfg.is_active(false));
    assert!(!cfg.is_active(true), "safe mode must suppress cloud pinyin");
}

#[test]
fn parses_google_baidu_and_custom_json_responses() {
    let google = r#"["SUCCESS",[["jiguang",["极光","激光"]]]]"#;
    assert_eq!(parse_cloud_response(google).as_deref(), Some("极光"));

    let baidu = r#"{"status":"T","result":[[["黑神话悟空",5,{"pinyin":"heishenhuawukong"}]]]}"#;
    assert_eq!(parse_cloud_response(baidu).as_deref(), Some("黑神话悟空"));

    let custom = r#"{"candidate":"雾凇\u0007\u202e拼音"}"#;
    assert_eq!(parse_cloud_response(custom).as_deref(), Some("雾凇拼音"));
}

#[test]
fn local_mock_returns_candidate_fast_and_enforces_150ms_timeout() {
    // 1. Fast mock server -> returns cloud candidate cleanly.
    let fast = TcpListener::bind("127.0.0.1:0").unwrap();
    let fast_addr = fast.local_addr().unwrap();
    let fast_thread = std::thread::spawn(move || {
        if let Ok((mut stream, _)) = fast.accept() {
            let mut req = [0u8; 512];
            let _ = stream.read(&mut req);
            let body = r#"{"candidate":"黑神话悟空"}"#;
            let resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                body.len(),
                body
            );
            let _ = stream.write_all(resp.as_bytes());
        }
    });

    let cfg = CloudPinyinConfig {
        enabled: true,
        provider: CloudProvider::Custom,
        custom_url: format!("http://{fast_addr}/cloud"),
        timeout_ms: 150,
        consent_confirmed: true,
    };
    // Sensitive fields must NEVER trigger a network request.
    let blocked = query_cloud_pinyin(&cfg, "heishenhuawukong", true, false);
    assert_eq!(blocked.candidate, None);

    let ok = query_cloud_pinyin(&cfg, "heishenhuawukong", false, false);
    fast_thread.join().unwrap();
    assert_eq!(ok.candidate.as_deref(), Some("黑神话悟空"));
    assert!(!ok.timed_out);

    // 2. Slow mock server (400 ms) -> times out at <= 150 ms without blocking.
    let slow = TcpListener::bind("127.0.0.1:0").unwrap();
    let slow_addr = slow.local_addr().unwrap();
    let slow_thread = std::thread::spawn(move || {
        if let Ok((mut stream, _)) = slow.accept() {
            let mut req = [0u8; 512];
            let _ = stream.read(&mut req);
            std::thread::sleep(Duration::from_millis(400));
            let _ = stream.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\n{}");
        }
    });
    let slow_cfg = CloudPinyinConfig {
        custom_url: format!("http://{slow_addr}/slow"),
        timeout_ms: 100,
        ..cfg
    };
    let t0 = Instant::now();
    let timed = query_cloud_pinyin(&slow_cfg, "jiguang", false, false);
    let wall = t0.elapsed();
    assert_eq!(timed.candidate, None);
    assert!(timed.timed_out);
    assert!(
        wall < Duration::from_millis(320),
        "cloud timeout must not wait for 400 ms server, took {wall:?}"
    );
    slow_thread.join().unwrap();
}
