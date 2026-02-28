pub mod config;
pub mod queue;
#[cfg(not(target_os = "linux"))]
mod record;

use std::{
    collections::HashMap,
    io::{IsTerminal, Write, stdout},
    path::PathBuf,
};

use cap_export::ExporterBase;
use cap_project::{RecordingMeta, XY};
use clap::{Args, Parser, Subcommand};
use config::CliConfig;
use queue::{ExportJob, ExportQueue, JobStatus, QueueExportSettings};
#[cfg(not(target_os = "linux"))]
use record::RecordStart;
use serde_json::json;
use tracing::*;
use tracing_subscriber::{layer::SubscriberExt, util::SubscriberInitExt};

#[derive(Parser)]
struct Cli {
    #[command(subcommand)]
    command: Option<Commands>,
}

#[derive(Subcommand)]
enum Commands {
    /// Export a '.cap' project to an mp4 file
    Export(Export),
    #[cfg(not(target_os = "linux"))]
    Record(RecordArgs),
    /// Manage export queue
    Queue(QueueArgs),
    /// Configure CLI defaults
    Config(ConfigArgs),
    /// Show recording vs export sync status
    Sync(SyncArgs),
}

#[cfg(not(target_os = "linux"))]
#[derive(Args)]
#[command(args_conflicts_with_subcommands = true)]
struct RecordArgs {
    #[command(subcommand)]
    command: Option<RecordCommands>,

    #[command(flatten)]
    args: RecordStart,
}

#[cfg(not(target_os = "linux"))]
#[derive(Subcommand)]
enum RecordCommands {
    Screens,
    Windows,
    Cameras,
}

#[derive(Args)]
struct QueueArgs {
    #[command(subcommand)]
    command: Option<QueueCommands>,
}

#[derive(Subcommand)]
enum QueueCommands {
    /// Add a recording to the export queue (interactive if no path given)
    Add(QueueAdd),
    /// List queued exports
    List,
    /// Run queued exports
    Run(QueueRun),
    /// Remove a job from the queue
    Remove(QueueRemove),
    /// Clear completed/failed jobs from the queue
    Clear,
}

#[derive(Args)]
struct ConfigArgs {
    #[command(subcommand)]
    command: ConfigCommands,
}

#[derive(Subcommand)]
enum ConfigCommands {
    /// Show current configuration
    Show,
    /// Set recordings directory
    SetRecordingsDir { path: PathBuf },
    /// Set output directory for exports
    SetOutputDir { path: PathBuf },
    /// Set default FPS
    SetFps { fps: u32 },
    /// Set default compression (Maximum, Social, Web, Potato)
    SetCompression { level: String },
    /// Set default format (mp4, gif)
    SetFormat { format: String },
    /// Set whether to delete originals by default
    SetDeleteOriginal { value: bool },
    /// Set transcripts directory for sync command
    SetTranscriptsDir { path: PathBuf },
}

#[derive(Args)]
struct QueueRemove {
    job_id: String,
}

#[derive(Args)]
struct QueueAdd {
    project_path: Option<PathBuf>,

    #[arg(long, short = 'o')]
    output: Option<PathBuf>,

    #[arg(long)]
    delete_original: Option<bool>,

    #[arg(long)]
    format: Option<String>,

    #[arg(long)]
    fps: Option<u32>,

    #[arg(long)]
    resolution: Option<String>,

    #[arg(long)]
    compression: Option<String>,

    #[arg(long)]
    bpp: Option<f32>,

    #[arg(long)]
    force_ffmpeg_decoder: bool,

    #[arg(long)]
    force: bool,
}

impl QueueAdd {
    fn run(self) -> Result<(), String> {
        let config = CliConfig::load().map_err(|e| format!("Failed to load config: {}", e))?;

        if let Some(path) = self.project_path.clone() {
            self.add_single_project(path, &config)
        } else {
            run_interactive_add(&config)
        }
    }

    fn add_single_project(self, path: PathBuf, config: &CliConfig) -> Result<(), String> {
        if !path.exists() {
            return Err(format!("Project path does not exist: {}", path.display()));
        }

        let project_path = path
            .canonicalize()
            .map_err(|e| format!("Failed to resolve project path: {}", e))?;

        if !project_path.to_string_lossy().ends_with(".cap") {
            return Err("Project path must end with .cap".to_string());
        }

        let mut queue = ExportQueue::load().map_err(|e| format!("Failed to load queue: {}", e))?;

        if !self.force {
            let has_pending = queue
                .jobs
                .iter()
                .any(|job| job.project_path == project_path && job.status == JobStatus::Pending);

            if has_pending {
                return Err(
                    "Project already queued for export. Use --force to add anyway.".to_string(),
                );
            }
        }

        let job_id = self.add_project_to_queue(project_path.clone(), config, &mut queue)?;

        queue
            .save()
            .map_err(|e| format!("Failed to save queue: {}", e))?;

        let format = self
            .format
            .as_ref()
            .unwrap_or(&config.default_format)
            .to_lowercase();

        println!("Added job {} to queue", job_id);
        println!("  Project: {}", project_path.display());
        println!("  Format: {}", format);

        Ok(())
    }

    fn add_project_to_queue(
        &self,
        project_path: PathBuf,
        config: &CliConfig,
        queue: &mut ExportQueue,
    ) -> Result<String, String> {
        let meta = RecordingMeta::load_for_project(&project_path)
            .map_err(|e| format!("Failed to load recording metadata: {}", e))?;

        let studio_meta = meta
            .studio_meta()
            .ok_or_else(|| "Only studio recordings can be queued".to_string())?;

        let status = studio_meta.status();
        if !matches!(status, cap_project::StudioRecordingStatus::Complete) {
            return Err(format!("Recording is not complete (status: {:?})", status));
        }

        let pretty_name = meta.pretty_name.clone();

        let default_resolution = get_default_resolution(&project_path, studio_meta)?;

        let resolution = if let Some(res_str) = &self.resolution {
            parse_resolution(res_str)?
        } else {
            default_resolution
        };

        let format = self
            .format
            .as_ref()
            .unwrap_or(&config.default_format)
            .to_lowercase();

        let settings = match format.as_str() {
            "mp4" => {
                let fps = self.fps.unwrap_or(config.default_fps);
                let compression_str = self
                    .compression
                    .as_ref()
                    .unwrap_or(&config.default_compression);
                let compression = parse_compression(compression_str)?;

                QueueExportSettings::Mp4(cap_export::mp4::Mp4ExportSettings {
                    fps,
                    resolution_base: resolution,
                    compression,
                    custom_bpp: self.bpp,
                    force_ffmpeg_decoder: self.force_ffmpeg_decoder,
                })
            }
            "gif" => {
                let fps = self.fps.unwrap_or(15);

                QueueExportSettings::Gif(cap_export::gif::GifExportSettings {
                    fps,
                    resolution_base: resolution,
                    quality: None,
                })
            }
            _ => return Err(format!("Unsupported format: {}", format)),
        };

        let output_path = self.output.clone().or_else(|| {
            config.get_output_dir().map(|dir| {
                let ext = if format == "gif" { "gif" } else { "mp4" };
                dir.join(format!("{}.{}", pretty_name, ext))
            })
        });

        let delete_original = self.delete_original.unwrap_or(config.delete_original);

        let job = ExportJob {
            id: uuid::Uuid::new_v4().to_string(),
            project_path,
            output_path,
            status: JobStatus::Pending,
            delete_original,
            settings,
            pretty_name: Some(pretty_name),
            added_at: chrono::Utc::now(),
            started_at: None,
            completed_at: None,
            error: None,
            deleted_at: None,
            output_size_bytes: None,
        };

        let job_id = job.id.clone();
        queue.add_job(job);
        Ok(job_id)
    }
}

#[derive(Debug, Clone)]
enum RecordingStatus {
    NotQueued,
    Pending,
    InProgress,
    Completed,
    Failed,
    Incomplete,
}

impl RecordingStatus {
    fn as_str(&self) -> &'static str {
        match self {
            RecordingStatus::NotQueued => "not queued",
            RecordingStatus::Pending => "pending",
            RecordingStatus::InProgress => "in progress",
            RecordingStatus::Completed => "completed",
            RecordingStatus::Failed => "failed",
            RecordingStatus::Incomplete => "incomplete",
        }
    }
}

fn get_recording_status(path: &PathBuf, queue: &ExportQueue) -> RecordingStatus {
    if let Ok(meta) = RecordingMeta::load_for_project(path) {
        if let Some(studio_meta) = meta.studio_meta() {
            if !matches!(
                studio_meta.status(),
                cap_project::StudioRecordingStatus::Complete
            ) {
                return RecordingStatus::Incomplete;
            }
        }
    } else {
        return RecordingStatus::Incomplete;
    }

    for job in &queue.jobs {
        if job.project_path == *path {
            return match job.status {
                JobStatus::Pending => RecordingStatus::Pending,
                JobStatus::InProgress => RecordingStatus::InProgress,
                JobStatus::Completed => RecordingStatus::Completed,
                JobStatus::Failed => RecordingStatus::Failed,
                _ => RecordingStatus::NotQueued,
            };
        }
    }

    RecordingStatus::NotQueued
}

