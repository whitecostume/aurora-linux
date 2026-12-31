use super::*;
#[test]
fn live_sessions_are_isolated() {
    let temp = tempfile::tempdir().unwrap();
    let mut a = Session::create(temp.path()).unwrap();
    let b = Session::create(temp.path()).unwrap();
    let mut tab = Tab::blank();
    tab.doc.insert("draft");
    a.snapshot(&[tab]).unwrap();
    assert!(b.available().is_none());
    assert_eq!(fs::read_to_string(a.dir.join("0.txt")).unwrap(), "draft");
    a._lock.unlock().unwrap();
    assert_eq!(b.available(), Some(a.dir.clone()));
    drop(a);
    assert!(b.available().is_none());
}
