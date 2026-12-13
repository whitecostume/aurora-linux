//! Local account metadata for a graphical login chooser.

use std::{fs, io, path::Path};

const DEFAULT_MIN_UID: u32 = 1_000;
// Linux maps unmappable user IDs to nobody by default. Even an unusually
// configured passwd entry for it must stay out of the chooser.
const NOBODY_UID: u32 = 65_534;

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct LocalLoginAccount {
    pub username: String,
    pub uid: u32,
    pub display_name: String,
    pub avatar: u8,
}

/// The first four GECOS fields belong to the display name and contact details.
pub fn avatar_index(gecos: &str) -> u8 {
    let mut markers = gecos
        .split(',')
        .skip(4)
        .filter_map(|part| part.strip_prefix("aurora-avatar="));
    match (markers.next(), markers.next()) {
        (Some(value @ ("1" | "2" | "3" | "4")), None) => value.as_bytes()[0] - b'0',
        _ => 0,
    }
}

/// List local login candidates, ordered by UID and then by login name.
///
/// Read the local passwd file directly because neither cached service
/// accounts nor the set of users with a logind session is a list of local
/// accounts. `UID_MIN` and the login shell only filter the chooser. The
/// login service must independently resolve the username and run PAM
/// authentication and account checks before opening a session.
pub fn local_login_accounts() -> io::Result<Vec<LocalLoginAccount>> {
    let login_defs = match fs::read_to_string("/etc/login.defs") {
        Ok(contents) => contents,
        Err(error) if error.kind() == io::ErrorKind::NotFound => String::new(),
        Err(error) => return Err(error),
    };
    let minimum_uid = minimum_login_uid(&login_defs)?;
    let passwd = fs::read("/etc/passwd")?;
    Ok(parse_login_accounts(&passwd, minimum_uid))
}

fn minimum_login_uid(login_defs: &str) -> io::Result<u32> {
    let mut uid = DEFAULT_MIN_UID;
    for line in login_defs.lines() {
        let mut fields = line
            .split('#')
            .next()
            .unwrap_or_default()
            .split_ascii_whitespace();
        if fields.next() == Some("UID_MIN") {
            uid = fields
                .next()
                .and_then(|value| value.parse().ok())
                .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "invalid UID_MIN"))?;
        }
    }
    Ok(uid)
}

fn parse_login_accounts(passwd: &[u8], minimum_uid: u32) -> Vec<LocalLoginAccount> {
    let mut accounts: Vec<_> = passwd
        .split(|byte| *byte == b'\n')
        .filter_map(|line| parse_login_account(line, minimum_uid))
        .collect();
    accounts.sort_by(|a, b| a.uid.cmp(&b.uid).then(a.username.cmp(&b.username)));
    accounts
}

fn parse_login_account(line: &[u8], minimum_uid: u32) -> Option<LocalLoginAccount> {
    let mut fields = line.split(|byte| *byte == b':');
    let username = str::from_utf8(fields.next()?).ok()?;
    // Leading signs in passwd denote NIS directives on nss_compat systems.
    if username.is_empty()
        || username.starts_with(['+', '-'])
        || username.chars().any(char::is_control)
    {
        return None;
    }
    let _password = fields.next()?;
    let uid = str::from_utf8(fields.next()?).ok()?.parse().ok()?;
    if uid < minimum_uid || matches!(uid, 0 | NOBODY_UID | u32::MAX) {
        return None;
    }
    let _gid = str::from_utf8(fields.next()?).ok()?.parse::<u32>().ok()?;
    let gecos = fields.next()?;
    let _home = fields.next()?;
    let shell = Path::new(str::from_utf8(fields.next()?).ok()?);
    if fields.next().is_some()
        || !shell.is_absolute()
        || shell
            .file_name()
            .is_none_or(|name| name == "false" || name == "nologin")
    {
        return None;
    }
    let display_name = String::from_utf8_lossy(gecos.split(|byte| *byte == b',').next()?);
    let display_name = display_name.trim();
    Some(LocalLoginAccount {
        avatar: avatar_index(&String::from_utf8_lossy(gecos)),
        username: username.to_owned(),
        uid,
        display_name: if display_name.is_empty() || display_name.chars().any(char::is_control) {
            username.to_owned()
        } else {
            display_name.to_owned()
        },
    })
}

#[cfg(test)]
mod tests {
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
}