#[derive(Debug, Clone)]
struct RecordingInfo {
    path: PathBuf,
    pretty_name: String,
    date: chrono::DateTime<chrono::Local>,
    mtime: std::time::SystemTime,
    status: RecordingStatus,
}

impl RecordingInfo {
    fn load(path: &PathBuf, queue: &ExportQueue) -> Option<Self> {
        let meta = RecordingMeta::load_for_project(path).ok()?;

        let studio_meta = meta.studio_meta();
        let is_complete = studio_meta
            .map(|sm| matches!(sm.status(), cap_project::StudioRecordingStatus::Complete))
            .unwrap_or(false);

        let status = if !is_complete {
            RecordingStatus::Incomplete
        } else {
            get_recording_status(path, queue)
        };

        let mtime = std::fs::metadata(path).ok()?.modified().ok()?;
        let date: chrono::DateTime<chrono::Local> = mtime.into();

        Some(Self {
            path: path.clone(),
            pretty_name: meta.pretty_name,
            date,
            mtime,
            status,
        })
    }

    fn display_line(&self) -> String {
        use colored::Colorize;

        let date_str = self.date.format("%Y-%m-%d %H:%M").to_string();
        let status_suffix = match self.status {
            RecordingStatus::NotQueued => "".to_string(),
            RecordingStatus::Pending => " [QUEUED]".yellow().to_string(),
            RecordingStatus::InProgress => " [EXPORTING]".blue().to_string(),
            RecordingStatus::Completed => " [EXPORTED]".green().to_string(),
            RecordingStatus::Failed => " [FAILED]".red().to_string(),
            RecordingStatus::Incomplete => " [INCOMPLETE]".dimmed().to_string(),
        };

        let name_truncated = if self.pretty_name.len() > 40 {
            format!("{}...", &self.pretty_name[..37])
        } else {
            self.pretty_name.clone()
        };

        format!(
            "{} │ {}{}",
            date_str.dimmed(),
            name_truncated,
            status_suffix
        )
    }

    fn status_icon(&self) -> &'static str {
        match self.status {
            RecordingStatus::NotQueued => "○",
            RecordingStatus::Pending => "⏳",
            RecordingStatus::InProgress => "🔄",
            RecordingStatus::Completed => "✓",
            RecordingStatus::Failed => "✗",
            RecordingStatus::Incomplete => "⚠",
        }
    }
}

fn parse_resolution(s: &str) -> Result<XY<u32>, String> {
    match s.to_lowercase().as_str() {
        "720p" => Ok(XY::new(1280, 720)),
        "1080p" => Ok(XY::new(1920, 1080)),
        "4k" => Ok(XY::new(3840, 2160)),
        _ => {
            let parts: Vec<&str> = s.split(['x', 'X']).collect();
            if parts.len() != 2 {
                return Err("Resolution must be WxH or preset (720p, 1080p, 4k)".into());
            }
            let width = parts[0].parse().map_err(|_| "Invalid width".to_string())?;
            let height = parts[1].parse().map_err(|_| "Invalid height".to_string())?;
            Ok(XY::new(width, height))
        }
    }
}

fn parse_compression(s: &str) -> Result<cap_export::mp4::ExportCompression, String> {
    match s.to_lowercase().as_str() {
        "maximum" => Ok(cap_export::mp4::ExportCompression::Maximum),
        "social" => Ok(cap_export::mp4::ExportCompression::Social),
        "web" => Ok(cap_export::mp4::ExportCompression::Web),
        "potato" => Ok(cap_export::mp4::ExportCompression::Potato),
        _ => Err(format!(
            "Invalid compression: {}. Must be one of: Maximum, Social, Web, Potato",
            s
        )),
    }
}

fn get_default_resolution(
    project_path: &PathBuf,
    studio_meta: &cap_project::StudioRecordingMeta,
) -> Result<XY<u32>, String> {
    let recordings = cap_rendering::ProjectRecordingsMeta::new(project_path, studio_meta)
        .map_err(|e| format!("Failed to load project recordings: {}", e))?;

    if let Some(first_segment) = recordings.segments.first() {
        Ok(XY::new(
            first_segment.display.width,
            first_segment.display.height,
        ))
    } else {
        Err("Recording has no display segments and cannot be exported".to_string())
    }
}

fn run_queue_list() -> Result<(), String> {
    let queue = ExportQueue::load().map_err(|e| format!("Failed to load queue: {}", e))?;
    let config = CliConfig::load().map_err(|e| format!("Failed to load config: {}", e))?;

    if queue.jobs.is_empty() {
        println!("Queue is empty.");
        if let Some(output_dir) = config.get_output_dir() {
            println!("Output directory: {}", output_dir.display());
        }
        return Ok(());
    }

    println!("Export Queue ({} jobs):", queue.jobs.len());
    if let Some(output_dir) = config.get_output_dir() {
        println!("Output directory: {}", output_dir.display());
    }
    println!();

    let pending: Vec<_> = queue
        .jobs
        .iter()
        .filter(|j| j.status == JobStatus::Pending)
        .collect();
    let completed: Vec<_> = queue
        .jobs
        .iter()
        .filter(|j| j.status == JobStatus::Completed)
        .collect();
    let failed: Vec<_> = queue
        .jobs
        .iter()
        .filter(|j| j.status == JobStatus::Failed)
        .collect();
    let in_progress: Vec<_> = queue
        .jobs
        .iter()
        .filter(|j| j.status == JobStatus::InProgress)
        .collect();

    if !pending.is_empty() {
        println!("Pending ({}):", pending.len());
        for job in &pending {
            let name = job.pretty_name.as_deref().unwrap_or("Unknown");
            println!("  ⏳ {} ({})", name, &job.id[..8]);
        }
        println!();
    }

    if !in_progress.is_empty() {
        println!("In Progress ({}):", in_progress.len());
        for job in &in_progress {
            let name = job.pretty_name.as_deref().unwrap_or("Unknown");
            println!("  🔄 {} ({})", name, &job.id[..8]);
        }
        println!();
    }

    if !completed.is_empty() {
        println!("Completed ({}):", completed.len());
        for job in &completed {
            let name = job.pretty_name.as_deref().unwrap_or("Unknown");
            let size_info = job
                .output_size_bytes
                .map(|s| format!(" - {} bytes", s))
                .unwrap_or_default();
            println!("  ✓ {}{} ({})", name, size_info, &job.id[..8]);
        }
        println!();
    }

    if !failed.is_empty() {
        println!("Failed ({}):", failed.len());
        for job in &failed {
            let name = job.pretty_name.as_deref().unwrap_or("Unknown");
            let error = job.error.as_deref().unwrap_or("Unknown error");
            println!("  ✗ {} - {} ({})", name, error, &job.id[..8]);
        }
        println!();
    }

    Ok(())
}

fn run_queue_remove(job_id: &str) -> Result<(), String> {
    let mut queue = ExportQueue::load().map_err(|e| format!("Failed to load queue: {}", e))?;

    let job = queue.jobs.iter().find(|j| j.id.starts_with(job_id));

    if let Some(job) = job {
        let full_id = job.id.clone();
        let name = job
            .pretty_name
            .clone()
            .unwrap_or_else(|| "Unknown".to_string());

        queue.remove_job(&full_id);
        queue
            .save()
            .map_err(|e| format!("Failed to save queue: {}", e))?;

        println!("Removed job: {} ({})", name, full_id);
        Ok(())
    } else {
        Err(format!("Job not found: {}", job_id))
    }
}

fn run_queue_clear() -> Result<(), String> {
    let mut queue = ExportQueue::load().map_err(|e| format!("Failed to load queue: {}", e))?;

    let before = queue.jobs.len();

    queue
        .jobs
        .retain(|j| j.status == JobStatus::Pending || j.status == JobStatus::InProgress);

    let removed = before - queue.jobs.len();

    queue
        .save()
        .map_err(|e| format!("Failed to save queue: {}", e))?;

    println!(
        "Cleared {} completed/failed jobs. {} pending jobs remain.",
        removed,
        queue.jobs.len()
    );
    Ok(())
}

enum HubAction {
    Quit,
    RunExports,
}

