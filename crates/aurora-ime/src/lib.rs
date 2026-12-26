//! Aurora flagship Chinese input method (UF22 / ADR-0004):
//! * [`panel`] — `taffy` Flex + `aurora-scene` native frosted candidate panel,
//!   right-click candidate context menu, floating status capsule, and output-edge
//!   clamping (`Aurora_Design/aurora-studio/ime-v2.css`).
//! * [`rime`] — built-in `fcitx5-rime` + `rime-ice` configuration, Sogou typing
//!   habits, full Shuangpin schemes, offline Octagram LM status, and warmup.
//! * [`dict`] — bounded pure-Rust Sogou `.scel` cell dictionary & `.txt`
//!   personal dictionary parser and atomic Rime/Fcitx importer.
//! * [`cloud`] — optional privacy Cloud Pinyin (default OFF, audited consent,
//!   150 ms non-blocking timeout, sensitive-field isolation, `NET` badge state).

pub mod cloud;
pub mod dict;
pub mod panel;
pub mod rime;
