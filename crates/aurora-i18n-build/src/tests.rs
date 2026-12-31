use super::*;
use tempfile::tempdir;

fn seed_valid(root: &Path) {
    for lang in LANGUAGES {
        let dir = root.join(lang);
        fs::create_dir_all(&dir).unwrap();
        let body = match lang {
            "zh-CN" => {
                "-brand = Aurora\nhello = 你好，{ $name }\ncount = { $count } 个\n    .hint = 提示\n"
            }
            "ja" => {
                "-brand = Aurora\nhello = こんにちは、{ $name }\ncount = { $count } 個\n    .hint = ヒント\n"
            }
            "ru" => {
                "-brand = Aurora\nhello = Привет, { $name }\ncount = { $count ->\n    [one] { $count } штука\n    [few] { $count } штуки\n    [many] { $count } штук\n   *[other] { $count } штуки\n}\n    .hint = Подсказка\n"
            }
            _ => {
                "-brand = Aurora\nhello = Hello, { $name }\ncount = { $count ->\n    [one] { $count } item\n   *[other] { $count } items\n}\n    .hint = Hint\n"
            }
        };
        fs::write(dir.join("common.ftl"), body).unwrap();
    }
}

#[test]
fn valid_nine_language_catalogue_passes() {
    let dir = tempdir().unwrap();
    seed_valid(dir.path());
    let summary = validate_catalogue_dir(dir.path()).unwrap();
    assert_eq!(summary.languages, 9);
    assert_eq!(summary.components, vec!["common"]);
    assert_eq!(summary.total_messages, 2);
}

#[test]
fn missing_message_in_one_language_fails() {
    let dir = tempdir().unwrap();
    seed_valid(dir.path());
    fs::write(
        dir.path().join("de/common.ftl"),
        "-brand = Aurora\nhello = Hallo, { $name }\n",
    )
    .unwrap();
    let errs = validate_catalogue_dir(dir.path()).unwrap_err();
    assert!(
        errs.iter()
            .any(|e| e.contains("de/common.ftl") && e.contains("missing message `count`")),
        "unexpected errors: {errs:?}"
    );
}

#[test]
fn extra_message_in_one_language_fails() {
    let dir = tempdir().unwrap();
    seed_valid(dir.path());
    let path = dir.path().join("fr/common.ftl");
    let mut s = fs::read_to_string(&path).unwrap();
    s.push_str("\norphan = Extra\n");
    fs::write(&path, s).unwrap();
    let errs = validate_catalogue_dir(dir.path()).unwrap_err();
    assert!(
        errs.iter().any(|e| e.contains("extra message `orphan`")),
        "unexpected errors: {errs:?}"
    );
}

#[test]
fn mismatched_variable_name_fails() {
    let dir = tempdir().unwrap();
    seed_valid(dir.path());
    let path = dir.path().join("es/common.ftl");
    let s = fs::read_to_string(&path).unwrap().replace("$name", "$user");
    fs::write(&path, s).unwrap();
    let errs = validate_catalogue_dir(dir.path()).unwrap_err();
    assert!(
        errs.iter().any(|e| e.contains("missing variable `$name`"))
            && errs
                .iter()
                .any(|e| e.contains("unexpected variable `$user`")),
        "unexpected errors: {errs:?}"
    );
}

#[test]
fn missing_russian_plural_category_fails() {
    let dir = tempdir().unwrap();
    seed_valid(dir.path());
    fs::write(
        dir.path().join("ru/common.ftl"),
        "-brand = Aurora\nhello = Привет, { $name }\ncount = { $count ->\n    [one] { $count } штука\n   *[other] { $count } штук\n}\n    .hint = Подсказка\n",
    )
    .unwrap();
    let errs = validate_catalogue_dir(dir.path()).unwrap_err();
    assert!(
        errs.iter().any(|e| e.contains("[few]")) && errs.iter().any(|e| e.contains("[many]")),
        "unexpected errors: {errs:?}"
    );
}

#[test]
fn missing_plural_selector_in_plural_language_fails() {
    let dir = tempdir().unwrap();
    seed_valid(dir.path());
    fs::write(
        dir.path().join("en/common.ftl"),
        "-brand = Aurora\nhello = Hello, { $name }\ncount = { $count } items\n    .hint = Hint\n",
    )
    .unwrap();
    let errs = validate_catalogue_dir(dir.path()).unwrap_err();
    assert!(
        errs.iter().any(|e| e.contains("en/common.ftl")
            && e.contains("must select plural variants on `$count`")),
        "unexpected errors: {errs:?}"
    );
}

#[test]
fn undefined_term_reference_fails() {
    let dir = tempdir().unwrap();
    seed_valid(dir.path());
    let path = dir.path().join("en/common.ftl");
    let s = fs::read_to_string(&path)
        .unwrap()
        .replace("Hello", "{ -missing-term }");
    fs::write(&path, s).unwrap();
    let errs = validate_catalogue_dir(dir.path()).unwrap_err();
    assert!(
        errs.iter()
            .any(|e| e.contains("undefined term `-missing-term`")),
        "unexpected errors: {errs:?}"
    );
}
