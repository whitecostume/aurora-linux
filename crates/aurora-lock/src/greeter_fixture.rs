//! Deterministic greeter screenshot fixture accounts (`AURORA_TEST_GREETER`).
//!
//! Only compiled in debug builds for `scripts/test-greeter.sh`; these proper
//! names match `greeter.html` in the Studio design delivery and are not
//! localized UI copy.

use aurora_common::accounts::LocalLoginAccount;

pub(crate) fn fixture_accounts(mode: &str) -> Vec<LocalLoginAccount> {
    let count = match mode {
        "empty" => 0,
        "overflow" => 7,
        "single" => 1,
        _ => 3,
    };
    [
        ("陈屿", "chenyu"),
        ("林澈", "linche"),
        ("Mira", "mira"),
        ("Jun", "jun"),
        ("Yun", "yun"),
        ("Sora", "sora"),
        ("Anna", "anna"),
    ]
    .into_iter()
    .take(count)
    .enumerate()
    .map(|(i, (name, user))| LocalLoginAccount {
        username: user.into(),
        display_name: name.into(),
        uid: 1000 + i as u32,
        avatar: if mode == "avatar" { (i + 1) as u8 } else { 0 },
    })
    .collect()
}
