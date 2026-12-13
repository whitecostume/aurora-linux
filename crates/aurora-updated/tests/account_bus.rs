//! Private D-Bus with deterministic policy and session fixtures, real Fedora
//! account databases and tools. Only run via scripts/test-account-service.sh.
use aurora_common::account_management::{Change, apply, fetch};
use aurora_updated::{BusKind, start};
use std::{
    collections::HashMap,
    path::Path,
    sync::atomic::{AtomicBool, Ordering},
};
use zbus::zvariant::{OwnedObjectPath, OwnedValue};

static GRANTED: AtomicBool = AtomicBool::new(false);
static ACTIVE: AtomicBool = AtomicBool::new(false);

/// An opt-in booted-container check, separate from the fixture bus above.
#[test]
#[ignore = "requires a disposable systemd container with a live system bus"]
fn system_account_sessions() {
    use std::process::Command;
    assert!(Path::new("/run/.containerenv").is_file());
    assert_eq!(std::env::current_exe().unwrap(), Path::new("/account-test"));
    assert!(std::env::var_os("DBUS_SYSTEM_BUS_ADDRESS").is_none());
    let create = |login: &str| Change::Create {
        name: login.to_owned(),
        display: "Local test".into(),
        admin: false,
    };
    if fetch().unwrap().caller != 0 {
        assert_eq!(
            apply(create("qadenied"), "local-test-234!").unwrap_err(),
            "denied"
        );
        return;
    }
    assert!(fetch().unwrap().users.is_empty());
    let login = "qaseat";
    apply(create(login), "local-test-234!").unwrap();
    let who = || {
        fetch()
            .unwrap()
            .users
            .into_iter()
            .find(|u| u.name == login)
            .unwrap()
    };
    assert!(
        Command::new("/usr/bin/runuser")
            .args([
                "-u",
                login,
                "--",
                "/account-test",
                "--ignored",
                "--exact",
                "system_account_sessions"
            ])
            .status()
            .unwrap()
            .success()
    );
    assert_eq!(fetch().unwrap().users.len(), 1);
    assert!(
        Command::new("/usr/bin/systemd-run")
            .args([
                "--unit=account-test-session",
                "--uid=qaseat",
                "--property=PAMName=login",
                "--setenv=XDG_SESSION_CLASS=user",
                "--setenv=XDG_SESSION_TYPE=tty",
                "/usr/bin/sleep",
                "120"
            ])
            .status()
            .unwrap()
            .success()
    );
    let wait = |present: bool| {
        for _ in 0..60 {
            let user = who();
            if user.sessions.is_empty() != present {
                return user;
            }
            std::thread::sleep(std::time::Duration::from_millis(200));
        }
        panic!("logind session transition timed out");
    };
    let user = wait(true);
    // logind publishes an opening session before PAM finishes starting it.
    std::thread::sleep(std::time::Duration::from_secs(2));
    assert_eq!(user.sessions.len(), 1);
    let delete = Change::Delete {
        uid: user.uid,
        name: login.into(),
    };
    assert_eq!(apply(delete.clone(), "").unwrap_err(), "busy");
    let session = user.sessions.first().unwrap().clone();
    apply(
        Change::EndSession {
            uid: user.uid,
            name: login.into(),
            session,
        },
        "",
    )
    .unwrap();
    wait(false);
    // The systemd user manager drains after the login session disappears.
    for _ in 0..80 {
        match apply(delete.clone(), "") {
            Ok(()) => break,
            Err(code) if code == "busy" => {
                std::thread::sleep(std::time::Duration::from_millis(250))
            }
            Err(code) => panic!("delete: {code}"),
        }
    }
    assert!(fetch().unwrap().users.is_empty());
    assert!(Path::new("/var/home/qaseat").is_dir());
}
struct Policy;
#[zbus::interface(name = "org.freedesktop.PolicyKit1.Authority")]
impl Policy {
    #[zbus(out_args("result"))]
    fn check_authorization(
        &self,
        subject: (String, HashMap<String, OwnedValue>),
        action: &str,
        _details: HashMap<String, String>,
        flags: u32,
        _id: &str,
    ) -> ((bool, bool, HashMap<String, String>),) {
        assert_eq!(subject.0, "system-bus-name");
        assert!(subject.1.contains_key("name"));
        assert!(action.starts_with("org.aurora.accounts."));
        assert_eq!(flags, 1);
        ((GRANTED.load(Ordering::SeqCst), false, HashMap::new()),)
    }
}

struct Logind;
#[zbus::interface(name = "org.freedesktop.login1.Manager")]
impl Logind {
    fn list_sessions(&self) -> Vec<(String, u32, String, String, OwnedObjectPath)> {
        if !ACTIVE.load(Ordering::SeqCst) {
            return vec![];
        }
        let uid = aurora_common::accounts::local_login_accounts()
            .unwrap()
            .into_iter()
            .find(|u| u.username == "qaexample")
            .unwrap()
            .uid;
        vec![(
            "17".into(),
            uid,
            "qaexample".into(),
            "seat0".into(),
            "/org/freedesktop/login1/session/test".try_into().unwrap(),
        )]
    }
}
struct Session;
#[zbus::interface(name = "org.freedesktop.login1.Session")]
impl Session {
    #[zbus(property)]
    fn class(&self) -> &str {
        "user"
    }