fn run_interactive_queue_hub() -> Result<HubAction, String> {
    use colored::Colorize;
    use inquire::Select;

    loop {
        print!("\x1B[2J\x1B[1;1H");

        println!(
            "{}",
            "╭─────────────────────────────────────────────────────────────╮".cyan()
        );
        println!(
            "{}",
            "│                    Cap Export Queue                         │".cyan()
        );
        println!(
            "{}",
            "╰─────────────────────────────────────────────────────────────╯".cyan()
        );
        println!();

        let config = CliConfig::load().map_err(|e| format!("Failed to load config: {}", e))?;
        let queue = ExportQueue::load().map_err(|e| format!("Failed to load queue: {}", e))?;

        let pending_count = queue
            .jobs
            .iter()
            .filter(|j| j.status == JobStatus::Pending)
            .count();
        let completed_count = queue
            .jobs
            .iter()
            .filter(|j| j.status == JobStatus::Completed)
            .count();
        let failed_count = queue
            .jobs
            .iter()
            .filter(|j| j.status == JobStatus::Failed)
            .count();

        println!("{}", "Queue Status:".bold());
        if pending_count > 0 {
            println!(
                "  {} {} pending",
                "⏳".yellow(),
                pending_count.to_string().yellow().bold()
            );
        }
        if completed_count > 0 {
            println!(
                "  {} {} completed",
                "✓".green(),
                completed_count.to_string().green()
            );
        }
        if failed_count > 0 {
            println!("  {} {} failed", "✗".red(), failed_count.to_string().red());
        }
        if queue.jobs.is_empty() {
            println!("  {}", "(empty)".dimmed());
        }
        println!();

        println!("{}", "Configuration:".bold());
        println!(
            "  {} {}",
            "Recordings:".dimmed(),
            config.get_recordings_dir().display().to_string().white()
        );
        if let Some(output_dir) = config.get_output_dir() {
            println!(
                "  {} {}",
                "Output:".dimmed(),
                output_dir.display().to_string().green()
            );
        } else {
            println!("  {} {}", "Output:".dimmed(), "(not set)".yellow());
        }
        println!(
            "  {} {} fps, {}, {}",
            "Defaults:".dimmed(),
            config.default_fps.to_string().white(),
            config.default_compression.white(),
            config.default_format.white()
        );
        println!();

        let mut menu_options = vec![
            format!("{}  Add recordings to queue", "a".cyan().bold()),
            format!("{}  View queue", "v".cyan().bold()),
        ];

        if pending_count > 0 {
            menu_options.push(format!(
                "{}  Run exports ({})",
                "r".cyan().bold(),
                pending_count
            ));
        }

        menu_options.push(format!("{}  Configuration", "c".cyan().bold()));

        if completed_count > 0 || failed_count > 0 {
            menu_options.push(format!("{}  Clear completed/failed", "x".cyan().bold()));
        }

        menu_options.push(format!("{}  Quit", "q".cyan().bold()));

        let choice = Select::new("", menu_options.clone())
            .with_vim_mode(true)
            .with_page_size(10)
            .without_help_message()
            .prompt();

        match choice {
            Ok(ref s) if s.contains("Add recordings") => {
                print!("\x1B[2J\x1B[1;1H");
                if let Err(e) = run_interactive_add(&config) {
                    println!("{} {}", "Error:".red().bold(), e);
                    wait_for_enter();
                }
            }
            Ok(ref s) if s.contains("View queue") => {
                print!("\x1B[2J\x1B[1;1H");
                run_interactive_queue_view()?;
            }
            Ok(ref s) if s.contains("Run exports") => {
                return Ok(HubAction::RunExports);
            }
            Ok(ref s) if s.contains("Configuration") => {
                print!("\x1B[2J\x1B[1;1H");
                run_interactive_config_editor(config)?;
            }
            Ok(ref s) if s.contains("Clear completed") => {
                run_queue_clear()?;
                println!("{}", "Cleared completed/failed jobs.".green());
                std::thread::sleep(std::time::Duration::from_millis(500));
            }
            Ok(ref s) if s.contains("Quit") => break,
            Err(_) => break,
            _ => {}
        }
    }

    Ok(HubAction::Quit)
}

fn run_interactive_add(config: &CliConfig) -> Result<(), String> {
    use colored::Colorize;
    use inquire::MultiSelect;

    let recordings_dir = config.get_recordings_dir();

    if !recordings_dir.exists() {
        return Err(format!(
            "Recordings directory does not exist: {}\nConfigure it in the Configuration menu.",
            recordings_dir.display()
        ));
    }

    println!(
        "{}",
        "╭─────────────────────────────────────────────────────────────╮".cyan()
    );
    println!(
        "{}",
        "│                    Add Recordings                           │".cyan()
    );
    println!(
        "{}",
        "╰─────────────────────────────────────────────────────────────╯".cyan()
    );
    println!();

    let queue = ExportQueue::load().map_err(|e| format!("Failed to load queue: {}", e))?;

    let mut recordings: Vec<RecordingInfo> = Vec::new();

    for entry in std::fs::read_dir(&recordings_dir)
        .map_err(|e| format!("Failed to read recordings directory: {}", e))?
    {
        let entry = entry.map_err(|e| format!("Failed to read entry: {}", e))?;
        let path = entry.path();

        if !path.is_dir() || !path.to_string_lossy().ends_with(".cap") {
            continue;
        }

        if let Some(info) = RecordingInfo::load(&path, &queue) {
            recordings.push(info);
        }
    }

    recordings.sort_by(|a, b| b.mtime.cmp(&a.mtime));

    if recordings.is_empty() {
        println!(
            "{}",
            "No .cap recordings found in the recordings directory.".yellow()
        );
        wait_for_enter();
        return Ok(());
    }

    let selectable: Vec<&RecordingInfo> = recordings
        .iter()
        .filter(|r| {
            matches!(
                r.status,
                RecordingStatus::NotQueued | RecordingStatus::Failed
            )
        })
        .collect();

    if selectable.is_empty() {
        println!(
            "{}",
            "All recordings are already queued or exported.".yellow()
        );
        println!();
        for rec in &recordings {
            println!("  {} {}", rec.status_icon().dimmed(), rec.display_line());
        }
        wait_for_enter();
        return Ok(());
    }

    let options: Vec<String> = selectable.iter().map(|r| r.display_line()).collect();

    println!("{}", "Select recordings to add:".bold());
    println!(
        "{}",
        "  j/k navigate • Space toggle • Enter confirm • Esc cancel".dimmed()
    );
    println!();

    let selected = MultiSelect::new("", options.clone())
        .with_vim_mode(true)
        .with_page_size(15)
        .prompt();

    let selected = match selected {
        Ok(s) => s,
        Err(_) => {
            println!("{}", "Cancelled.".yellow());
            return Ok(());
        }
    };

    if selected.is_empty() {
        use colored::Colorize;
        println!();
        println!("{}", "⚠ No recordings selected!".yellow().bold());
        println!(
            "{}",
            "  Tip: Use Space to toggle selection, then Enter to confirm".dimmed()
        );
        wait_for_enter();
        return Ok(());
    }

    let mut queue = ExportQueue::load().map_err(|e| format!("Failed to load queue: {}", e))?;
    let mut added = 0;

    println!();

    for selected_label in &selected {
        let idx = options.iter().position(|o| o == selected_label);
        if let Some(idx) = idx {
            let rec = selectable[idx];

            match add_recording_to_queue(rec.path.clone(), config, &mut queue) {
                Ok(job_id) => {
                    println!(
                        "  {} {} {}",
                        "✓".green(),
                        rec.pretty_name.white(),
                        format!("({})", &job_id[..8]).dimmed()
                    );
                    added += 1;
                }
                Err(e) => {
                    println!("  {} {} - {}", "✗".red(), rec.pretty_name.white(), e.red());
                }
            }
        }
    }

    if added > 0 {
        queue
            .save()
            .map_err(|e| format!("Failed to save queue: {}", e))?;
        println!();
        println!(
            "{}",
            format!("Added {} recording(s) to queue.", added)
                .green()
                .bold()
        );
    }

    wait_for_enter();
    Ok(())
}

fn add_recording_to_queue(
    project_path: PathBuf,
    config: &CliConfig,
    queue: &mut ExportQueue,
) -> Result<String, String> {
    let meta = RecordingMeta::load_for_project(&project_path)
        .map_err(|e| format!("Failed to load recording metadata: {}", e))?;

    let studio_meta = meta
        .studio_meta()
        .ok_or_else(|| "Only studio recordings can be queued".to_string())?;

    let status = studio_meta.status();
    if !matches!(status, cap_project::StudioRecordingStatus::Complete) {
        return Err(format!("Recording is not complete (status: {:?})", status));
    }

    let pretty_name = meta.pretty_name.clone();
    let default_resolution = get_default_resolution(&project_path, studio_meta)?;

    let format = config.default_format.to_lowercase();

    let settings = match format.as_str() {
        "mp4" => {
            let compression = parse_compression(&config.default_compression)?;
            QueueExportSettings::Mp4(cap_export::mp4::Mp4ExportSettings {
                fps: config.default_fps,
                resolution_base: default_resolution,
                compression,
                custom_bpp: None,
                force_ffmpeg_decoder: false,
            })
        }
        "gif" => QueueExportSettings::Gif(cap_export::gif::GifExportSettings {
            fps: 15,
            resolution_base: default_resolution,
            quality: None,
        }),
        _ => return Err(format!("Unsupported format: {}", format)),
    };

    let output_path = config.get_output_dir().map(|dir| {
        let ext = if format == "gif" { "gif" } else { "mp4" };
        dir.join(format!("{}.{}", pretty_name, ext))
    });

    let job = ExportJob {
        id: uuid::Uuid::new_v4().to_string(),
        project_path,
        output_path,
        status: JobStatus::Pending,
        delete_original: config.delete_original,
        settings,
        pretty_name: Some(pretty_name),
        added_at: chrono::Utc::now(),
        started_at: None,
        completed_at: None,
        error: None,
        deleted_at: None,
        output_size_bytes: None,
    };

    let job_id = job.id.clone();
    queue.add_job(job);
    Ok(job_id)
}

