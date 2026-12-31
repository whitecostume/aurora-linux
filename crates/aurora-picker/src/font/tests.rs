use super::*;

#[test]
fn installing_the_same_bytes_twice_keeps_one_font() {
    let directory = tempfile::tempdir().unwrap();
    let data = &[0, 1, 0, 0, 4];
    install_font(data, directory.path()).unwrap();
    install_font(data, directory.path()).unwrap();
    let files: Vec<_> = fs::read_dir(directory.path()).unwrap().collect();
    assert_eq!(files.len(), 1);
    assert_eq!(fs::read(files[0].as_ref().unwrap().path()).unwrap(), data);
}
