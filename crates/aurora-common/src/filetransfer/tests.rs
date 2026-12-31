use super::*;

#[test]
fn sandbox_uri_formatting_encodes_spaces_and_cjk() {
    let paths = vec![
        "/app/home/portal/测试 文档.txt".to_string(),
        "/app/home/portal/hello#1.png".to_string(),
    ];
    let uris = format_sandbox_uri_list(&paths);
    assert!(
        uris.contains("file:///app/home/portal/%E6%B5%8B%E8%AF%95%20%E6%96%87%E6%A1%A3.txt\r\n")
    );
    assert!(uris.contains("file:///app/home/portal/hello%231.png\r\n"));
    let parsed = parse_local_paths("text/uri-list", &uris);
    assert_eq!(
        parsed,
        vec![
            PathBuf::from("/app/home/portal/测试 文档.txt"),
            PathBuf::from("/app/home/portal/hello#1.png"),
        ]
    );
}
