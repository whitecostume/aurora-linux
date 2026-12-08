use std::path::PathBuf;

use anyhow::{Result, bail};

fn main() -> Result<()> {
    let mut args = std::env::args_os().skip(1);
    match (args.next(), args.next()) {
        (Some(arg), None) if arg == "--help" || arg == "-h" => {
            println!("aurora-app-installer <file.AppImage|file.flatpakref|file.flatpak>");
            Ok(())
        }
        (Some(path), None) => aurora_app_installer::open(PathBuf::from(path)),
        _ => bail!("pass the path to one .AppImage, .flatpakref or .flatpak"),
    }
}
