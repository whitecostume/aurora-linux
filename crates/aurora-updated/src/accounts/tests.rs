use super::*;

#[test]
fn reads_local_accounts_and_preserves_gecos_fields() {
    let accounts = Accounts::parse(
        "UID_MIN 500 # legacy site policy\nUID_MAX 2000",
        b"root:x:0:0:Root:/root:/bin/bash\n\
          daemon:x:499:499:Daemon:/nonexistent:/bin/sh\n\
          denied:x:500:500:Denied:/var/home/denied:/usr/sbin/nologin\n\
          amy:x:501:501:Amelia,Room,555,222,other,aurora-avatar=3:/var/home/amy:/bin/bash\n\
          beth:x:502:10:Beth:/var/home/beth:/bin/bash\n\
          aliased:x:502:504:Alias:/var/home/alias:/bin/bash\n\
          chris:x:503:10:Chris:/var/home/chris:/bin/bash\n",
        b"root:x:0:\nwheel:x:10:amy\n",
        b"amy:$y$hash:2:0:90::::\n\
          beth:$y$hash:2:0:90::::\n\
          aliased:$y$hash:2:0:90::::\n\
          chris:!$y$hash:2:0:90:::1:\n",
        14,
    )
    .unwrap();
    let rows = [
        (
            "7".into(),
            501,
            "amy".into(),
            "seat0".into(),
            OwnedObjectPath::try_from("/session/_7").unwrap(),
        ),
        (
            "x".into(),
            501,
            "other-nss-name".into(),
            "seat0".into(),
            OwnedObjectPath::try_from("/session/x").unwrap(),
        ),
    ];
    let result = accounts.snapshot(501, &rows);
    assert_eq!(result.users.len(), 2);
    let amy = &result.users[0];
    assert_eq!(
        (amy.uid, amy.display.as_str(), amy.avatar),
        (501, "Amelia", 3)
    );
    assert_eq!(amy.sessions, ["7"]);
    assert!(amy.admin);
    assert!(!amy.disabled);
    let chris = &result.users[1];
    assert!(chris.admin);
    assert!(chris.disabled);
    assert!(accounts.users[0].usable_admin());
    assert!(!accounts.users[1].usable_admin());
    assert_eq!(
        update_gecos(&accounts.users[0].gecos, "New", 2).unwrap(),
        "New,Room,555,222,other,aurora-avatar=2"
    );
    assert_eq!(
        update_gecos(&accounts.users[0].gecos, "", 0).unwrap(),
        ",Room,555,222,other"
    );
    assert_eq!(
        update_gecos(b"Legacy", "Name", 1).unwrap(),
        "Name,,,,aurora-avatar=1"
    );
    assert_eq!(read_avatar(b"Name,,,,aurora-avatar=1,aurora-avatar=2"), 0);
    assert_eq!(update_gecos(b"Legacy", "Foo,Bar", 0), Err("invalid"));
}

#[test]
fn validates_shadow_tool_records() {
    for name in [
        "",
        "..",
        "-shell",
        "1234",
        "new.user",
        "foo/bar",
        "amy\nother",
    ] {
        assert!(!valid_new_name(name), "{name:?}");
    }
    assert!(valid_new_name("user_2-local"));
    assert!(valid_existing_name("Legacy.User-2"));
    assert!(!valid_existing_name("--help"));
    assert_eq!(validate_password("abc\ndef\nlong"), Err("password"));
    assert_eq!(validate_password("abc\0deflong"), Err("password"));
    assert_eq!(validate_password("short"), Err("password"));
    assert_eq!(validate_password(&"x".repeat(513)), Err("password"));
    assert_eq!(validate_password("Sufficient:Password!4"), Ok(()));
}

