use serde::Deserialize;
use std::error::Error;
use std::path::{Path, PathBuf};

/// Settings from `~/.config/anki-teacher/config.toml` (claude_teacher.md §2.2).
/// Keys this phase doesn't use, such as `feedback_deck`, are ignored.
///
/// It holds the web app token, so it deliberately doesn't implement `Debug`.
#[derive(Deserialize)]
pub struct Config {
    #[serde(default)]
    pub webapp_url: String,
    #[serde(default)]
    pub token: String,
    pub deck: String,
    #[serde(default = "default_max_items")]
    pub max_items: usize,
    #[serde(default = "default_sync_before")]
    pub sync_before: bool,
    /// Anki meanings are long explanations; each is cut to this many characters
    /// so the Doc stays small enough for Claude to read. 0 keeps them whole.
    #[serde(default = "default_meaning_max_chars")]
    pub meaning_max_chars: usize,
}

fn default_max_items() -> usize {
    150
}

fn default_sync_before() -> bool {
    true
}

fn default_meaning_max_chars() -> usize {
    120
}

impl Config {
    pub fn load(path: &Path) -> Result<Self, Box<dyn Error>> {
        let text = std::fs::read_to_string(path)
            .map_err(|e| format!("cannot read config {}: {e}", path.display()))?;
        warn_if_readable_by_others(path);
        toml::from_str(&text).map_err(|e| format!("invalid config {}: {e}", path.display()).into())
    }

    /// Checks the settings needed to call the web app (not needed for --dry-run).
    pub fn check_webapp(&self) -> Result<(), Box<dyn Error>> {
        if self.token.trim().is_empty() {
            return Err("config: `token` is empty".into());
        }
        if self.webapp_url.trim().is_empty() {
            return Err("config: `webapp_url` is empty; set it to the web app's /exec URL".into());
        }
        if self.webapp_url.trim_end_matches('/').ends_with("/dev") {
            return Err("config: `webapp_url` is the /dev URL, which needs a Google login; use the /exec URL".into());
        }
        Ok(())
    }
}

pub fn default_path() -> Result<PathBuf, Box<dyn Error>> {
    Ok(xdg_dir("XDG_CONFIG_HOME", ".config")?.join("anki-teacher/config.toml"))
}

/// `$var` if set to an absolute path, else `$HOME/<fallback>`, per the XDG base directory spec.
pub fn xdg_dir(var: &str, fallback: &str) -> Result<PathBuf, Box<dyn Error>> {
    if let Some(dir) = std::env::var_os(var).map(PathBuf::from)
        && dir.is_absolute()
    {
        return Ok(dir);
    }
    let home = std::env::var_os("HOME").ok_or("HOME is not set")?;
    Ok(PathBuf::from(home).join(fallback))
}

#[cfg(unix)]
fn warn_if_readable_by_others(path: &Path) {
    use std::os::unix::fs::PermissionsExt;
    if let Ok(meta) = std::fs::metadata(path)
        && meta.permissions().mode() & 0o077 != 0
    {
        eprintln!(
            "warning: {} holds the web app token but other users can read it; run `chmod 600` on it",
            path.display()
        );
    }
}

#[cfg(not(unix))]
fn warn_if_readable_by_others(_path: &Path) {}
