use std::path::PathBuf;

use anyhow::Result;
use aurora_text::render_specimen;
use clap::Parser;

#[derive(Debug, Parser)]
#[command(name = "type-specimen", about = "Render Aurora typography specimens")]
struct Args {
    /// Directory for the generated PNG sheets.
    #[arg(long, default_value = "out")]
    out_dir: PathBuf,

    /// Comma-separated scales, e.g. "1.0,1.5,2.0".
    #[arg(long, default_value = "1.0,1.5,2.0", value_delimiter = ',')]
    scales: Vec<f32>,

    /// Render the dark palette instead of the light one.
    #[arg(long)]
    dark: bool,
}

fn main() -> Result<()> {
    let args = Args::parse();
    std::fs::create_dir_all(&args.out_dir)?;

    for scale in args.scales {
        let suffix = if args.dark { "dark" } else { "light" };
        let name = format!("type-specimen-{scale:.1}x-{suffix}.png");
        let path = args.out_dir.join(name);
        render_specimen(scale, args.dark, &path)?;
        println!("wrote {}", path.display());
    }

    Ok(())
}
