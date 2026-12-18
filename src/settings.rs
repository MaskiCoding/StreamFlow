use std::fmt;
use std::fs;
use std::path::{Path, PathBuf};

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

use crate::twitch::Channel;

pub const MAX_FAVORITES: usize = 4;
pub const MAX_FAVORITE_NAME_LEN: usize = 32;
pub const QUALITIES: [&str; 7] = ["best", "1080p", "720p", "480p", "360p", "160p", "worst"];
const APP_DIR_NAME: &str = "StreamFlow-Tauri";
const SETTINGS_FILE: &str = "settings.json";

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
pub enum StreamStatus {
    Online,
    Offline,
    #[default]
    Unknown,
}

impl StreamStatus {
    pub const fn label(self) -> &'static str {
        match self {
            Self::Online => "Online",
            Self::Offline => "Offline",
            Self::Unknown => "Unknown",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SavedStream {
    pub name: String,
    pub url: String,
    #[serde(default)]
    pub status: StreamStatus,
    #[serde(default)]
    pub last_checked: Option<DateTime<Utc>>,
}

impl SavedStream {
    pub fn channel(&self) -> Option<Channel> {
        Channel::parse(&self.url)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Settings {
    pub default_quality: String,
    pub quick_streams: Vec<SavedStream>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            default_quality: QUALITIES[0].to_owned(),
            quick_streams: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AddFavoriteError {
    EmptyName,
    NameTooLong,
    InvalidChannel,
    Duplicate,
    LimitReached,
}

impl fmt::Display for AddFavoriteError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::EmptyName => f.write_str("Enter a display name for the stream."),
            Self::NameTooLong => {
                write!(
                    f,
                    "Display name must be {MAX_FAVORITE_NAME_LEN} characters or fewer."
                )
            }
            Self::InvalidChannel => f.write_str("Enter a valid Twitch username or channel URL."),
            Self::Duplicate => f.write_str("That channel is already saved in your favorites."),
            Self::LimitReached => {
                write!(f, "Favorites are full ({MAX_FAVORITES} streams maximum).")
            }
        }
    }
}

impl Settings {
    pub fn default_path() -> Result<PathBuf, String> {
        let base =
            dirs::data_dir().ok_or_else(|| "Could not locate app data directory".to_owned())?;
        Ok(base.join(APP_DIR_NAME).join(SETTINGS_FILE))
    }

    pub fn load() -> Result<Self, String> {
        let path = Self::default_path()?;
        Self::load_from_path(&path)
    }

    pub fn load_from_path(path: &Path) -> Result<Self, String> {
        match fs::read_to_string(path) {
            Ok(contents) => serde_json::from_str(&contents).map_err(|err| {
                log::warn!("failed to parse settings at {}: {err}", path.display());
                format!("Failed to parse settings: {err}")
            }),
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(Self::default()),
            Err(err) => {
                log::warn!("failed to read settings at {}: {err}", path.display());
                Err(format!("Failed to read settings: {err}"))
            }
        }
    }

    pub fn save(&self) -> Result<(), String> {
        let path = Self::default_path()?;
        self.save_to_path(&path)
    }

    pub fn save_to_path(&self, path: &Path) -> Result<(), String> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).map_err(|err| {
                log::warn!("failed to create settings dir {}: {err}", parent.display());
                format!("Failed to create settings directory: {err}")
            })?;
        }

        let content = serde_json::to_string_pretty(self).map_err(|err| {
            log::warn!("failed to serialize settings: {err}");
            format!("Failed to serialize settings: {err}")
        })?;

        let temp = path.with_extension("json.tmp");
        fs::write(&temp, content).map_err(|err| {
            log::warn!("failed to write temp settings {}: {err}", temp.display());
            format!("Failed to write settings: {err}")
        })?;

