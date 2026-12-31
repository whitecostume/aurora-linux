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
mod tests;