fn run_interactive_queue_view() -> Result<(), String> {
    use colored::Colorize;
    use inquire::Select;

    let queue = ExportQueue::load().map_err(|e| format!("Failed to load queue: {}", e))?;

    println!(
        "{}",
        "╭─────────────────────────────────────────────────────────────╮".cyan()
    );
    println!(
        "{}",
        "│                      Queue View                             │".cyan()
    );
    println!(
        "{}",
        "╰─────────────────────────────────────────────────────────────╯".cyan()
    );
    println!();

    if queue.jobs.is_empty() {
        println!("{}", "Queue is empty.".dimmed());
        wait_for_enter();
        return Ok(());
    }

    let pending: Vec<_> = queue
        .jobs
        .iter()
        .filter(|j| j.status == JobStatus::Pending)
        .collect();
    let completed: Vec<_> = queue
        .jobs
        .iter()
        .filter(|j| j.status == JobStatus::Completed)
        .collect();
    let failed: Vec<_> = queue
        .jobs
        .iter()
        .filter(|j| j.status == JobStatus::Failed)
        .collect();
    let in_progress: Vec<_> = queue
        .jobs
        .iter()
        .filter(|j| j.status == JobStatus::InProgress)
        .collect();

    if !in_progress.is_empty() {
        println!("{} ({})", "In Progress".blue().bold(), in_progress.len());
        for job in &in_progress {
            let name = job.pretty_name.as_deref().unwrap_or("Unknown");
            println!(
                "  {} {} {}",
                "🔄".blue(),
                name.white(),
                format!("({})", &job.id[..8]).dimmed()
            );
        }
        println!();
    }

    if !pending.is_empty() {
        println!("{} ({})", "Pending".yellow().bold(), pending.len());
        for job in &pending {
            let name = job.pretty_name.as_deref().unwrap_or("Unknown");
            println!(
                "  {} {} {}",
                "⏳".yellow(),
                name.white(),
                format!("({})", &job.id[..8]).dimmed()
            );
        }
        println!();
    }

    if !completed.is_empty() {
        println!("{} ({})", "Completed".green().bold(), completed.len());
        for job in &completed {
            let name = job.pretty_name.as_deref().unwrap_or("Unknown");
            let size_info = job
                .output_size_bytes
                .map(|s| format_bytes(s))
                .unwrap_or_default();
            println!(
                "  {} {} {} {}",
                "✓".green(),
                name.white(),
                size_info.dimmed(),
                format!("({})", &job.id[..8]).dimmed()
            );
        }
        println!();
    }

    if !failed.is_empty() {
        println!("{} ({})", "Failed".red().bold(), failed.len());
        for job in &failed {
            let name = job.pretty_name.as_deref().unwrap_or("Unknown");
            let error = job.error.as_deref().unwrap_or("Unknown error");
            println!(
                "  {} {} - {} {}",
                "✗".red(),
                name.white(),
                error.red(),
                format!("({})", &job.id[..8]).dimmed()
            );
        }
        println!();
    }

    let mut options = vec!["Back to main menu".to_string()];

    if !pending.is_empty() {
        for job in &pending {
            let name = job.pretty_name.as_deref().unwrap_or("Unknown");
            options.push(format!("Remove: {} ({})", name, &job.id[..8]));
        }
    }

    let choice = Select::new("", options)
        .with_vim_mode(true)
        .without_help_message()
        .prompt();

    if let Ok(selection) = choice {
        if selection.starts_with("Remove:") {
            if let Some(id_start) = selection.rfind('(') {
                let id_part = &selection[id_start + 1..selection.len() - 1];
                run_queue_remove(id_part)?;
            }
        }
    }

    Ok(())
}

fn format_bytes(bytes: u64) -> String {
    if bytes >= 1_000_000_000 {
        format!("{:.1} GB", bytes as f64 / 1_000_000_000.0)
    } else if bytes >= 1_000_000 {
        format!("{:.1} MB", bytes as f64 / 1_000_000.0)
    } else if bytes >= 1_000 {
        format!("{:.1} KB", bytes as f64 / 1_000.0)
    } else {
        format!("{} B", bytes)
    }
}

fn wait_for_enter() {
    use std::io::{Read, Write};
    print!("\nPress Enter to continue...");
    std::io::stdout().flush().unwrap();
    let _ = std::io::stdin().read(&mut [0u8]);
}

fn run_interactive_config_editor(mut config: CliConfig) -> Result<CliConfig, String> {
    use colored::Colorize;
    use inquire::{Select, Text};

    loop {
        print!("\x1B[2J\x1B[1;1H");

        println!(
            "{}",
            "╭─────────────────────────────────────────────────────────────╮".cyan()
        );
        println!(
            "{}",
            "│                     Configuration                           │".cyan()
        );
        println!(
            "{}",
            "╰─────────────────────────────────────────────────────────────╯".cyan()
        );
        println!();

        println!("{}", "Current Settings:".bold());
        println!(
            "  {} {}",
            "Recordings:".dimmed(),
            config.get_recordings_dir().display().to_string().white()
        );
        if let Some(output_dir) = config.get_output_dir() {
            println!(
                "  {} {}",
                "Output:".dimmed(),
                output_dir.display().to_string().green()
            );
        } else {
            println!("  {} {}", "Output:".dimmed(), "(not set)".yellow());
        }
        println!(
            "  {} {}",
            "FPS:".dimmed(),
            config.default_fps.to_string().white()
        );
        println!(
            "  {} {}",
            "Compression:".dimmed(),
            config.default_compression.white()
        );
        println!("  {} {}", "Format:".dimmed(), config.default_format.white());
        println!(
            "  {} {}",
            "Delete original:".dimmed(),
            if config.delete_original {
                "enabled".red().to_string()
            } else {
                "disabled".green().to_string()
            }
        );
        println!();

        let options = vec![
            format!("{}  Recordings directory", "1".cyan().bold()),
            format!("{}  Output directory", "2".cyan().bold()),
            format!("{}  Default FPS", "3".cyan().bold()),
            format!("{}  Default compression", "4".cyan().bold()),
            format!("{}  Default format", "5".cyan().bold()),
            format!("{}  Delete original after export", "6".cyan().bold()),
            format!("{}  Back to main menu", "q".cyan().bold()),
        ];

        let choice = Select::new("", options)
            .with_vim_mode(true)
            .without_help_message()
            .prompt();

        match choice {
            Ok(ref s) if s.contains("Recordings directory") => {
                let current = config
                    .recordings_dir
                    .as_ref()
                    .map(|p| p.display().to_string())
                    .unwrap_or_else(|| config.get_recordings_dir().display().to_string());

                let input = Text::new("Recordings directory:")
                    .with_default(&current)
                    .with_help_message("Path to Cap recordings folder")
                    .prompt();

                if let Ok(path_str) = input {
                    let path = PathBuf::from(&path_str);
                    if path.exists() {
                        let canonical = path.canonicalize().unwrap_or(path);
                        config.recordings_dir = Some(canonical.clone());
                        config
                            .save()
                            .map_err(|e| format!("Failed to save config: {}", e))?;
                    } else {
                        println!("{} Path does not exist: {}", "✗".red(), path_str.red());
                        std::thread::sleep(std::time::Duration::from_secs(1));
                    }
                }
            }
            Ok(ref s) if s.contains("Output directory") => {
                let current = config
                    .output_dir
                    .as_ref()
                    .map(|p| p.display().to_string())
                    .unwrap_or_default();

                let input = Text::new("Output directory:")
                    .with_default(&current)
                    .with_help_message("Where to save exported files (will be created if needed)")
                    .prompt();

                if let Ok(path_str) = input {
                    if path_str.is_empty() {
                        config.output_dir = None;
                        config
                            .save()
                            .map_err(|e| format!("Failed to save config: {}", e))?;
                    } else {
                        let path = PathBuf::from(&path_str);
                        if !path.exists() {
                            std::fs::create_dir_all(&path)
                                .map_err(|e| format!("Failed to create directory: {}", e))?;
                        }
                        let canonical = path.canonicalize().unwrap_or(path);
                        config.output_dir = Some(canonical.clone());
                        config
                            .save()
                            .map_err(|e| format!("Failed to save config: {}", e))?;
                    }
                }
            }
            Ok(ref s) if s.contains("Default FPS") => {
                let fps_options = vec!["15", "24", "30", "60"];
                let current_idx = fps_options
                    .iter()
                    .position(|&f| f == config.default_fps.to_string())
                    .unwrap_or(2);

                let choice = Select::new("Default FPS:", fps_options)
                    .with_starting_cursor(current_idx)
                    .with_vim_mode(true)
                    .prompt();

                if let Ok(fps_str) = choice {
                    if let Ok(fps) = fps_str.parse::<u32>() {
                        config.default_fps = fps;
                        config
                            .save()
                            .map_err(|e| format!("Failed to save config: {}", e))?;
                    }
                }
            }
            Ok(ref s) if s.contains("Default compression") => {
                let compression_options = vec!["Maximum", "Social", "Web", "Potato"];
                let current_idx = compression_options
                    .iter()
                    .position(|&c| c.eq_ignore_ascii_case(&config.default_compression))
                    .unwrap_or(3);

                let choice = Select::new("Default compression:", compression_options)
                    .with_starting_cursor(current_idx)
                    .with_vim_mode(true)
                    .with_help_message("Maximum = best quality, Potato = smallest file")
                    .prompt();

                if let Ok(compression) = choice {
                    config.default_compression = compression.to_string();
                    config
                        .save()
                        .map_err(|e| format!("Failed to save config: {}", e))?;
                }
            }
            Ok(ref s) if s.contains("Default format") => {
                let format_options = vec!["mp4", "gif"];
                let current_idx = format_options
                    .iter()
                    .position(|&f| f == config.default_format)
                    .unwrap_or(0);

                let choice = Select::new("Default format:", format_options)
                    .with_starting_cursor(current_idx)
                    .with_vim_mode(true)
                    .prompt();

                if let Ok(format) = choice {
                    config.default_format = format.to_string();
                    config
                        .save()
                        .map_err(|e| format!("Failed to save config: {}", e))?;
                }
            }
            Ok(ref s) if s.contains("Delete original") => {
                let delete_options = vec!["No (keep originals)", "Yes (delete after export)"];
                let current_idx = if config.delete_original { 1 } else { 0 };

                let choice =
                    Select::new("Delete original recordings after export?", delete_options)
                        .with_starting_cursor(current_idx)
                        .with_vim_mode(true)
                        .with_help_message(
                            "Warning: This will permanently delete source recordings!",
                        )
                        .prompt();

                if let Ok(selection) = choice {
                    let delete = selection.starts_with("Yes");
                    config.delete_original = delete;
                    config
                        .save()
                        .map_err(|e| format!("Failed to save config: {}", e))?;
                }
            }
            Ok(ref s) if s.contains("Back to main") => break,
            Err(_) => break,
            _ => {}
        }
    }

    Ok(config)
}

