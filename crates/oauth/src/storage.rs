use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::Mutex,
};

use tracing::{debug, info, warn};

use crate::{Result, config_dir::moltis_config_dir, types::OAuthTokens};

/// Serializes every read-modify-write of a token file in this process: providers of
/// several servers share one file and refresh at the same time.
static WRITES: Mutex<()> = Mutex::new(());

/// File-based token storage at `~/.config/moltis/oauth_tokens.json`.
#[derive(Debug, Clone)]
pub struct TokenStore {
    path: PathBuf,
}

impl TokenStore {
    pub fn new() -> Self {
        let path = moltis_config_dir().join("oauth_tokens.json");
        Self { path }
    }

    /// Create a token store at a specific path (useful for testing).
    pub fn with_path(path: PathBuf) -> Self {
        Self { path }
    }

    pub fn load(&self, provider: &str) -> Option<OAuthTokens> {
        let path = self.path.display().to_string();
        let data = match std::fs::read_to_string(&self.path) {
            Ok(d) => d,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                debug!(path = %path, provider, "token file not found");
                return None;
            },
            Err(e) => {
                warn!(
                    path = %path,
                    provider,
                    error = %e,
                    "token file read failed"
                );
                return None;
            },
        };

        let map: HashMap<String, OAuthTokens> = match serde_json::from_str(&data) {
            Ok(m) => m,
            Err(e) => {
                warn!(
                    path = %path,
                    provider,
                    error = %e,
                    "token file parse failed"
                );
                return None;
            },
        };

        match map.get(provider).cloned() {
            Some(tokens) => {
                debug!(path = %path, provider, "OAuth tokens loaded");
                Some(tokens)
            },
            None => {
                debug!(path = %path, provider, "provider not found in token store");
                None
            },
        }
    }

    pub fn save(&self, provider: &str, tokens: &OAuthTokens) -> Result<()> {
        let path = self.path.display().to_string();
        info!(path = %path, provider, "saving OAuth tokens");

        if let Some(parent) = self.path.parent() {
            std::fs::create_dir_all(parent)?;
        }

        let _writing = WRITES.lock().unwrap_or_else(|e| e.into_inner());
        let mut map = self.read_map()?;
        map.insert(provider.to_string(), tokens.clone());
        write_private(&self.path, &serde_json::to_string_pretty(&map)?)?;

        info!(path = %path, provider, "OAuth tokens saved");
        Ok(())
    }

    pub fn delete(&self, provider: &str) -> Result<()> {
        let path = self.path.display().to_string();
        info!(path = %path, provider, "deleting OAuth tokens");

        let _writing = WRITES.lock().unwrap_or_else(|e| e.into_inner());
        let mut map = self.read_map()?;
        if map.remove(provider).is_none() {
            return Ok(());
        }
        write_private(&self.path, &serde_json::to_string_pretty(&map)?)?;
        Ok(())
    }

    /// The whole file; empty when it does not exist. A file that does not parse is an
    /// error, so a save never drops the other providers' tokens.
    fn read_map(&self) -> Result<HashMap<String, OAuthTokens>> {
        match std::fs::read_to_string(&self.path) {
            Ok(d) => Ok(serde_json::from_str(&d)?),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(HashMap::new()),
            Err(e) => Err(e.into()),
        }
    }

    pub fn list(&self) -> Vec<String> {
        std::fs::read_to_string(&self.path)
            .ok()
            .and_then(|d| serde_json::from_str::<HashMap<String, OAuthTokens>>(&d).ok())
            .map(|m| m.into_keys().collect())
            .unwrap_or_default()
    }
}

/// Writes `data` to a new 0600 file next to `path`, then renames it over `path`, so a
/// reader never sees a partial file.
fn write_private(path: &Path, data: &str) -> std::io::Result<()> {
    use std::io::Write;

    let tmp = path.with_extension(format!("tmp.{}", std::process::id()));
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options.open(&tmp)?;
    file.write_all(data.as_bytes())?;
    file.sync_all()?;
    std::fs::rename(&tmp, path)
}

impl Default for TokenStore {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use {super::*, secrecy::Secret};

    fn tokens(access: &str) -> OAuthTokens {
        OAuthTokens {
            access_token: Secret::new(access.to_owned()),
            refresh_token: None,
            id_token: None,
            account_id: None,
            expires_at: None,
        }
    }

    #[test]
    fn concurrent_saves_keep_every_provider() {
        let dir = std::env::temp_dir().join(format!("moltis-tokens-{}", uuid::Uuid::new_v4()));
        let store = TokenStore::with_path(dir.join("oauth_tokens.json"));
        std::thread::scope(|s| {
            for i in 0..16 {
                let store = store.clone();
                s.spawn(move || {
                    for _ in 0..20 {
                        store
                            .save(&format!("mcp:{i}"), &tokens(&format!("at-{i}")))
                            .unwrap_or_else(|e| panic!("{e}"));
                    }
                });
            }
        });
        let mut names = store.list();
        names.sort();
        assert_eq!(names.len(), 16);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(dir.join("oauth_tokens.json"))
                .map(|m| m.permissions().mode() & 0o777)
                .unwrap_or_default();
            assert_eq!(mode, 0o600);
        }
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn save_refuses_to_overwrite_an_unreadable_file() {
        let dir = std::env::temp_dir().join(format!("moltis-tokens-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap_or_else(|e| panic!("{e}"));
        let path = dir.join("oauth_tokens.json");
        std::fs::write(&path, "{not json").unwrap_or_else(|e| panic!("{e}"));
        let store = TokenStore::with_path(path.clone());
        assert!(store.save("mcp:a", &tokens("a")).is_err());
        assert_eq!(
            std::fs::read_to_string(&path).unwrap_or_default(),
            "{not json"
        );
        let _ = std::fs::remove_dir_all(dir);
    }
}
