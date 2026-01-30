use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::{
    fmt,
    fs::{self, File},
    io::Write,
    path::PathBuf,
};

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum JobStatus {
    Pending,
    InProgress,
    Completed,
    Failed,
    Cancelled,
    Skipped,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(tag = "format")]
pub enum QueueExportSettings {
    Mp4(cap_export::mp4::Mp4ExportSettings),
    Gif(cap_export::gif::GifExportSettings),
}

impl Default for QueueExportSettings {
    fn default() -> Self {
        QueueExportSettings::Mp4(cap_export::mp4::Mp4ExportSettings {
            fps: 60,
            resolution_base: cap_project::XY::new(1920, 1080),
            compression: cap_export::mp4::ExportCompression::Maximum,
            custom_bpp: None,
            force_ffmpeg_decoder: false,
        })
    }
}

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct ExportJob {
    pub id: String,
    pub project_path: PathBuf,
    pub output_path: Option<PathBuf>,
    pub status: JobStatus,
    pub delete_original: bool,
    pub settings: QueueExportSettings,
    pub pretty_name: Option<String>,
    pub added_at: DateTime<Utc>,
    pub started_at: Option<DateTime<Utc>>,
    pub completed_at: Option<DateTime<Utc>>,
    pub error: Option<String>,
    #[serde(default)]
    pub deleted_at: Option<DateTime<Utc>>,
    #[serde(default)]
    pub output_size_bytes: Option<u64>,
}