fn run_config_command(command: ConfigCommands) -> Result<(), String> {
    match command {
        ConfigCommands::Show => {
            let config = CliConfig::load().map_err(|e| format!("Failed to load config: {}", e))?;
            let config_path = config::config_file_path()
                .map_err(|e| format!("Failed to get config path: {}", e))?;

            println!("Configuration ({})", config_path.display());
            println!();
            println!(
                "  recordings_dir: {}",
                config
                    .recordings_dir
                    .as_ref()
                    .map(|p| p.display().to_string())
                    .unwrap_or_else(|| format!(
                        "{} (default)",
                        config.get_recordings_dir().display()
                    ))
            );
            println!(
                "  output_dir:     {}",
                config
                    .output_dir
                    .as_ref()
                    .map(|p| p.display().to_string())
                    .unwrap_or_else(|| "(not set - uses recording location)".to_string())
            );
            println!(
                "  transcripts_dir:{}",
                config
                    .transcripts_dir
                    .as_ref()
                    .map(|p| p.display().to_string())
                    .unwrap_or_else(|| "(not set)".to_string())
            );
            println!("  default_fps:    {}", config.default_fps);
            println!("  compression:    {}", config.default_compression);
            println!("  format:         {}", config.default_format);
            println!("  delete_original:{}", config.delete_original);
        }
        ConfigCommands::SetRecordingsDir { path } => {
            let mut config =
                CliConfig::load().map_err(|e| format!("Failed to load config: {}", e))?;

            if !path.exists() {
                return Err(format!("Path does not exist: {}", path.display()));
            }

            let canonical = path
                .canonicalize()
                .map_err(|e| format!("Failed to resolve path: {}", e))?;

            config.recordings_dir = Some(canonical.clone());
            config
                .save()
                .map_err(|e| format!("Failed to save config: {}", e))?;

            println!("Set recordings directory: {}", canonical.display());
        }
        ConfigCommands::SetOutputDir { path } => {
            let mut config =
                CliConfig::load().map_err(|e| format!("Failed to load config: {}", e))?;

            if !path.exists() {
                std::fs::create_dir_all(&path)
                    .map_err(|e| format!("Failed to create directory: {}", e))?;
            }

            let canonical = path
                .canonicalize()
                .map_err(|e| format!("Failed to resolve path: {}", e))?;

            config.output_dir = Some(canonical.clone());
            config
                .save()
                .map_err(|e| format!("Failed to save config: {}", e))?;

            println!("Set output directory: {}", canonical.display());
        }
        ConfigCommands::SetFps { fps } => {
            let mut config =
                CliConfig::load().map_err(|e| format!("Failed to load config: {}", e))?;
            config.default_fps = fps;
            config
                .save()
                .map_err(|e| format!("Failed to save config: {}", e))?;
            println!("Set default FPS: {}", fps);
        }
        ConfigCommands::SetCompression { level } => {
            parse_compression(&level)?;
            let mut config =
                CliConfig::load().map_err(|e| format!("Failed to load config: {}", e))?;
            config.default_compression = level.clone();
            config
                .save()
                .map_err(|e| format!("Failed to save config: {}", e))?;
            println!("Set default compression: {}", level);
        }
        ConfigCommands::SetFormat { format } => {
            let format_lower = format.to_lowercase();
            if format_lower != "mp4" && format_lower != "gif" {
                return Err("Format must be 'mp4' or 'gif'".to_string());
            }
            let mut config =
                CliConfig::load().map_err(|e| format!("Failed to load config: {}", e))?;
            config.default_format = format_lower.clone();
            config
                .save()
                .map_err(|e| format!("Failed to save config: {}", e))?;
            println!("Set default format: {}", format_lower);
        }
        ConfigCommands::SetDeleteOriginal { value } => {
            let mut config =
                CliConfig::load().map_err(|e| format!("Failed to load config: {}", e))?;
            config.delete_original = value;
            config
                .save()
                .map_err(|e| format!("Failed to save config: {}", e))?;
            println!("Set delete_original: {}", value);
        }
        ConfigCommands::SetTranscriptsDir { path } => {
            let mut config =
                CliConfig::load().map_err(|e| format!("Failed to load config: {}", e))?;

            if !path.exists() {
                return Err(format!("Path does not exist: {}", path.display()));
            }

            let canonical = path
                .canonicalize()
                .map_err(|e| format!("Failed to resolve path: {}", e))?;

            config.transcripts_dir = Some(canonical.clone());
            config
                .save()
                .map_err(|e| format!("Failed to save config: {}", e))?;

            println!("Set transcripts directory: {}", canonical.display());
        }
    }
    Ok(())
}

#[derive(Args)]
struct QueueRun {
    #[arg(long)]
    dry_run: bool,

    #[arg(long)]
    no_caffeinate: bool,

    #[arg(long)]
    force: bool,

    #[arg(long, default_value = "1048576")]
    min_output_size: u64,
}

