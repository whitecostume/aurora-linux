use super::*;
use std::io::Write;
use std::os::fd::FromRawFd;
use std::process::{Command, Stdio};
use std::sync::atomic::AtomicU8;
use zbus::zvariant::OwnedValue;

#[test]
fn self_authentication_is_scoped_to_the_bus_uid() {
    let change = Change::Password {
        uid: 1001,
        name: "bob".into(),
    };
    assert_eq!(
        authorization(&change, 1001).0,
        "org.aurora.accounts.password"
    );
    assert_eq!(authorization(&change, 1000).0, "org.aurora.accounts.reset");
    assert_eq!(
        authorization(
            &Change::Profile {
                uid: 1001,
                name: "bob".into(),
                display: "Bob".into(),
                avatar: 0,
            },
            1001
        )
        .0,
        "org.aurora.accounts.profile"
    );
    assert_eq!(
        authorization(
            &Change::Profile {
                uid: 1001,
                name: "bob".into(),
                display: "Bob".into(),
                avatar: 0,
            },
            1000
        )
        .0,
        "org.aurora.accounts.edit"
    );
    assert_eq!(
        authorization(
            &Change::Admin {
                uid: 1000,
                name: "alice".into(),
                admin: true
            },
            1000
        )
        .0,
        "org.aurora.accounts.role"
    );
}

#[test]
fn refuses_unsealed_or_non_regular_password_sources() {
    assert!(read_password(tempfile::tempfile().unwrap().into(), false).is_err());
    assert!(read_password(File::open("/dev/null").unwrap().into(), true).is_err());
}

fn sealed_fd(content: &[u8]) -> File {
    let raw = unsafe {
        libc::memfd_create(
            c"aurora-test".as_ptr(),
            libc::MFD_CLOEXEC | libc::MFD_ALLOW_SEALING,
        )
    };
    assert!(raw >= 0);
    let mut file = unsafe { File::from_raw_fd(raw) };
    file.write_all(content).unwrap();
    let seals = libc::F_SEAL_WRITE | libc::F_SEAL_GROW | libc::F_SEAL_SHRINK | libc::F_SEAL_SEAL;
    assert_eq!(
        unsafe { libc::fcntl(file.as_raw_fd(), libc::F_ADD_SEALS, seals) },
        0
    );
    file
}

/// 0 = deny, 1 = grant, 2 = polkit error
static TEST_POLICY_MODE: AtomicU8 = AtomicU8::new(0);
static LAST_ACTION: Mutex<String> = Mutex::new(String::new());

type PolicyResult = ((bool, bool, HashMap<String, String>),);

struct FakePolicy;
#[zbus::interface(name = "org.freedesktop.PolicyKit1.Authority")]
impl FakePolicy {
    #[zbus(out_args("result"))]
    fn check_authorization(
        &self,
        subject: (String, HashMap<String, OwnedValue>),
        action: &str,
        _details: HashMap<String, String>,
        flags: u32,
        _id: &str,
    ) -> fdo::Result<PolicyResult> {
        assert_eq!(subject.0, "system-bus-name");
        assert!(subject.1.contains_key("name"));
        assert_eq!(flags, 1);
        *LAST_ACTION.lock().unwrap() = action.to_string();
        match TEST_POLICY_MODE.load(Ordering::SeqCst) {
            0 => Ok(((false, false, HashMap::new()),)),
            1 => Ok(((true, false, HashMap::new()),)),
            _ => Err(fdo::Error::Failed("polkit daemon restarting".into())),
        }
    }
}

