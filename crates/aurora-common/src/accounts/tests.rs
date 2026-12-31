use super::*;

#[test]
fn chooser_ignores_unknown_or_ambiguous_avatar_markers() {
    assert_eq!(avatar_index("Alex,Office,1,2,note,aurora-avatar=2"), 2);
    assert_eq!(avatar_index("aurora-avatar=3,Office,,,other"), 0);
    assert_eq!(avatar_index("A,,,,aurora-avatar=1,aurora-avatar=3"), 0);
    assert_eq!(avatar_index("A,,,,aurora-avatar=23"), 0);
}

#[test]
fn lists_local_interactive_accounts_in_uid_order() {
    let passwd = b"\
root:x:0:0:root:/root:/bin/bash\n\
service:x:900:900:system service:/srv:/bin/bash\n\
disabled:x:1000:1000::/home/disabled:/usr/sbin/nologin\n\
locked:x:1001:1001::/home/locked:/bin/false\n\
bad:x:1002:bad::/home/bad:/bin/bash\n\
no-shell:x:1003:1003::/home/no-shell:\n\
malformed:x:1004:1004::/home/malformed:/bin/zsh:extra\n\
+nis:x:1005:1005::/home/nis:/bin/bash\n\
zhen:x:1007:1007:,,123:/var/home/zhen:/bin/zsh\n\
alex:x:1006:1006:Alex Li,Office,123:/var/home/alex:/bin/bash\n\
nobody:x:65534:65534:nobody:/:/bin/sh";
    assert_eq!(
        parse_login_accounts(passwd, DEFAULT_MIN_UID),
        [
            LocalLoginAccount {
                username: "alex".into(),
                uid: 1006,
                display_name: "Alex Li".into(),
                avatar: 0,
            },
            LocalLoginAccount {
                username: "zhen".into(),
                uid: 1007,
                display_name: "zhen".into(),
                avatar: 0,
            },
        ]
    );
}

#[test]
fn reads_the_local_uid_minimum() {
    assert_eq!(
        minimum_login_uid("# UID_MIN 1000\nUID_MIN\t500 # site default").unwrap(),
        500
    );
    let passwd = b"root:x:0:0::/root:/bin/bash\nlocal:x:500:500::/home/local:/bin/bash";
    assert!(parse_login_accounts(passwd, minimum_login_uid("").unwrap()).is_empty());
    assert_eq!(parse_login_accounts(passwd, 500)[0].username, "local");
    assert_eq!(parse_login_accounts(passwd, 0).len(), 1);
    assert_eq!(
        minimum_login_uid("UID_MIN invalid").unwrap_err().kind(),
        io::ErrorKind::InvalidData
    );
}

#[test]
fn only_decodes_the_fields_needed_for_the_chooser() {
    let passwd = b"legacy:x:1000:1000:Andr\xe9:/home/andr\xe9:/bin/sh\n\
invalid-\xe9:x:1001:1001::/home/bad:/bin/sh\n\
control:x:1002:1002:Name\x1b:/home/control:/bin/sh";
    let accounts = parse_login_accounts(passwd, DEFAULT_MIN_UID);
    assert_eq!(accounts.len(), 2);
    assert_eq!(accounts[0].username, "legacy");
    assert_eq!(accounts[0].display_name, "Andr\u{fffd}");
    assert_eq!(accounts[1].display_name, "control");
}
