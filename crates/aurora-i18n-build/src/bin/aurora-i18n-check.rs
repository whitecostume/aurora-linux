use std::path::PathBuf;
use std::process::ExitCode;

fn main() -> ExitCode {
    let root = std::env::args_os()
        .nth(1)
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("i18n"));

    match aurora_i18n_build::validate_catalogue_dir(&root) {
        Ok(summary) => {
            println!(
                "i18n catalogue OK: {} languages, {} component(s) ({}), {} messages",
                summary.languages,
                summary.components.len(),
                summary.components.join(", "),
                summary.total_messages
            );
            ExitCode::SUCCESS
        }
        Err(errors) => {
            eprintln!("i18n catalogue check failed ({} error(s)):", errors.len());
            for err in errors {
                eprintln!("  - {err}");
            }
            ExitCode::FAILURE
        }
    }
}