impl QueueRun {
    async fn run(self) -> Result<(), String> {
        let mut queue = ExportQueue::load().map_err(|e| format!("Failed to load queue: {}", e))?;

        let pending_jobs: Vec<_> = queue.pending_jobs().cloned().collect();

        if pending_jobs.is_empty() {
            println!("No pending jobs in queue.");
            return Ok(());
        }

        if self.dry_run {
            println!("Dry run mode: would process {} jobs:", pending_jobs.len());
            for (idx, job) in pending_jobs.iter().enumerate() {
                println!("\n[{}/{}] Job {}", idx + 1, pending_jobs.len(), job.id);
                println!("  Project: {}", job.project_path.display());
                println!("  Status: {:?}", job.status);
                match &job.settings {
                    QueueExportSettings::Mp4(settings) => {
                        println!("  Format: mp4");
                        println!("  FPS: {}", settings.fps);
                        println!(
                            "  Resolution: {}x{}",
                            settings.resolution_base.x, settings.resolution_base.y
                        );
                        println!("  Compression: {:?}", settings.compression);
                        if let Some(bpp) = settings.custom_bpp {
                            println!("  Custom BPP: {}", bpp);
                        }
                    }
                    QueueExportSettings::Gif(settings) => {
                        println!("  Format: gif");
                        println!("  FPS: {}", settings.fps);
                        println!(
                            "  Resolution: {}x{}",
                            settings.resolution_base.x, settings.resolution_base.y
                        );
                    }
                }
                if let Some(output) = &job.output_path {
                    println!("  Output: {}", output.display());
                }
                if job.delete_original {
                    println!("  Delete original: true");
                }
            }
            return Ok(());
        }

        if let Some(lock) = &queue.processing_lock {
            if !lock.is_stale() {
                return Err(format!(
                    "Queue is already being processed by PID {}. If this is incorrect, remove the lock and try again.",
                    lock.pid
                ));
            }
            println!("Found stale lock from PID {}, proceeding...", lock.pid);
        }

        queue.processing_lock = Some(queue::ProcessingLock::new());
        queue
            .save()
            .map_err(|e| format!("Failed to save queue: {}", e))?;

        #[cfg(target_os = "macos")]
        let caffeinate_process = if !self.no_caffeinate {
            spawn_caffeinate()
        } else {
            None
        };

        let mut completed_count = 0;
        let mut failed_count = 0;

        let total_jobs = pending_jobs.len();

        for (idx, job) in pending_jobs.iter().enumerate() {
            let job_number = idx + 1;
            let job_name = job.pretty_name.as_deref().unwrap_or("Unnamed recording");

            println!("\n[{}/{}] Processing: {}", job_number, total_jobs, job_name);
            println!("  Project: {}", job.project_path.display());

            let job_id = job.id.clone();

            if let Err(e) = job.validate_project_exists() {
                eprintln!("  Error: {}", e);
                if let Some(job) = queue.find_job_mut(&job_id) {
                    job.status = JobStatus::Failed;
                    job.error = Some(format!("Project validation failed: {}", e));
                    job.completed_at = Some(chrono::Utc::now());
                }
                queue
                    .save()
                    .map_err(|e| format!("Failed to save queue: {}", e))?;
                failed_count += 1;
                continue;
            }

            if let Some(job) = queue.find_job_mut(&job_id) {
                job.status = JobStatus::InProgress;
                job.started_at = Some(chrono::Utc::now());
            }
            queue
                .save()
                .map_err(|e| format!("Failed to save queue: {}", e))?;

            let export_result = export_job(
                &job.project_path,
                &job.settings,
                job.output_path.as_deref(),
                job_number,
                total_jobs,
            )
            .await;

            match export_result {
                Ok(ExportJobResult {
                    output_path,
                    source_size,
                }) => {
                    println!();

                    let output_size = match std::fs::metadata(&output_path) {
                        Ok(m) => m.len(),
                        Err(e) => {
                            eprintln!("  ✗ Export completed but output file not found: {}", e);
                            if let Some(job) = queue.find_job_mut(&job_id) {
                                job.status = JobStatus::Failed;
                                job.completed_at = Some(chrono::Utc::now());
                                job.error = Some(format!("Output file not found: {}", e));
                            }
                            queue
                                .save()
                                .map_err(|e| format!("Failed to save queue: {}", e))?;
                            failed_count += 1;
                            continue;
                        }
                    };

                    if output_size < self.min_output_size {
                        eprintln!(
                            "  ⚠ Export completed but file size ({} bytes) is below minimum ({} bytes)",
                            output_size, self.min_output_size
                        );
                        eprintln!("  Skipping original deletion due to size validation failure");
                        if let Some(job) = queue.find_job_mut(&job_id) {
                            job.status = JobStatus::Completed;
                            job.completed_at = Some(chrono::Utc::now());
                            job.output_size_bytes = Some(output_size);
                            job.error = Some(format!(
                                "Output size {} below minimum {}",
                                output_size, self.min_output_size
                            ));
                        }
                        completed_count += 1;
                    } else {
                        println!("  ✓ Export completed: {}", output_path.display());
                        println!("  Output size: {} bytes", output_size);

                        let mut deleted = false;
                        if job.delete_original {
                            let verified_size = std::fs::metadata(&output_path)
                                .map(|m| m.len())
                                .unwrap_or(0);

                            if verified_size != source_size || verified_size == 0 {
                                eprintln!(
                                    "  ⚠ Size verification failed: source={} destination={} — skipping deletion",
                                    source_size, verified_size
                                );
                            } else {
                                let original_size: u64 = walkdir::WalkDir::new(&job.project_path)
                                    .into_iter()
                                    .filter_map(|e| e.ok())
                                    .filter_map(|e| e.metadata().ok())
                                    .filter(|m| m.is_file())
                                    .map(|m| m.len())
                                    .sum();

                                let compression = if output_size > 0 {
                                    format!(
                                        "{:.1}x compression",
                                        original_size as f64 / output_size as f64
                                    )
                                } else {
                                    "unknown".to_string()
                                };
                                println!(
                                    "  Original size: {} bytes ({})",
                                    original_size, compression
                                );
                                println!(
                                    "  Export verified: {} bytes match on destination",
                                    verified_size
                                );

                                let should_delete = true;

                                if should_delete {
                                    match std::fs::remove_dir_all(&job.project_path) {
                                        Ok(_) => {
                                            println!(
                                                "  ✓ Deleted original: {}",
                                                job.project_path.display()
                                            );
                                            deleted = true;
                                        }
                                        Err(e) => eprintln!("  ⚠ Failed to delete original: {}", e),
                                    }
                                } else {
                                    println!("  Skipped deletion");
                                }
                            }
                        }

                        if let Some(job) = queue.find_job_mut(&job_id) {
                            job.status = JobStatus::Completed;
                            job.completed_at = Some(chrono::Utc::now());
                            job.output_size_bytes = Some(output_size);
                            if deleted {
                                job.deleted_at = Some(chrono::Utc::now());
                            }
                        }
                        completed_count += 1;
                    }
                }
                Err(e) => {
                    eprintln!("  ✗ Export failed: {}", e);
                    if let Some(job) = queue.find_job_mut(&job_id) {
                        job.status = JobStatus::Failed;
                        job.error = Some(e);
                        job.completed_at = Some(chrono::Utc::now());
                    }
                    failed_count += 1;
                }
            }

            queue
                .save()
                .map_err(|e| format!("Failed to save queue: {}", e))?;
        }

        #[cfg(target_os = "macos")]
        if let Some(mut process) = caffeinate_process {
            let _ = process.kill();
        }

        queue.processing_lock = None;
        queue
            .save()
            .map_err(|e| format!("Failed to save queue: {}", e))?;

        println!("\nQueue processing complete:");
        println!("  Completed: {}", completed_count);
        println!("  Failed: {}", failed_count);

        Ok(())
    }
}

struct ExportJobResult {
    output_path: PathBuf,
    source_size: u64,
}