    #[zbus(property, name = "TTY")]
    fn tty(&self) -> &str {
        "tty2"
    }

    fn terminate(&self) {
        ACTIVE.store(false, Ordering::SeqCst);
    }
}

#[test]
#[ignore = "requires the isolated Fedora container and private bus"]
fn fedora_account_service() {
    assert!(Path::new("/run/.containerenv").is_file());
    assert_eq!(std::env::current_exe().unwrap(), Path::new("/account-test"));
    assert_eq!(
        std::env::var("DBUS_SYSTEM_BUS_ADDRESS").unwrap(),
        std::env::var("DBUS_SESSION_BUS_ADDRESS").unwrap()
    );
    let _fixtures = zbus::blocking::connection::Builder::system()
        .unwrap()
        .name("org.freedesktop.PolicyKit1")
        .unwrap()
        .name("org.freedesktop.login1")
        .unwrap()
        .serve_at("/org/freedesktop/PolicyKit1/Authority", Policy)
        .unwrap()
        .serve_at("/org/freedesktop/login1", Logind)
        .unwrap()
        .serve_at("/org/freedesktop/login1/session/test", Session)
        .unwrap()
        .build()
        .unwrap();
    let _service = async_io::block_on(start(BusKind::System)).unwrap();
    let name = String::from("qaexample");
    let create = Change::Create {
        name: name.clone(),
        display: "QA".into(),
        admin: true,
    };
    assert_eq!(
        apply(create.clone(), "only-test-123!").unwrap_err(),
        "denied"
    );
    assert!(!Path::new("/home/qaexample").exists());
    GRANTED.store(true, Ordering::SeqCst);
    apply(create.clone(), "only-test-123!").unwrap();
    let user = || {
        fetch()
            .unwrap()
            .users
            .into_iter()
            .find(|u| u.name == name)
            .unwrap()
    };
    let uid = user().uid;
    assert!(user().admin);
    let delete = Change::Delete {
        uid,
        name: name.clone(),
    };
    assert_eq!(apply(delete.clone(), "").unwrap_err(), "last_admin");
    apply(
        Change::Create {
            name: "qaowner".into(),
            display: "Owner".into(),
            admin: true,
        },
        "only-test-223!",
    )
    .unwrap();
    apply(
        Change::Profile {
            uid,
            name: name.clone(),
            display: "林澈".into(),
            avatar: 3,
        },
        "",
    )
    .unwrap();
    assert_eq!((user().display, user().avatar), ("林澈".into(), 3));
    apply(
        Change::Password {
            uid,
            name: name.clone(),
        },
        "changed-test-123!",
    )
    .unwrap();
    apply(
        Change::Admin {
            uid,
            name: name.clone(),
            admin: false,
        },
        "",
    )
    .unwrap();
    assert!(!user().admin);
    for disabled in [true, false] {
        apply(
            Change::Disable {
                uid,
                name: name.clone(),
                disabled,
            },
            "",
        )
        .unwrap();
        assert_eq!(user().disabled, disabled);
    }
    ACTIVE.store(true, Ordering::SeqCst);
    assert_eq!(user().sessions, ["17"]);
    assert_eq!(fetch().unwrap().session_label("17"), "seat0 · tty2 · 17");
    assert_eq!(apply(delete.clone(), "").unwrap_err(), "busy");
    apply(
        Change::EndSession {
            uid,
            name: name.clone(),
            session: "17".into(),
        },
        "",
    )
    .unwrap();
    assert!(user().sessions.is_empty());
    std::fs::write("/home/qaexample/keep", "sample").unwrap();
    apply(delete, "").unwrap();
    assert_eq!(
        std::fs::read_to_string("/home/qaexample/keep").unwrap(),
        "sample"
    );
    assert_eq!(apply(create, "only-test-123!").unwrap_err(), "exists");
    let wants = Path::new("/etc/systemd/system/graphical.target.wants");
    std::fs::create_dir_all(wants).unwrap();
    let old = wants.join("aurora-session@qaowner.service");
    std::os::unix::fs::symlink("/usr/lib/systemd/system/aurora-session@.service", &old).unwrap();
    assert!(fetch().unwrap().legacy);
    apply(Change::Migrate, "").unwrap();
    assert!(!old.is_symlink());
    assert!(wants.join("aurora-login@tty1.service").is_file());
    let migrated = fetch().unwrap();
    assert!(!migrated.legacy && migrated.pending);
    apply(
        Change::Create {
            name: "qanext".into(),
            display: "Next".into(),
            admin: false,
        },
        "only-test-323!",
    )
    .unwrap();
    assert!(
        !fetch()
            .unwrap()
            .users
            .iter()
            .any(|u| u.uid == uid || u.name == name)
    );
}