#[test]
fn dbus_polkit_denial_failure_and_recovery() {
    let Ok(mut daemon) = Command::new("dbus-daemon")
        .args(["--session", "--nofork", "--print-address=1"])
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
    else {
        return;
    };
    let mut reader = std::io::BufReader::new(daemon.stdout.take().unwrap());
    let mut address = String::new();
    std::io::BufRead::read_line(&mut reader, &mut address).unwrap();
    let address = address.trim().to_string();
    assert!(address.starts_with("unix:"));

    let run_result = std::panic::catch_unwind(|| {
        async_io::block_on(async {
            let _polkit = zbus::connection::Builder::address(address.as_str())
                .unwrap()
                .name("org.freedesktop.PolicyKit1")
                .unwrap()
                .serve_at("/org/freedesktop/PolicyKit1/Authority", FakePolicy)
                .unwrap()
                .build()
                .await
                .unwrap();

            let service = AccountService::new_unprivileged_for_test();
            let _srv = zbus::connection::Builder::address(address.as_str())
                .unwrap()
                .name(SERVICE_NAME)
                .unwrap()
                .serve_at(OBJECT_PATH, service.clone())
                .unwrap()
                .build()
                .await
                .unwrap();

            let client = zbus::connection::Builder::address(address.as_str())
                .unwrap()
                .build()
                .await
                .unwrap();

            let req = serde_json::to_string(&Change::Disable {
                uid: 99999,
                name: "nobody".into(),
                disabled: true,
            })
            .unwrap();

            // 1) Polkit denies -> AccessDenied, busy flag stays false.
            TEST_POLICY_MODE.store(0, Ordering::SeqCst);
            let empty = sealed_fd(b"");
            let err = client
                .call_method(
                    Some(SERVICE_NAME),
                    OBJECT_PATH,
                    Some(INTERFACE),
                    "ChangeAccount",
                    &(req.as_str(), zbus::zvariant::Fd::from(&empty)),
                )
                .await
                .unwrap_err();
            assert!(err.to_string().contains("AccessDenied"), "{err}");
            assert_eq!(*LAST_ACTION.lock().unwrap(), "org.aurora.accounts.disable");
            assert!(!service.inner.busy.load(Ordering::SeqCst));

            // 2) Polkit transiently fails -> AccessDenied, service recovers.
            TEST_POLICY_MODE.store(2, Ordering::SeqCst);
            let empty = sealed_fd(b"");
            let err = client
                .call_method(
                    Some(SERVICE_NAME),
                    OBJECT_PATH,
                    Some(INTERFACE),
                    "ChangeAccount",
                    &(req.as_str(), zbus::zvariant::Fd::from(&empty)),
                )
                .await
                .unwrap_err();
            assert!(err.to_string().contains("AccessDenied"), "{err}");
            assert!(!service.inner.busy.load(Ordering::SeqCst));

            // 3) Polkit grants -> request reaches accounts::apply and releases busy gate even on error.
            TEST_POLICY_MODE.store(1, Ordering::SeqCst);
            let empty = sealed_fd(b"");
            let reply = client
                .call_method(
                    Some(SERVICE_NAME),
                    OBJECT_PATH,
                    Some(INTERFACE),
                    "ChangeAccount",
                    &(req.as_str(), zbus::zvariant::Fd::from(&empty)),
                )
                .await
                .unwrap();
            let code: String = reply.body().deserialize().unwrap();
            assert!(
                account_management::ERRORS.contains(&code.as_str()),
                "{code}"
            );
            assert!(!service.inner.busy.load(Ordering::SeqCst));

            // 4) Subsequent request still succeeds (recovered cleanly after failure).
            let empty = sealed_fd(b"");
            let bad_reply = client
                .call_method(
                    Some(SERVICE_NAME),
                    OBJECT_PATH,
                    Some(INTERFACE),
                    "ChangeAccount",
                    &("not-json", zbus::zvariant::Fd::from(&empty)),
                )
                .await
                .unwrap();
            let bad_code: String = bad_reply.body().deserialize().unwrap();
            assert_eq!(bad_code, "invalid");
            assert!(!service.inner.busy.load(Ordering::SeqCst));
        });
    });

    let _ = daemon.kill();
    let _ = daemon.wait();
    run_result.unwrap();
}