async fn export_job(
    project_path: &std::path::Path,
    settings: &QueueExportSettings,
    output_path: Option<&std::path::Path>,
    job_number: usize,
    total_jobs: usize,
) -> Result<ExportJobResult, String> {
    if let Some(custom_output) = output_path {
        let parent = custom_output.parent().unwrap_or(custom_output);
        std::fs::create_dir_all(parent).map_err(|e| {
            format!(
                "Output directory not writable before export: {} ({})",
                parent.display(),
                e
            )
        })?;
        let test_file = parent.join(".cap-write-test");
        std::fs::write(&test_file, b"test").map_err(|e| {
            format!(
                "Output directory not writable before export: {} ({})",
                parent.display(),
                e
            )
        })?;
        let _ = std::fs::remove_file(&test_file);
    }

    let force_ffmpeg_decoder = match settings {
        QueueExportSettings::Mp4(s) => s.force_ffmpeg_decoder,
        QueueExportSettings::Gif(_) => false,
    };

    let exporter_base = ExporterBase::builder(project_path.to_path_buf())
        .with_force_ffmpeg_decoder(force_ffmpeg_decoder)
        .build()
        .await
        .map_err(|e| format!("Failed to build exporter: {}", e))?;

    let exporter_output_path = match settings {
        QueueExportSettings::Mp4(mp4_settings) => {
            let total_frames = exporter_base.total_frames(mp4_settings.fps);
            let mut stdout = std::io::stdout();

            mp4_settings
                .export(exporter_base, move |frame_num| {
                    let percentage = if total_frames > 0 {
                        (frame_num as f64 / total_frames as f64 * 100.0) as u32
                    } else {
                        0
                    };

                    print!(
                        "\r[{}/{}] Exporting - frame {}/{} ({}%)",
                        job_number, total_jobs, frame_num, total_frames, percentage
                    );
                    stdout.flush().unwrap();
                    true
                })
                .await
                .map_err(|e| format!("MP4 export failed: {}", e))?
        }
        QueueExportSettings::Gif(gif_settings) => {
            let total_frames = exporter_base.total_frames(gif_settings.fps);
            let mut stdout = std::io::stdout();

            gif_settings
                .export(exporter_base, move |frame_num| {
                    let percentage = if total_frames > 0 {
                        (frame_num as f64 / total_frames as f64 * 100.0) as u32
                    } else {
                        0
                    };

                    print!(
                        "\r[{}/{}] Exporting - frame {}/{} ({}%)",
                        job_number, total_jobs, frame_num, total_frames, percentage
                    );
                    stdout.flush().unwrap();
                    true
                })
                .await
                .map_err(|e| format!("GIF export failed: {}", e))?
        }
    };

    let source_size = std::fs::metadata(&exporter_output_path)
        .map(|m| m.len())
        .map_err(|e| format!("Failed to read source export size: {}", e))?;

    if let Some(custom_output) = output_path {
        let mut final_output = custom_output.to_path_buf();
        match settings {
            QueueExportSettings::Mp4(_) => {
                if final_output.extension() != Some(std::ffi::OsStr::new("mp4")) {
                    final_output.set_extension("mp4");
                }
            }
            QueueExportSettings::Gif(_) => {
                if final_output.extension() != Some(std::ffi::OsStr::new("gif")) {
                    final_output.set_extension("gif");
                }
            }
        }

        if let Some(parent) = final_output.parent() {
            std::fs::create_dir_all(parent)
                .map_err(|e| format!("Failed to create output directory: {}", e))?;
        }

        std::fs::copy(&exporter_output_path, &final_output)
            .map_err(|e| format!("Failed to copy to custom output path: {}", e))?;

        let dest_size = std::fs::metadata(&final_output)
            .map(|m| m.len())
            .map_err(|e| format!("Failed to verify destination file: {}", e))?;

        if dest_size != source_size {
            return Err(format!(
                "Size mismatch after copy: source={} dest={} (destination may be corrupt)",
                source_size, dest_size
            ));
        }

        Ok(ExportJobResult {
            output_path: final_output,
            source_size,
        })
    } else {
        Ok(ExportJobResult {
            output_path: exporter_output_path,
            source_size,
        })
    }
}

#[cfg(target_os = "macos")]
fn spawn_caffeinate() -> Option<std::process::Child> {
    std::process::Command::new("caffeinate")
        .args(["-i"])
        .spawn()
        .ok()
}

#[derive(Args)]
struct SyncArgs {
    #[arg(long)]
    suggest_delete: bool,

    #[arg(long)]
    transcripts_dir: Option<PathBuf>,
}

struct SyncRecording {
    path: PathBuf,
    pretty_name: String,
    bundle_size: u64,
    is_complete: bool,
    export_path: Option<PathBuf>,
    transcript_preview: Option<String>,
}

fn compute_dir_size(path: &std::path::Path) -> u64 {
    walkdir::WalkDir::new(path)
        .into_iter()
        .filter_map(|e| e.ok())
        .filter_map(|e| e.metadata().ok())
        .filter(|m| m.is_file())
        .map(|m| m.len())
        .sum()
}

fn load_transcript_index(transcripts_dir: &std::path::Path) -> HashMap<String, String> {
    let mut index: HashMap<String, String> = HashMap::new();

    for entry in walkdir::WalkDir::new(transcripts_dir)
        .into_iter()
        .filter_map(|e| e.ok())
    {
        let path = entry.path();
        if path.extension().and_then(|e| e.to_str()) != Some("json") {
            continue;
        }

        let Ok(content) = std::fs::read_to_string(path) else {
            continue;
        };
        let Ok(val) = serde_json::from_str::<serde_json::Value>(&content) else {
            continue;
        };

        let source_files = val
            .get("source_files")
            .and_then(|v| v.as_array())
            .or_else(|| val.get("sourceFiles").and_then(|v| v.as_array()));

        let transcript = val.get("transcript").and_then(|v| v.as_str()).unwrap_or("");

        if transcript.is_empty() {
            continue;
        }

        let preview: String = transcript
            .split_whitespace()
            .take(20)
            .collect::<Vec<_>>()
            .join(" ");

        let preview = if transcript.split_whitespace().count() > 20 {
            format!("{}...", preview)
        } else {
            preview
        };

        if let Some(files) = source_files {
            for f in files {
                if let Some(s) = f.as_str() {
                    let key = std::path::Path::new(s)
                        .file_stem()
                        .and_then(|s| s.to_str())
                        .unwrap_or(s)
                        .to_string();
                    index.insert(key, preview.clone());
                }
            }
        }

        if let Some(stem) = path.file_stem().and_then(|s| s.to_str()) {
            index.insert(stem.to_string(), preview);
        }
    }

    index
}

fn run_sync(args: SyncArgs) -> Result<(), String> {
    use colored::Colorize;

    let config = CliConfig::load().map_err(|e| format!("Failed to load config: {}", e))?;
    let queue = ExportQueue::load().map_err(|e| format!("Failed to load queue: {}", e))?;
    let recordings_dir = config.get_recordings_dir();

    if !recordings_dir.exists() {
        return Err(format!(
            "Recordings directory does not exist: {}",
            recordings_dir.display()
        ));
    }

    let output_dir = config.get_output_dir();

    let mut export_files: HashMap<String, PathBuf> = HashMap::new();
    if let Some(ref dir) = output_dir {
        if dir.exists() {
            for entry in std::fs::read_dir(dir)
                .map_err(|e| format!("Failed to read output directory: {}", e))?
            {
                let Ok(entry) = entry else { continue };
                let path = entry.path();
                if path.extension().and_then(|e| e.to_str()) == Some("mp4") {
                    if let Some(stem) = path.file_stem().and_then(|s| s.to_str()) {
                        export_files.insert(stem.to_string(), path);
                    }
                }
            }
        }
    }

    let transcripts_dir = args
        .transcripts_dir
        .or_else(|| config.get_transcripts_dir());

    let transcript_index = transcripts_dir
        .as_ref()
        .filter(|d| d.exists())
        .map(|d| load_transcript_index(d))
        .unwrap_or_default();

    let mut recordings: Vec<SyncRecording> = Vec::new();

    for entry in std::fs::read_dir(&recordings_dir)
        .map_err(|e| format!("Failed to read recordings directory: {}", e))?
    {
        let Ok(entry) = entry else { continue };
        let path = entry.path();

        if !path.is_dir() || !path.to_string_lossy().ends_with(".cap") {
            continue;
        }

        let Ok(meta) = RecordingMeta::load_for_project(&path) else {
            recordings.push(SyncRecording {
                path,
                pretty_name: "Unknown".to_string(),
                bundle_size: 0,
                is_complete: false,
                export_path: None,
                transcript_preview: None,
            });
            continue;
        };

        let is_complete = meta
            .studio_meta()
            .map(|sm| matches!(sm.status(), cap_project::StudioRecordingStatus::Complete))
            .unwrap_or(false);

        let pretty_name = meta.pretty_name.clone();
        let bundle_size = compute_dir_size(&path);

        let export_path = find_export_for_recording(&path, &pretty_name, &queue, &export_files);

        let transcript_preview = transcript_index
            .get(&pretty_name)
            .or_else(|| {
                path.file_stem()
                    .and_then(|s| s.to_str())
                    .and_then(|stem| transcript_index.get(stem))
            })
            .cloned();

        recordings.push(SyncRecording {
            path,
            pretty_name,
            bundle_size,
            is_complete,
            export_path,
            transcript_preview,
        });
    }

    recordings.sort_by(|a, b| a.pretty_name.cmp(&b.pretty_name));

    let exported: Vec<&SyncRecording> = recordings
        .iter()
        .filter(|r| r.is_complete && r.export_path.is_some())
        .collect();
    let not_exported: Vec<&SyncRecording> = recordings
        .iter()
        .filter(|r| r.is_complete && r.export_path.is_none())
        .collect();
    let incomplete: Vec<&SyncRecording> = recordings.iter().filter(|r| !r.is_complete).collect();

    println!(
        "{}",
        "╭─────────────────────────────────────────────────────────────╮".cyan()
    );
    println!(
        "{}",
        "│                      Recording Sync                         │".cyan()
    );
    println!(
        "{}",
        "╰─────────────────────────────────────────────────────────────╯".cyan()
    );
    println!();

    println!(
        "  {} recordings total  │  {} exported  │  {} not exported  │  {} incomplete",
        recordings.len().to_string().white().bold(),
        exported.len().to_string().green().bold(),
        not_exported.len().to_string().yellow().bold(),
        incomplete.len().to_string().dimmed()
    );
    println!();

    if !exported.is_empty() {
        println!("{} ({})", "Exported".green().bold(), exported.len());
        for rec in &exported {
            let size_str = format_bytes(rec.bundle_size);
            print!(
                "  {} {} {}",
                "✓".green(),
                rec.pretty_name.white(),
                size_str.dimmed()
            );
            if let Some(ref preview) = rec.transcript_preview {
                print!("\n    {} {}", "📝".dimmed(), preview.dimmed());
            }
            println!();
        }
        println!();
    }

    if !not_exported.is_empty() {
        println!(
            "{} ({})",
            "Not Exported".yellow().bold(),
            not_exported.len()
        );
        for rec in &not_exported {
            let size_str = format_bytes(rec.bundle_size);
            print!(
                "  {} {} {}",
                "○".yellow(),
                rec.pretty_name.white(),
                size_str.dimmed()
            );
            if let Some(ref preview) = rec.transcript_preview {
                print!("\n    {} {}", "📝".dimmed(), preview.dimmed());
            }
            println!();
        }
        println!();
    }

    if !incomplete.is_empty() {
        println!("{} ({})", "Incomplete".dimmed(), incomplete.len());
        for rec in &incomplete {
            let size_str = format_bytes(rec.bundle_size);
            println!(
                "  {} {} {}",
                "⚠".dimmed(),
                rec.pretty_name.dimmed(),
                size_str.dimmed()
            );
        }
        println!();
    }

    if args.suggest_delete && !exported.is_empty() {
        let total_reclaimable: u64 = exported.iter().map(|r| r.bundle_size).sum();
        println!(
            "{}",
            "Suggested for deletion (exported + verified):".red().bold()
        );
        for rec in &exported {
            if rec.export_path.as_ref().is_some_and(|p| p.exists()) {
                println!(
                    "  {} {} ({})",
                    "🗑".red(),
                    rec.path.display().to_string().dimmed(),
                    format_bytes(rec.bundle_size).white()
                );
            }
        }
        println!();
        println!(
            "  Total reclaimable: {}",
            format_bytes(total_reclaimable).green().bold()
        );
    }

    Ok(())
}

