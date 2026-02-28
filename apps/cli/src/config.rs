use serde::{Deserialize, Serialize};
use std::{
    fs::{self, File},
    io::Write,
    path::PathBuf,
};

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct CliConfig {
    pub recordings_dir: Option<PathBuf>,
    pub output_dir: Option<PathBuf>,
    #[serde(default)]
    pub transcripts_dir: Option<PathBuf>,
    pub default_fps: u32,
    pub default_compression: String,
    pub default_format: String,
    pub delete_original: bool,
}

impl Default for CliConfig {
    fn default() -> Self {
        Self {
            recordings_dir: None,
            output_dir: None,
            transcripts_dir: None,
            default_fps: 30,
            default_compression: "Potato".to_string(),
            default_format: "mp4".to_string(),
            delete_original: true,
        }
    }
}

impl CliConfig {
    pub fn load() -> Result<Self, ConfigError> {
        let path = config_file_path()?;

        if !path.exists() {
            return Ok(Self::default());
        }

        let content = fs::read_to_string(&path)?;

        if content.is_empty() {
            return Ok(Self::default());
        }

        serde_json::from_str(&content).map_err(ConfigError::Json)
    }

    pub fn save(&self) -> Result<(), ConfigError> {
        let path = config_file_path()?;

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

    pub fn get_recordings_dir(&self) -> PathBuf {
        self.recordings_dir.clone().unwrap_or_else(|| {
            #[cfg(target_os = "macos")]
            {
                dirs::home_dir()
                    .unwrap()
                    .join("Library/Application Support/so.cap.desktop.dev/recordings")
            }
            #[cfg(target_os = "linux")]
            {
                dirs::home_dir()
                    .unwrap()
                    .join(".local/share/cap/recordings")
            }
            #[cfg(target_os = "windows")]
            {
                dirs::data_local_dir()
                    .unwrap()
                    .join("so.cap.desktop.dev")
                    .join("recordings")
            }
        })
    }

    pub fn get_output_dir(&self) -> Option<PathBuf> {
        self.output_dir.clone()
    }

    pub fn get_transcripts_dir(&self) -> Option<PathBuf> {
        self.transcripts_dir.clone()
    }
}

pub fn config_file_path() -> Result<PathBuf, ConfigError> {
    #[cfg(target_os = "macos")]
    {
        dirs::home_dir()
            .ok_or_else(|| {
                ConfigError::Io(std::io::Error::new(
                    std::io::ErrorKind::NotFound,
                    "home directory not found",
                ))
            })
            .map(|home| {
                home.join("Library")
                    .join("Application Support")
                    .join("so.cap.cli")
                    .join("config.json")
            })
    }

    #[cfg(target_os = "windows")]
    {
        dirs::data_local_dir()
            .ok_or_else(|| {
                ConfigError::Io(std::io::Error::new(
                    std::io::ErrorKind::NotFound,
                    "local app data directory not found",
                ))
            })
            .map(|local_data| local_data.join("so.cap.cli").join("config.json"))
    }

    #[cfg(target_os = "linux")]
    {
        dirs::config_dir()
            .ok_or_else(|| {
                ConfigError::Io(std::io::Error::new(
                    std::io::ErrorKind::NotFound,
                    "config directory not found",
                ))
            })
            .map(|config| config.join("cap").join("config.json"))
    }

    #[cfg(not(any(target_os = "macos", target_os = "windows", target_os = "linux")))]
    {
        Err(ConfigError::Io(std::io::Error::new(
            std::io::ErrorKind::Unsupported,
            "unsupported platform",
        )))
    }
}

#[derive(Debug)]
pub enum ConfigError {
    Io(std::io::Error),
    Json(serde_json::Error),
}

impl std::fmt::Display for ConfigError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ConfigError::Io(e) => write!(f, "IO error: {}", e),
            ConfigError::Json(e) => write!(f, "JSON error: {}", e),
        }
    }
}

impl std::error::Error for ConfigError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            ConfigError::Io(e) => Some(e),
            ConfigError::Json(e) => Some(e),
        }
    }
}

impl From<std::io::Error> for ConfigError {
    fn from(err: std::io::Error) -> Self {
        ConfigError::Io(err)
    }
}

impl From<serde_json::Error> for ConfigError {
    fn from(err: serde_json::Error) -> Self {
        ConfigError::Json(err)
    }
}
