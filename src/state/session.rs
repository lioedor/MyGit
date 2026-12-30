use std::collections::HashMap;
use std::fs;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

fn default_sidebar_width() -> f32 {
    236.0
}
fn default_file_col_width() -> f32 {
    316.0
}
fn default_commits_top_height() -> f32 {
    340.0
}
fn default_commit_files_width() -> f32 {
    280.0
}
fn default_drawer_height() -> f32 {
    180.0
}
fn default_author_col_width() -> f32 {
    140.0
}
fn default_age_col_width() -> f32 {
    136.0
}
fn default_sha_col_width() -> f32 {
    102.0
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct RepoPrefs {
    pub pinned_local: Vec<String>,
    pub pinned_remote: Vec<String>,
    pub default_baseline: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SessionConfig {
    #[serde(default)]
    pub open_tabs: Vec<PathBuf>,
    #[serde(default)]
    pub recent_repos: Vec<PathBuf>,
    #[serde(default)]
    pub active_tab_index: usize,
    #[serde(default)]
    pub diff_split_mode: bool,
    #[serde(default)]
    pub diff_ignore_whitespace: bool,
    #[serde(default)]
    pub diff_full_context: bool,
    #[serde(default)]
    pub light_mode: bool,
    #[serde(default)]
    pub theme_id: Option<String>,
    #[serde(default = "default_sidebar_width")]
    pub sidebar_width: f32,
    #[serde(default = "default_file_col_width")]
    pub file_col_width: f32,
    #[serde(default = "default_commits_top_height")]
    pub commits_top_height: f32,
    #[serde(default = "default_commit_files_width")]
    pub commit_files_width: f32,
    #[serde(default = "default_drawer_height")]
    pub drawer_height: f32,
    #[serde(default = "default_author_col_width")]
    pub author_col_width: f32,
    #[serde(default = "default_age_col_width")]
    pub age_col_width: f32,
    #[serde(default = "default_sha_col_width")]
    pub sha_col_width: f32,
    #[serde(default)]
    pub repo_prefs: HashMap<String, RepoPrefs>,
}

impl Default for SessionConfig {
    fn default() -> Self {
        Self {
            open_tabs: Vec::new(),
            recent_repos: Vec::new(),
            active_tab_index: 0,
            diff_split_mode: false,
            diff_ignore_whitespace: false,
            diff_full_context: false,
            light_mode: false,
            theme_id: None,
            sidebar_width: default_sidebar_width(),
            file_col_width: default_file_col_width(),
            commits_top_height: default_commits_top_height(),
            commit_files_width: default_commit_files_width(),
            drawer_height: default_drawer_height(),
            author_col_width: default_author_col_width(),
            age_col_width: default_age_col_width(),
            sha_col_width: default_sha_col_width(),
            repo_prefs: HashMap::new(),
        }
    }
}

impl SessionConfig {
    pub fn config_path() -> PathBuf {
        #[cfg(target_os = "macos")]
        if let Ok(home) = std::env::var("HOME") {
            return PathBuf::from(home)
                .join("Library")
                .join("Application Support")
                .join("MyGit")
                .join("session.json");
        }

        if let Ok(appdata) = std::env::var("APPDATA") {
            PathBuf::from(appdata).join("MyGit").join("session.json")
        } else if let Ok(home) = std::env::var("USERPROFILE").or_else(|_| std::env::var("HOME")) {
            PathBuf::from(home).join(".mygit").join("session.json")
        } else {
            PathBuf::from("mygit-session.json")
        }
    }

    pub fn load() -> Self {
        let path = Self::config_path();
        fs::read_to_string(&path)
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default()
    }

    pub fn save(&self) {
        let path = Self::config_path();
        if let Some(parent) = path.parent() {
            let _ = fs::create_dir_all(parent);
        }
        if let Ok(json) = serde_json::to_string_pretty(self) {
            let _ = fs::write(path, json);
        }
    }

    pub fn repo_key(path: &std::path::Path) -> String {
        path.to_string_lossy().replace('\\', "/").to_lowercase()
    }

    pub fn record_recent_repo(&mut self, path: PathBuf) {
        let key = Self::repo_key(&path);
        self.recent_repos.retain(|p| Self::repo_key(p) != key);
        self.recent_repos.insert(0, path);
        self.recent_repos.truncate(15);
    }
}