fn find_export_for_recording(
    recording_path: &std::path::Path,
    pretty_name: &str,
    queue: &ExportQueue,
    export_files: &HashMap<String, PathBuf>,
) -> Option<PathBuf> {
    for job in &queue.jobs {
        if job.status != JobStatus::Completed {
            continue;
        }
        if job.project_path == recording_path {
            if let Some(ref output) = job.output_path {
                if output.exists() {
                    return Some(output.clone());
                }
            }
        }
    }

    if let Some(path) = export_files.get(pretty_name) {
        return Some(path.clone());
    }

    None
}

#[tokio::main]
async fn main() -> Result<(), String> {
    // let (layer, handle) = tracing_subscriber::reload::Layer::new(None::<DynLoggingLayer>);

    let registry = tracing_subscriber::registry().with(tracing_subscriber::filter::filter_fn(
        (|v| v.target().starts_with("cap_")) as fn(&tracing::Metadata) -> bool,
    ));

    registry
        // .with(layer)
        .with(
            tracing_subscriber::fmt::layer()
                .with_ansi(true)
                .with_target(true),
        )
        .init();

    let cli = Cli::parse();

    match cli.command {
        None => {
            if let Err(e) = run_sync(SyncArgs {
                suggest_delete: false,
                transcripts_dir: None,
            }) {
                eprintln!("Sync error: {e}");
                std::process::exit(1);
            }
        }
        Some(Commands::Export(e)) => {
            if let Err(e) = e.run().await {
                eprint!("Export failed: {e}")
            }
        }
        Some(Commands::Queue(QueueArgs { command })) => match command {
            None => match run_interactive_queue_hub() {
                Ok(HubAction::RunExports) => {
                    let runner = QueueRun {
                        dry_run: false,
                        no_caffeinate: false,
                        force: false,
                        min_output_size: 1048576,
                    };
                    if let Err(e) = runner.run().await {
                        eprintln!("Export error: {e}");
                        std::process::exit(1);
                    }
                }
                Ok(HubAction::Quit) => {}
                Err(e) => {
                    eprintln!("Queue error: {e}");
                    std::process::exit(1);
                }
            },
            Some(QueueCommands::Add(add)) => {
                if let Err(e) = add.run() {
                    eprintln!("Failed to add to queue: {e}");
                    std::process::exit(1);
                }
            }
            Some(QueueCommands::List) => {
                if let Err(e) = run_queue_list() {
                    eprintln!("Failed to list queue: {e}");
                    std::process::exit(1);
                }
            }
            Some(QueueCommands::Run(run)) => {
                if let Err(e) = run.run().await {
                    eprintln!("Failed to run queue: {e}");
                    std::process::exit(1);
                }
            }
            Some(QueueCommands::Remove(remove)) => {
                if let Err(e) = run_queue_remove(&remove.job_id) {
                    eprintln!("Failed to remove job: {e}");
                    std::process::exit(1);
                }
            }
            Some(QueueCommands::Clear) => {
                if let Err(e) = run_queue_clear() {
                    eprintln!("Failed to clear queue: {e}");
                    std::process::exit(1);
                }
            }
        },
        Some(Commands::Config(ConfigArgs { command })) => {
            if let Err(e) = run_config_command(command) {
                eprintln!("Config error: {e}");
                std::process::exit(1);
            }
        }
        Some(Commands::Sync(sync_args)) => {
            if let Err(e) = run_sync(sync_args) {
                eprintln!("Sync error: {e}");
                std::process::exit(1);
            }
        }
        #[cfg(not(target_os = "linux"))]
        Some(Commands::Record(RecordArgs { command, args })) => match command {
            Some(RecordCommands::Screens) => {
                let screens = cap_recording::screen_capture::list_displays();

                for (i, (screen, target)) in screens.iter().enumerate() {
                    println!(
                        "
screen {}:
  id: {}
  name: {}
  fps: {}",
                        i,
                        screen.id,
                        screen.name,
                        target.refresh_rate()
                    );
                }
            }
            Some(RecordCommands::Windows) => {
                let windows = cap_recording::screen_capture::list_windows();

                for (i, (window, target)) in windows.iter().enumerate() {
                    println!(
                        "
window {}:
  id: {}
  name: {}
  fps: {}",
                        i,
                        window.id,
                        window.name,
                        target.display().unwrap().refresh_rate()
                    );
                }
            }
            Some(RecordCommands::Cameras) => {
                let cameras = cap_camera::list_cameras().collect::<Vec<_>>();

                let mut info = vec![];
                for camera_info in cameras {
                    info.push(json!({
                        "display_name": camera_info.display_name()
                    }));
                }

                println!("{}", serde_json::to_string_pretty(&info).unwrap());
            }
            None => {
                args.run().await?;
            }
        },
    }

    Ok(())
}

#[derive(Args)]
struct Export {
    project_path: PathBuf,
    output_path: Option<PathBuf>,
}

impl Export {
    async fn run(self) -> Result<(), String> {
        let exporter_base = ExporterBase::builder(self.project_path)
            .build()
            .await
            .map_err(|v| format!("Exporter build error: {v}"))?;

        let mut stdout = stdout();

        let exporter_output_path = cap_export::mp4::Mp4ExportSettings {
            fps: 60,
            resolution_base: XY::new(1920, 1080),
            compression: cap_export::mp4::ExportCompression::Maximum,
            custom_bpp: None,
            force_ffmpeg_decoder: false,
        }
        .export(exporter_base, move |_f| {
            // print!("\rrendered frame {f}");

            stdout.flush().unwrap();
            true
        })
        .await
        .map_err(|v| format!("Exporter error: {v}"))?;

        let output_path = if let Some(output_path) = self.output_path {
            std::fs::copy(&exporter_output_path, &output_path).unwrap();
            output_path
        } else {
            exporter_output_path
        };

        info!("Exported video to '{}'", output_path.display());

        Ok(())
    }
}

// fn ffmpeg_callback_experiment() {
//     unsafe {
//         unsafe extern "C" fn ffmpeg_log_callback(
//             arg1: *mut std::ffi::c_void,
//             arg2: std::ffi::c_int,
//             arg3: *const std::ffi::c_char,
//             arg4: *mut std::ffi::c_char,
//         ) {
//             // ffmpeg::sys::AVClass;

//             if !arg1.is_null() {
//                 let arg1_ptr = arg1;
//                 let arg1 = **(arg1 as *mut *mut AVClass);
//                 dbg!(CStr::from_ptr(arg1.class_name));
//                 if let Some(item_name_fn) = arg1.item_name {
//                     dbg!(CStr::from_ptr(item_name_fn(arg1_ptr)));
//                 }
//             }

//             // let class_name = if !arg1.is_null() {
//             //     CStr::from_ptr((*arg1).class_name)
//             // } else {
//             //     "unknown".to_string()
//             // };

//             // println!("[{class_name}] {arg2} {s:?}",);
//         }

//         ffmpeg::sys::av_log_set_callback(Some(ffmpeg_log_callback));
//     }
// }