impl ExportJob {
    pub fn validate_project_exists(&self) -> Result<(), QueueError> {
        if self.project_path.as_os_str().is_empty() {
            return Err(QueueError::ProjectNotFound(self.project_path.clone()));
        }

        if !self.project_path.exists() {
            return Err(QueueError::ProjectNotFound(self.project_path.clone()));
        }

        if self.project_path.join("content").exists() {
            Ok(())
        } else {
            Err(QueueError::ProjectNotFound(self.project_path.clone()))
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct ProcessingLock {
    pub pid: u32,
    pub started_at: DateTime<Utc>,
}

impl ProcessingLock {
    pub fn new() -> Self {
        Self {
            pid: std::process::id(),
            started_at: Utc::now(),
        }
    }

    pub fn is_stale(&self) -> bool {
        #[cfg(unix)]
        {
            use std::process::Command;
            Command::new("kill")
                .args(["-0", &self.pid.to_string()])
                .output()
                .map(|output| !output.status.success())
                .unwrap_or(true)
        }

        #[cfg(windows)]
        {
            use std::process::Command;
            Command::new("tasklist")
                .args(["/FI", &format!("PID eq {}", self.pid), "/NH"])
                .output()
                .map(|output| String::from_utf8_lossy(&output.stdout).contains("No tasks"))
                .unwrap_or(true)
        }

        #[cfg(not(any(unix, windows)))]
        {
            false
        }
    }
}

impl Default for ProcessingLock {
    fn default() -> Self {
        Self::new()
    }
}

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct ExportQueue {
    pub version: u32,
    pub jobs: Vec<ExportJob>,
    pub last_modified: DateTime<Utc>,
    pub processing_lock: Option<ProcessingLock>,
}

impl ExportQueue {
    pub fn new() -> Self {
        Self {
            version: 1,
            jobs: Vec::new(),
            last_modified: Utc::now(),
            processing_lock: None,
        }
    }

    pub fn load() -> Result<Self, QueueError> {
        let path = queue_file_path()?;

        if !path.exists() {
            return Ok(Self::new());
        }

        let content = fs::read_to_string(&path)?;

        if content.is_empty() {
            return Ok(Self::new());
        }

        let queue: ExportQueue = serde_json::from_str(&content).map_err(|e| {
            if content.trim().starts_with('{') {
                QueueError::Json(e)
            } else {
                QueueError::Io(std::io::Error::new(
                    std::io::ErrorKind::InvalidData,
                    "corrupted queue file",
                ))
            }
        })?;

        if queue.version > 1 {
            return Err(QueueError::FutureVersion(queue.version));
        }

        Ok(queue)
    }

    pub fn save(&mut self) -> Result<(), QueueError> {
        self.last_modified = Utc::now();
        let path = queue_file_path()?;

        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }

        let temp_path = path.with_extension("tmp");

        let mut file = File::create(&temp_path)?;
        file.write_all(serde_json::to_string_pretty(self)?.as_bytes())?;
        file.sync_all()?;
        drop(file);

        let rename_result = fs::rename(&temp_path, &path);
        if rename_result.is_err() {
            let _ = fs::remove_file(&temp_path);
        }
        rename_result?;

        Ok(())
    }

    pub fn add_job(&mut self, job: ExportJob) {
        self.jobs.push(job);
    }

    pub fn find_job(&self, job_id: &str) -> Option<&ExportJob> {
        self.jobs.iter().find(|j| j.id == job_id)
    }

    pub fn find_job_mut(&mut self, job_id: &str) -> Option<&mut ExportJob> {
        self.jobs.iter_mut().find(|j| j.id == job_id)
    }

    pub fn pending_jobs(&self) -> impl Iterator<Item = &ExportJob> {
        self.jobs.iter().filter(|j| j.status == JobStatus::Pending)
    }

    pub fn remove_job(&mut self, job_id: &str) -> Option<ExportJob> {
        if let Some(idx) = self.jobs.iter().position(|j| j.id == job_id) {
            Some(self.jobs.remove(idx))
        } else {
            None
        }
    }
}

impl Default for ExportQueue {
    fn default() -> Self {
        Self::new()
    }
}

pub fn queue_file_path() -> Result<PathBuf, QueueError> {
    #[cfg(target_os = "macos")]
    {
        dirs::home_dir()
            .ok_or_else(|| {
                QueueError::Io(std::io::Error::new(
                    std::io::ErrorKind::NotFound,
                    "home directory not found",
                ))
            })
            .map(|home| {
                home.join("Library")
                    .join("Application Support")
                    .join("so.cap.cli")
                    .join("export-queue.json")
            })
    }

    #[cfg(target_os = "windows")]
    {
        dirs::data_local_dir()
            .ok_or_else(|| {
                QueueError::Io(std::io::Error::new(
                    std::io::ErrorKind::NotFound,
                    "local app data directory not found",
                ))
            })
            .map(|local_data| local_data.join("so.cap.cli").join("export-queue.json"))
    }

    #[cfg(target_os = "linux")]
    {
        dirs::config_dir()
            .ok_or_else(|| {
                QueueError::Io(std::io::Error::new(
                    std::io::ErrorKind::NotFound,
                    "config directory not found",
                ))
            })
            .map(|config| config.join("cap").join("export-queue.json"))
    }

    #[cfg(not(any(target_os = "macos", target_os = "windows", target_os = "linux")))]
    {
        Err(QueueError::Io(std::io::Error::new(
            std::io::ErrorKind::Unsupported,
            "unsupported platform",
        )))
    }
}

#[derive(Debug)]
pub enum QueueError {
    Io(std::io::Error),
    Json(serde_json::Error),
    FutureVersion(u32),
    ProjectNotFound(PathBuf),
}

impl fmt::Display for QueueError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            QueueError::Io(e) => write!(f, "IO error: {}", e),
            QueueError::Json(e) => write!(f, "JSON error: {}", e),
            QueueError::FutureVersion(v) => write!(
                f,
                "Queue file version {} is not supported by this version of the CLI",
                v
            ),
            QueueError::ProjectNotFound(path) => {
                write!(f, "Project not found at path: {}", path.display())
            }
        }
    }
}

impl std::error::Error for QueueError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            QueueError::Io(e) => Some(e),
            QueueError::Json(e) => Some(e),
            QueueError::FutureVersion(_) | QueueError::ProjectNotFound(_) => None,
        }
    }
}

impl From<std::io::Error> for QueueError {
    fn from(err: std::io::Error) -> Self {
        QueueError::Io(err)
    }
}

impl From<serde_json::Error> for QueueError {
    fn from(err: serde_json::Error) -> Self {
        QueueError::Json(err)
    }
}
