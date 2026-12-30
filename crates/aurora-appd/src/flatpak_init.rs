//! Executed as the initial payload inside Flatpak's own bubblewrap sandbox.
mod lifetime;

use std::{
    env, io,
    process::{Command, exit},
};

fn main() -> io::Result<()> {
    let mut args = env::args_os().skip(1);
    let mut command = Command::new(args.next().expect("Flatpak payload"));
    command.args(args);
    exit(lifetime::exit_code(lifetime::run(&mut command)?))
}