/// Run only in a disposable Fedora 44 container using the cached Aurora image.
/// Mount the built test binary read-only and do not mount any host state.
#[test]
#[ignore = "requires a disposable rootful Fedora container"]
fn real_shadow_tools_in_disposable_container() {
    assert!(Path::new("/run/.containerenv").exists());
    assert_eq!(std::env::var("AURORA_ACCOUNT_TOOLS_QA").as_deref(), Ok("1"));
    assert_eq!(unsafe { libc::geteuid() }, 0);
    assert!(
        fs::read_to_string("/etc/os-release")
            .unwrap()
            .contains("ID=fedora"),
        "use the Fedora Aurora image"
    );
    let fixture = tempfile::tempdir().unwrap();
    let home = fixture.path().join("home");
    let state = fixture.path().join("ids");
    fs::create_dir(&home).unwrap();
    let actor = u32::MAX - 1;
    const PW: &str = "M8q!G:2E7xmsANd";
    let create = |name: &str, admin, pw| {
        Accounts::read().unwrap().apply(
            actor,
            &Change::Create {
                name: name.into(),
                display: "Test Account".into(),
                admin,
            },
            pw,
            &home,
            &state,
            |_| Ok(false),
        )
    };
    let change = |caller, change, pw, busy| {
        Accounts::read()
            .unwrap()
            .apply(caller, &change, pw, &home, &state, |_| Ok(busy))
    };
    let user = |name: &str| {
        Accounts::read()
            .unwrap()
            .users
            .into_iter()
            .find(|user| user.name == name)
            .unwrap()
    };
    let first = "aqa_first";
    let second = "aqa_second";
    assert_eq!(create(first, true, PW), Ok(()));
    assert_eq!(create(first, true, PW), Err("exists"));
    let mut alice = user(first);
    assert_eq!(alice.uid, alice.gid);
    assert!(alice.usable_admin());
    assert_eq!(alice.display(), "Test Account");
    let metadata = fs::metadata(home.join(first)).unwrap();
    assert_eq!(
        (metadata.uid(), metadata.gid(), metadata.mode() & 0o777),
        (alice.uid, alice.gid, 0o700)
    );
    let alice_id = alice.uid;
    let delete = |user: &LocalUser| Change::Delete {
        uid: user.uid,
        name: user.name.clone(),
    };
    let disable = |user: &LocalUser, disabled| Change::Disable {
        uid: user.uid,
        name: user.name.clone(),
        disabled,
    };
    let role = |user: &LocalUser, admin| Change::Admin {
        uid: user.uid,
        name: user.name.clone(),
        admin,
    };
    assert_eq!(
        change(alice_id, delete(&alice), "", false),
        Err("protected")
    );
    assert_eq!(change(actor, delete(&alice), "", false), Err("last_admin"));
    assert_eq!(
        change(actor, role(&alice, false), "", false),
        Err("last_admin")
    );
    assert_eq!(
        change(actor, disable(&alice, true), "", false),
        Err("last_admin")
    );
    assert_eq!(create(second, false, PW), Ok(()));
    let mut bob = user(second);
    assert!(!bob.admin);
    assert_eq!(change(actor, role(&bob, true), "", false), Ok(()));
    bob = user(second);
    assert!(bob.usable_admin());
    assert_eq!(change(actor, role(&alice, false), "", true), Err("busy"));
    assert_eq!(change(actor, delete(&alice), "", true), Err("busy"));
    assert_eq!(change(actor, disable(&alice, true), "", true), Err("busy"));
    assert_eq!(change(actor, role(&alice, false), "", false), Ok(()));
    alice = user(first);
    assert!(!alice.admin);
    assert_eq!(
        change(
            alice_id,
            Change::Profile {
                uid: alice_id,
                name: first.into(),
                display: "New Display".into(),
                avatar: 4
            },
            "",
            false
        ),
        Ok(())
    );
    alice = user(first);
    assert_eq!(alice.display(), "New Display");
    assert_eq!(read_avatar(&alice.gecos), 4);
    assert_eq!(change(actor, disable(&alice, true), "", false), Ok(()));
    alice = user(first);
    assert!(alice.expired);
    let reset = Change::Password {
        uid: alice_id,
        name: first.into(),
    };
    assert_eq!(change(actor, reset, "U72#vR3gjdU68", false), Ok(()));
    alice = user(first);
    assert!(alice.expired);
    assert_eq!(change(actor, disable(&alice, false), "", false), Ok(()));
    assert!(!user(first).expired);
    fs::write(home.join(first).join("retained"), b"keep me").unwrap();
    assert_eq!(change(actor, delete(&alice), "", false), Ok(()));
    assert_eq!(
        fs::read(home.join(first).join("retained")).unwrap(),
        b"keep me"
    );
    assert!(retired(&state, "uid", alice_id).unwrap());
    assert!(retired(&state, "gid", alice.gid).unwrap());
    assert_eq!(change(actor, delete(&alice), "", false), Err("stale"));
    assert_eq!(create(first, false, PW), Err("exists"));
    assert_eq!(create("aqa_third", false, PW), Ok(()));
    assert_ne!(user("aqa_third").uid, alice_id);
}
