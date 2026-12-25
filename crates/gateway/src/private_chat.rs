//! Turns a chat private when a tool marked `penates/private` is called in it, and ends it
//! after 30 minutes without a message.

use std::{sync::Arc, time::Duration};

use {
    async_trait::async_trait,
    moltis_mcp_agent_bridge::McpPrivateGate,
    moltis_service_traits::SessionService,
    moltis_sessions::{
        metadata::SqliteSessionMetadata, state_store::SessionStateStore, store::SessionStore,
    },
    tracing::{info, warn},
};

const IDLE: Duration = Duration::from_secs(30 * 60);
const MIN_WAIT: Duration = Duration::from_secs(60);

pub struct PrivateChatGate {
    store: Arc<SessionStore>,
    metadata: Arc<SqliteSessionMetadata>,
    sessions: Arc<dyn SessionService>,
    idle: Duration,
    min_wait: Duration,
}

impl PrivateChatGate {
    pub fn new(
        store: Arc<SessionStore>,
        metadata: Arc<SqliteSessionMetadata>,
        sessions: Arc<dyn SessionService>,
    ) -> Self {
        Self {
            store,
            metadata,
            sessions,
            idle: IDLE,
            min_wait: MIN_WAIT,
        }
    }
}

#[async_trait]
impl McpPrivateGate for PrivateChatGate {
    async fn make_private(&self, session_key: &str) -> anyhow::Result<()> {
        // Scheduled and webhook runs keep their output elsewhere.
        anyhow::ensure!(
            session_key == "main" || session_key.starts_with("session:"),
            "private data can only be read in a chat opened by its owner"
        );
        let bound = self.metadata.get(session_key).await;
        anyhow::ensure!(
            bound.is_none_or(|entry| entry.channel_binding.is_none()),
            "private data cannot be read in a chat linked to a channel"
        );
        let mark = self.metadata.make_private(session_key);
        let moved = self.store.make_private(session_key, mark).await;
        // The chat may be private even when its files could not be deleted.
        if self.store.claim_idle_watch(session_key).await {
            self.metadata.announce(session_key);
            info!(session = %session_key, "chat is now private");
            tokio::spawn(end_when_idle(
                Arc::clone(&self.store),
                Arc::clone(&self.sessions),
                session_key.to_owned(),
                self.idle,
                self.min_wait,
            ));
        }
        moved?;
        self.metadata.flush_log().await?;
        Ok(())
    }
}

/// Deletes the chat once `idle` passed without a write to it.
async fn end_when_idle(
    store: Arc<SessionStore>,
    sessions: Arc<dyn SessionService>,
    key: String,
    idle: Duration,
    min_wait: Duration,
) {
    while let Some(last_write) = store.private_last_write(&key).await {
        let left = idle.saturating_sub(last_write.elapsed());
        if left.is_zero() {
            // First, so that the content goes even if the deletion fails.
            store.close_private(&key).await;
            match sessions.delete(serde_json::json!({ "key": key })).await {
                Ok(_) => info!(session = %key, "idle private chat deleted"),
                Err(error) => warn!(session = %key, %error, "idle private chat not deleted"),
            }
            return;
        }
        tokio::time::sleep(left.max(min_wait)).await;
    }
}