        fs::rename(&temp, path).map_err(|err| {
            log::warn!(
                "failed to replace settings {} from {}: {err}",
                path.display(),
                temp.display()
            );
            format!("Failed to save settings: {err}")
        })
    }

    pub fn effective_quality(&self) -> &str {
        if QUALITIES.contains(&self.default_quality.as_str()) {
            &self.default_quality
        } else {
            QUALITIES[0]
        }
    }

    pub fn set_default_quality(&mut self, quality: &str) -> bool {
        if QUALITIES.contains(&quality) {
            quality.clone_into(&mut self.default_quality);
            true
        } else {
            false
        }
    }

    pub fn add_favorite(
        &mut self,
        name: &str,
        input: &str,
    ) -> Result<SavedStream, AddFavoriteError> {
        let trimmed_name = name.trim();
        if trimmed_name.is_empty() {
            return Err(AddFavoriteError::EmptyName);
        }
        if trimmed_name.chars().count() > MAX_FAVORITE_NAME_LEN {
            return Err(AddFavoriteError::NameTooLong);
        }

        let channel = Channel::parse(input).ok_or(AddFavoriteError::InvalidChannel)?;

        if self
            .quick_streams
            .iter()
            .filter_map(SavedStream::channel)
            .any(|existing| existing == channel)
        {
            return Err(AddFavoriteError::Duplicate);
        }

        if self.quick_streams.len() >= MAX_FAVORITES {
            return Err(AddFavoriteError::LimitReached);
        }

        let saved = SavedStream {
            name: trimmed_name.to_owned(),
            url: channel.url(),
            status: StreamStatus::Unknown,
            last_checked: None,
        };
        self.quick_streams.push(saved.clone());
        Ok(saved)
    }

    pub fn remove_favorite(&mut self, index: usize) -> Option<SavedStream> {
        if index < self.quick_streams.len() {
            Some(self.quick_streams.remove(index))
        } else {
            None
        }
    }

    pub fn is_offline(&self, channel: &Channel) -> bool {
        self.quick_streams.iter().any(|stream| {
            stream.status == StreamStatus::Offline && stream.channel().as_ref() == Some(channel)
        })
    }

    pub fn favorite_channels(&self) -> Vec<Channel> {
        self.quick_streams
            .iter()
            .filter_map(SavedStream::channel)
            .collect()
    }

    pub fn apply_statuses(
        &mut self,
        updates: &[(Channel, StreamStatus)],
        checked_at: DateTime<Utc>,
    ) {
        for stream in &mut self.quick_streams {
            if let Some(channel) = stream.channel()
                && let Some((_, status)) = updates.iter().find(|(c, _)| *c == channel)
            {
                stream.status = *status;
                stream.last_checked = Some(checked_at);
            }
        }
    }

    pub fn mark_all_unknown(&mut self, checked_at: DateTime<Utc>) {
        for stream in &mut self.quick_streams {
            stream.status = StreamStatus::Unknown;
            stream.last_checked = Some(checked_at);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn loads_legacy_settings_json_unchanged() -> Result<(), String> {
        let legacy = r#"{
            "default_quality": "720p",
            "quick_streams": [
                {
                    "name": "Shroud",
                    "url": "https://www.twitch.tv/shroud",
                    "status": "Online",
                    "last_checked": "2025-02-14T18:30:00Z"
                },
                {
                    "name": "Summit",
                    "url": "https://www.twitch.tv/summit1g",
                    "status": "Offline",
                    "last_checked": "2025-02-14T18:29:59.123456Z"
                },
                {
                    "name": "XQC",
                    "url": "https://www.twitch.tv/xqc",
                    "status": "Unknown",
                    "last_checked": null
                }
            ]
        }"#;

        let parsed: Settings = serde_json::from_str(legacy).map_err(|err| err.to_string())?;
        assert_eq!(parsed.default_quality, "720p");
        assert_eq!(parsed.quick_streams.len(), 3);
        assert_eq!(parsed.quick_streams[0].status, StreamStatus::Online);
        assert!(parsed.quick_streams[0].last_checked.is_some());
        assert_eq!(parsed.quick_streams[1].status, StreamStatus::Offline);
        assert!(parsed.quick_streams[1].last_checked.is_some());
        assert_eq!(parsed.quick_streams[2].status, StreamStatus::Unknown);
        assert!(parsed.quick_streams[2].last_checked.is_none());
        Ok(())
    }

    #[test]
    fn refuses_duplicates_across_url_forms_and_case() {
        let mut settings = Settings::default();
        assert!(settings.add_favorite("Shroud", "shroud").is_ok());
        assert_eq!(
            settings.add_favorite("Shroud Again", "HTTPS://TWITCH.TV/SHROUD/"),
            Err(AddFavoriteError::Duplicate)
        );
        assert_eq!(settings.quick_streams.len(), 1);
    }

    #[test]
    fn caps_favorites_at_four_without_dropping_slot_zero() {
        let mut settings = Settings::default();
        for index in 0..MAX_FAVORITES {
            assert!(
                settings
                    .add_favorite(&format!("Stream {index}"), &format!("chan{index}"))
                    .is_ok()
            );
        }

        assert_eq!(
            settings.add_favorite("Fifth", "chan4"),
            Err(AddFavoriteError::LimitReached)
        );
        assert_eq!(settings.quick_streams.len(), MAX_FAVORITES);
        assert_eq!(settings.quick_streams[0].name, "Stream 0");
        assert_eq!(settings.quick_streams[3].name, "Stream 3");
    }

    #[test]
    fn rejects_empty_name_overlong_name_and_invalid_channel() {
        let mut settings = Settings::default();
        assert_eq!(
            settings.add_favorite("   ", "shroud"),
            Err(AddFavoriteError::EmptyName)
        );
        let too_long = "a".repeat(MAX_FAVORITE_NAME_LEN + 1);
        assert_eq!(
            settings.add_favorite(&too_long, "shroud"),
            Err(AddFavoriteError::NameTooLong)
        );
        let at_limit = "a".repeat(MAX_FAVORITE_NAME_LEN);
        assert!(settings.add_favorite(&at_limit, "shroud").is_ok());
        assert_eq!(
            settings.add_favorite("Bad", "not-a-valid-channel"),
            Err(AddFavoriteError::InvalidChannel)
        );
    }

    #[test]
    fn round_trips_atomic_save_and_load() -> Result<(), String> {
        let dir =
            std::env::temp_dir().join(format!("streamflow-settings-test-{}", std::process::id()));
        let path = dir.join("settings.json");
        let mut settings = Settings::default();
        settings.set_default_quality("1080p");
        let _ = settings
            .add_favorite("Monstercat", "monstercat")
            .map_err(|err| err.to_string())?;
        let now = Utc::now();
        let channel = Channel::parse("monstercat").ok_or("parse monstercat")?;
        settings.apply_statuses(&[(channel, StreamStatus::Online)], now);
        settings.save_to_path(&path)?;

        let loaded = Settings::load_from_path(&path)?;
        assert_eq!(loaded, settings);
        Ok(())
    }
}
