use std::path::PathBuf;

use cap_export::{ExporterBase, mp4::{Mp4ExportSettings, ExportCompression}};
use cap_project::XY;
use clap::Parser;

#[derive(Parser, Debug)]
#[command(name = "export-test")]
#[command(about = "Export a Cap recording to MP4 for testing")]
struct Cli {
    #[arg(help = "Path to the .cap recording directory")]
    recording_path: PathBuf,

    #[arg(short, long, help = "Output file path (default: recording output dir)")]
    output: Option<PathBuf>,

    #[arg(short, long, default_value = "15", help = "FPS for export")]
    fps: u32,

    #[arg(short, long, default_value = "720", help = "Output height (width auto-calculated)")]
    height: u32,
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::from_default_env()
                .add_directive("cap_export=info".parse()?)
                .add_directive("cap_rendering=info".parse()?)
                .add_directive("cap_editor=info".parse()?)
        )
        .init();

    let cli = Cli::parse();

    println!("Loading recording from: {}", cli.recording_path.display());

    let base = ExporterBase::builder(cli.recording_path.clone())
        .with_force_ffmpeg_decoder(false)
        .build()
        .await
        .map_err(|e| format!("Failed to build exporter: {e}"))?;

    let settings = Mp4ExportSettings {
        fps: cli.fps,
        resolution_base: XY { x: (cli.height * 16 / 9), y: cli.height },
        compression: ExportCompression::Potato,
        custom_bpp: None,
        force_ffmpeg_decoder: false,
    };

    let total_frames = base.total_frames(settings.fps);
    println!("Total frames to export: {total_frames}");
    println!("Settings: {}x{} @ {}fps, compression: Potato",
             settings.resolution_base.x, settings.resolution_base.y, settings.fps);

    let output_path = settings
        .export(base, move |progress| {
            if progress % 10 == 0 || progress == total_frames - 1 {
                println!("Progress: {}/{} frames", progress + 1, total_frames);
            }
            true
        })
        .await
        .map_err(|e| format!("Export failed: {e}"))?;

    println!("\nExport complete: {}", output_path.display());

    if let Some(custom_output) = cli.output {
        std::fs::rename(&output_path, &custom_output)?;
        println!("Moved to: {}", custom_output.display());
    }

    Ok(())
}