/// Drops the rows of private chats that ended with the last process.
pub async fn forget_previous(
    store: &SessionStore,
    metadata: &SqliteSessionMetadata,
    state: &SessionStateStore,
) {
    let keys = match metadata.private_keys().await {
        Ok(keys) => keys,
        Err(error) => {
            warn!(%error, "private chats of the last run not found");
            return;
        },
    };
    for key in &keys {
        // The row stays when its files do, for the next start to try again.
        if let Err(error) = store.erase_files(key).await {
            warn!(session = %key, %error, "files of a private chat not deleted");
            continue;
        }
        if let Err(error) = state.delete_session(key).await {
            warn!(session = %key, %error, "state of a private chat not deleted");
        }
        metadata.remove(key).await;
    }
    if !keys.is_empty()
        && let Err(error) = metadata.flush_log().await
    {
        warn!(%error, "database log not emptied");
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use {
        super::*, crate::session::LiveSessionService, moltis_common::private_chat, serde_json::json,
    };

    struct Setup {
        dir: tempfile::TempDir,
        pool: sqlx::SqlitePool,
        store: Arc<SessionStore>,
        metadata: Arc<SqliteSessionMetadata>,
        state: SessionStateStore,
        sessions: Arc<dyn SessionService>,
        gate: PrivateChatGate,
    }

    async fn setup() -> Setup {
        let dir = tempfile::tempdir().unwrap();
        let options = sqlx::sqlite::SqliteConnectOptions::new()
            .filename(dir.path().join("moltis.db"))
            .create_if_missing(true)
            .journal_mode(sqlx::sqlite::SqliteJournalMode::Wal)
            .pragma("secure_delete", "ON");
        let pool = sqlx::SqlitePool::connect_with(options).await.unwrap();
        moltis_projects::run_migrations(&pool).await.unwrap();
        moltis_sessions::run_migrations(&pool).await.unwrap();
        let store = Arc::new(SessionStore::new(dir.path().join("sessions")));
        let metadata = Arc::new(SqliteSessionMetadata::new(pool.clone()));
        let sessions: Arc<dyn SessionService> = Arc::new(LiveSessionService::new(
            Arc::clone(&store),
            Arc::clone(&metadata),
        ));
        let gate = PrivateChatGate::new(
            Arc::clone(&store),
            Arc::clone(&metadata),
            Arc::clone(&sessions),
        );
        let state = SessionStateStore::new(pool.clone());
        state
            .set("session:told", "__emergency", "alarm", "{}")
            .await
            .unwrap();
        Setup {
            dir,
            state,
            pool,
            store,
            metadata,
            sessions,
            gate,
        }
    }

    impl Setup {
        async fn chat(&self, key: &str) {
            let label = Some("marker title".to_owned());
            self.metadata.upsert(key, label).await.unwrap();
            self.metadata.set_preview(key, Some("marker preview")).await;
            let message = json!({"role": "user", "content": "marker question"});
            self.store.append(key, &message).await.unwrap();
        }

        /// Files, database and log included, that hold the marker.
        fn leaks(&self) -> Vec<std::path::PathBuf> {
            let mut found = Vec::new();
            let mut dirs = vec![self.dir.path().to_owned()];
            while let Some(dir) = dirs.pop() {
                for path in std::fs::read_dir(dir).unwrap().map(|e| e.unwrap().path()) {
                    if path.is_dir() {
                        dirs.push(path);
                    } else if std::fs::read(&path)
                        .unwrap()
                        .windows(6)
                        .any(|bytes| bytes == b"marker")
                    {
                        found.push(path);
                    }
                }
            }
            found
        }
    }

    #[tokio::test]
    async fn a_chat_made_private_leaves_nothing_and_is_not_copied() {
        let s = setup().await;
        let key = "session:gate-private";
        s.chat(key).await;
        assert!(!s.leaks().is_empty());

        s.gate.make_private(key).await.unwrap();
        assert_eq!(s.leaks(), Vec::<std::path::PathBuf>::new());
        assert_eq!(s.store.read(key).await.unwrap().len(), 1);

        let told = json!({"role": "assistant", "content": "Call 15 or 112 right now. Stay on the line: they will tell you what to do. If it is not an emergency, tell me and I will answer you."});
        moltis_chat::copy_emergency(Some(&s.state), "session:told", key, &[told]).await;
        assert!(moltis_chat::had_emergency(None, key, &[]).await);

        assert!(s.sessions.fork(json!({"key": key})).await.is_err());
        assert!(s.sessions.share_create(json!({"key": key})).await.is_err());
        let rename = json!({"key": key, "label": "marker"});
        assert!(s.sessions.patch(rename).await.is_err());
        // Both rebuild the preview of an ordinary chat.
        s.metadata.touch(key, 1).await;
        let list = s.sessions.list().await.unwrap();
        assert_eq!(list[0]["private"], true);
        assert!(list[0]["preview"].is_null());
        s.sessions.resolve(json!({"key": key})).await.unwrap();
        assert_eq!(s.leaks(), Vec::<std::path::PathBuf>::new());

        s.sessions.delete(json!({"key": key})).await.unwrap();
        assert!(!moltis_chat::had_emergency(None, key, &[]).await);
        assert!(s.metadata.get(key).await.is_none());
        assert!(s.store.read(key).await.unwrap().is_empty());
        assert_eq!(s.leaks(), Vec::<std::path::PathBuf>::new());
    }

    #[tokio::test]
    async fn scheduled_and_channel_chats_get_no_private_data() {
        let s = setup().await;
        assert!(s.gate.make_private("cron:daily").await.is_err());
        let key = "session:gate-bound";
        s.chat(key).await;
        s.metadata
            .set_channel_binding(key, Some("{}".to_owned()))
            .await;
        assert!(s.gate.make_private(key).await.is_err());
        assert!(!private_chat::is_private(key));
    }

    #[tokio::test]
    async fn an_idle_private_chat_ends() {
        let s = setup().await;
        let key = "session:gate-idle";
        s.chat(key).await;
        s.gate.make_private(key).await.unwrap();
        end_when_idle(
            Arc::clone(&s.store),
            Arc::clone(&s.sessions),
            key.to_owned(),
            Duration::from_millis(50),
            Duration::from_millis(10),
        )
        .await;
        assert!(private_chat::is_closed(key));
        assert!(s.metadata.get(key).await.is_none());
    }

    #[cfg(unix)]
    fn set_mode(path: &std::path::Path, mode: u32) {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode)).unwrap();
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn a_chat_whose_files_stay_still_ends_when_idle() {
        let mut s = setup().await;
        s.gate.idle = Duration::from_millis(300);
        s.gate.min_wait = Duration::from_millis(10);
        let key = "session:gate-undeleted";
        s.chat(key).await;
        let file = s.store.history_path_for(key);
        let dir = file.parent().unwrap();
        set_mode(dir, 0o500);
        assert!(s.gate.make_private(key).await.is_err());
        set_mode(dir, 0o700);
        assert!(private_chat::is_private(key));
        assert_eq!(s.metadata.private_keys().await.unwrap(), [key]);

        s.gate.make_private(key).await.unwrap();
        assert!(!file.exists());
        tokio::time::timeout(Duration::from_secs(10), async {
            while s.metadata.get(key).await.is_some() {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .unwrap();
        assert!(private_chat::is_closed(key));
        assert_eq!(s.leaks(), Vec::<std::path::PathBuf>::new());
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn a_chat_that_cannot_be_read_stays_ordinary() {
        let s = setup().await;
        let state = SessionStateStore::new(s.pool.clone());
        for (key, media) in [
            ("session:gate-history", false),
            ("session:gate-media", true),
        ] {
            s.chat(key).await;
            s.store.save_media(key, "a.txt", b"marker").await.unwrap();
            let file = if media {
                s.store.media_path_for(key, "a.txt").unwrap()
            } else {
                s.store.history_path_for(key)
            };
            set_mode(&file, 0o000);
            assert!(s.gate.make_private(key).await.is_err());
            set_mode(&file, 0o600);

            assert!(!private_chat::is_private(key));
            let row = s.metadata.get(key).await.unwrap();
            assert!(s.metadata.private_keys().await.unwrap().is_empty());
            assert_eq!(row.label.as_deref(), Some("marker title"));
            let message = json!({"role": "user", "content": "next"});
            s.store.append(key, &message).await.unwrap();
            forget_previous(&s.store, &s.metadata, &state).await;
            assert_eq!(s.store.read(key).await.unwrap().len(), 2);
        }
    }

    #[tokio::test]
    async fn a_chat_whose_row_cannot_be_marked_stays_ordinary() {
        let s = setup().await;
        let key = "session:gate-row";
        s.chat(key).await;
        s.pool.close().await;
        assert!(s.gate.make_private(key).await.is_err());
        assert!(!private_chat::is_private(key));
        assert!(s.store.history_path_for(key).exists());
    }

    #[tokio::test]
    async fn a_restart_forgets_private_chats_only() {
        let s = setup().await;
        s.chat("session:gate-kept").await;
        // As after a crash between the row and the files.
        s.chat("session:gate-old").await;
        s.metadata.make_private("session:gate-old").await.unwrap();
        let state = SessionStateStore::new(s.pool.clone());
        forget_previous(&s.store, &s.metadata, &state).await;
        let keys: Vec<_> = s.metadata.list().await.into_iter().map(|e| e.key).collect();
        assert_eq!(keys, ["session:gate-kept"]);
        assert!(s.store.read("session:gate-old").await.unwrap().is_empty());
        assert_eq!(s.store.read("session:gate-kept").await.unwrap().len(), 1);
    }
}
