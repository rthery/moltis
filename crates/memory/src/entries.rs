//! Explicit memories: the paragraph blocks of a memory file, with when and in
//! which chat each one was saved (kept in a hidden sidecar next to the file).

use std::{
    path::{Path, PathBuf},
    sync::LazyLock,
};

use {
    serde::{Deserialize, Serialize},
    sha2::{Digest, Sha256},
    thiserror::Error,
    tokio::sync::Mutex,
};

/// Largest text `restore` accepts, matching the agent memory writer.
pub const MAX_ENTRY_BYTES: usize = 50 * 1024;

static WRITE_LOCK: LazyLock<Mutex<()>> = LazyLock::new(|| Mutex::new(()));

#[derive(Debug, Error)]
pub enum EntriesError {
    #[error(transparent)]
    Io(#[from] std::io::Error),

    #[error(transparent)]
    Json(#[from] serde_json::Error),

    #[error("memory not found: {0}")]
    NotFound(String),

    #[error("memory text is empty")]
    Empty,

    #[error("memory text exceeds {MAX_ENTRY_BYTES} bytes ({0} bytes provided)")]
    TooLarge(usize),
}

pub type Result<T> = std::result::Result<T, EntriesError>;

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct MemoryEntry {
    pub id: String,
    pub text: String,
    /// Milliseconds since the Unix epoch, when recorded.
    pub created_at: Option<i64>,
    pub session_key: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct DeletedEntry {
    pub entry: MemoryEntry,
    /// Block position the entry had, for `restore`.
    pub index: usize,
}

#[derive(Clone, Debug, Default, Deserialize)]
pub struct RestoreEntry {
    pub text: String,
    pub index: Option<usize>,
    pub created_at: Option<i64>,
    pub session_key: Option<String>,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
struct Sidecar {
    entries: Vec<SidecarEntry>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
struct SidecarEntry {
    text: String,
    created_at: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    session_key: Option<String>,
}

#[derive(Clone, Copy, Debug)]
struct Block {
    start: usize,
    end: usize,
}

/// Non-blank line runs of `content`, as byte ranges without the trailing newline.
fn blocks(content: &str) -> Vec<Block> {
    let mut out = Vec::new();
    let mut current: Option<Block> = None;
    let mut offset = 0;
    for line in content.split_inclusive('\n') {
        let body = line.trim_end_matches(['\n', '\r']);
        let line_end = offset + body.len();
        if body.trim().is_empty() {
            if let Some(block) = current.take() {
                out.push(block);
            }
        } else {
            match current.as_mut() {
                Some(block) => block.end = line_end,
                None => {
                    current = Some(Block {
                        start: offset,
                        end: line_end,
                    })
                },
            }
        }
        offset += line.len();
    }
    out.extend(current);
    out
}

fn text_hash(text: &str) -> String {
    let digest = Sha256::digest(text.as_bytes());
    digest[..8].iter().map(|b| format!("{b:02x}")).collect()
}

/// Ids are the text hash, suffixed with the occurrence number for repeats.
fn entry_ids<'a>(texts: impl Iterator<Item = &'a str>) -> Vec<String> {
    let mut seen: Vec<(String, usize)> = Vec::new();
    texts
        .map(|text| {
            let hash = text_hash(text);
            match seen.iter_mut().find(|(h, _)| *h == hash) {
                Some((_, count)) => {
                    *count += 1;
                    format!("{hash}-{count}")
                },
                None => {
                    seen.push((hash.clone(), 0));
                    hash
                },
            }
        })
        .collect()
}

fn sidecar_path(memory_path: &Path) -> PathBuf {
    let name = memory_path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    memory_path.with_file_name(format!(".{name}.entries.json"))
}

async fn read_or_empty(path: &Path) -> Result<String> {
    match tokio::fs::read_to_string(path).await {
        Ok(content) => Ok(content),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(String::new()),
        Err(error) => Err(error.into()),
    }
}

async fn read_sidecar(memory_path: &Path) -> Result<Sidecar> {
    let raw = read_or_empty(&sidecar_path(memory_path)).await?;
    if raw.trim().is_empty() {
        return Ok(Sidecar::default());
    }
    Ok(serde_json::from_str(&raw)?)
}

async fn write_sidecar(memory_path: &Path, sidecar: &Sidecar) -> Result<()> {
    let raw = serde_json::to_string_pretty(sidecar)?;
    tokio::fs::write(sidecar_path(memory_path), raw).await?;
    Ok(())
}

fn build_entries(content: &str, sidecar: &Sidecar) -> Vec<MemoryEntry> {
    let spans = blocks(content);
    let ids = entry_ids(spans.iter().map(|b| &content[b.start..b.end]));
    spans
        .iter()
        .zip(ids)
        .map(|(block, id)| {
            let text = &content[block.start..block.end];
            let meta = sidecar.entries.iter().find(|e| e.text == text);
            MemoryEntry {
                id,
                text: text.to_string(),
                created_at: meta.map(|m| m.created_at),
                session_key: meta.and_then(|m| m.session_key.clone()),
            }
        })
        .collect()
}

/// Drop sidecar records whose text is no longer a block of `content`.
fn prune(sidecar: &mut Sidecar, content: &str) {
    let spans = blocks(content);
    sidecar
        .entries
        .retain(|e| spans.iter().any(|b| content[b.start..b.end] == e.text));
}

fn upsert(sidecar: &mut Sidecar, text: &str, created_at: i64, session_key: Option<&str>) {
    let session_key = session_key.map(str::to_string);
    match sidecar.entries.iter_mut().find(|e| e.text == text) {
        Some(existing) => {
            existing.created_at = created_at;
            existing.session_key = session_key;
        },
        None => sidecar.entries.push(SidecarEntry {
            text: text.to_string(),
            created_at,
            session_key,
        }),
    }
}

/// Lists the entries of `memory_path` in file order; a missing file has none.
pub async fn list(memory_path: &Path) -> Result<Vec<MemoryEntry>> {
    let content = read_or_empty(memory_path).await?;
    let sidecar = read_sidecar(memory_path).await?;
    Ok(build_entries(&content, &sidecar))
}

/// Records when and where each block of freshly saved `content` came from.
pub async fn record_saved(
    memory_path: &Path,
    content: &str,
    session_key: Option<&str>,
    now_ms: i64,
) -> Result<()> {
    let _guard = WRITE_LOCK.lock().await;
    let file = read_or_empty(memory_path).await?;
    let mut sidecar = read_sidecar(memory_path).await?;
    for block in blocks(content) {
        upsert(
            &mut sidecar,
            &content[block.start..block.end],
            now_ms,
            session_key,
        );
    }
    prune(&mut sidecar, &file);
    write_sidecar(memory_path, &sidecar).await
}

/// Removes the entry `id` from the file and returns it with its position.
pub async fn delete(memory_path: &Path, id: &str) -> Result<DeletedEntry> {
    let _guard = WRITE_LOCK.lock().await;
    let content = read_or_empty(memory_path).await?;
    let mut sidecar = read_sidecar(memory_path).await?;
    let entries = build_entries(&content, &sidecar);
    let Some(index) = entries.iter().position(|e| e.id == id) else {
        return Err(EntriesError::NotFound(id.to_string()));
    };
    let spans = blocks(&content);
    let block = spans[index];
    // Take the separator after the block, or before it when it is the last one.
    let range = match (spans.get(index + 1), index.checked_sub(1).map(|i| spans[i])) {
        (Some(next), _) => block.start..next.start,
        (None, Some(prev)) => prev.end..block.end,
        (None, None) => block.start..block.end,
    };
    let mut updated = String::with_capacity(content.len());
    updated.push_str(&content[..range.start]);
    updated.push_str(&content[range.end..]);
    if updated.trim().is_empty() {
        updated.clear();
    }
    tokio::fs::write(memory_path, &updated).await?;
    prune(&mut sidecar, &updated);
    write_sidecar(memory_path, &sidecar).await?;
    let entry = entries
        .into_iter()
        .nth(index)
        .ok_or_else(|| EntriesError::NotFound(id.to_string()))?;
    Ok(DeletedEntry { entry, index })
}

/// Puts a deleted entry back at its position (or at the end) with its metadata.
pub async fn restore(memory_path: &Path, restore: &RestoreEntry) -> Result<MemoryEntry> {
    let text = restore.text.trim();
    if text.is_empty() {
        return Err(EntriesError::Empty);
    }
    if text.len() > MAX_ENTRY_BYTES {
        return Err(EntriesError::TooLarge(text.len()));
    }
    let _guard = WRITE_LOCK.lock().await;
    let content = read_or_empty(memory_path).await?;
    let mut sidecar = read_sidecar(memory_path).await?;
    let spans = blocks(&content);
    let insert_at = restore.index.and_then(|i| spans.get(i)).map(|b| b.start);
    let mut updated = String::with_capacity(content.len() + text.len() + 2);
    match insert_at {
        Some(at) => {
            updated.push_str(&content[..at]);
            updated.push_str(text);
            updated.push_str("\n\n");
            updated.push_str(&content[at..]);
        },
        None if content.trim().is_empty() => updated.push_str(text),
        None => {
            // Keep the file's trailing whitespace after the appended entry.
            let base = content.trim_end();
            updated.push_str(base);
            updated.push_str("\n\n");
            updated.push_str(text);
            updated.push_str(&content[base.len()..]);
        },
    }
    let text_start = match (insert_at, content.trim_end().len()) {
        (Some(at), _) => at,
        (None, 0) => 0,
        (None, base) => base + 2,
    };
    if let Some(parent) = memory_path.parent() {
        tokio::fs::create_dir_all(parent).await?;
    }
    tokio::fs::write(memory_path, &updated).await?;
    if let Some(created_at) = restore.created_at {
        for block in blocks(text) {
            upsert(
                &mut sidecar,
                &text[block.start..block.end],
                created_at,
                restore.session_key.as_deref(),
            );
        }
    }
    prune(&mut sidecar, &updated);
    write_sidecar(memory_path, &sidecar).await?;
    let position = blocks(&updated).iter().position(|b| b.start == text_start);
    position
        .and_then(|i| build_entries(&updated, &sidecar).into_iter().nth(i))
        .ok_or_else(|| EntriesError::NotFound(text_hash(text)))
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;

    fn memory_file(dir: &tempfile::TempDir, content: &str) -> PathBuf {
        let path = dir.path().join("MEMORY.md");
        std::fs::write(&path, content).unwrap();
        path
    }

    #[tokio::test]
    async fn list_splits_blocks_and_reads_metadata() {
        let dir = tempfile::tempdir().unwrap();
        let path = memory_file(
            &dir,
            "Likes tea\n\nDog is called Rex\nand is old\n\n\nLives in Lyon\n",
        );
        record_saved(
            &path,
            "Dog is called Rex\nand is old",
            Some("session:a"),
            42,
        )
        .await
        .unwrap();

        let entries = list(&path).await.unwrap();
        let texts: Vec<_> = entries.iter().map(|e| e.text.as_str()).collect();
        assert_eq!(texts, [
            "Likes tea",
            "Dog is called Rex\nand is old",
            "Lives in Lyon"
        ]);
        assert_eq!(entries[0].created_at, None);
        assert_eq!(entries[1].created_at, Some(42));
        assert_eq!(entries[1].session_key.as_deref(), Some("session:a"));
    }

    #[tokio::test]
    async fn list_of_missing_file_is_empty() {
        let dir = tempfile::tempdir().unwrap();
        assert!(
            list(&dir.path().join("MEMORY.md"))
                .await
                .unwrap()
                .is_empty()
        );
    }

    #[tokio::test]
    async fn repeated_text_gets_distinct_ids() {
        let dir = tempfile::tempdir().unwrap();
        let path = memory_file(&dir, "Same\n\nSame");
        let entries = list(&path).await.unwrap();
        assert_ne!(entries[0].id, entries[1].id);
    }

    #[tokio::test]
    async fn delete_then_restore_round_trips() {
        let dir = tempfile::tempdir().unwrap();
        let original = "A\n\nB\n\nC\n";
        let path = memory_file(&dir, original);
        record_saved(&path, "B", Some("session:b"), 7)
            .await
            .unwrap();
        let id = list(&path).await.unwrap()[1].id.clone();

        let deleted = delete(&path, &id).await.unwrap();
        assert_eq!(deleted.index, 1);
        assert_eq!(deleted.entry.text, "B");
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "A\n\nC\n");
        assert!(
            list(&path)
                .await
                .unwrap()
                .iter()
                .all(|e| e.created_at.is_none())
        );

        let restored = restore(&path, &RestoreEntry {
            text: deleted.entry.text,
            index: Some(deleted.index),
            created_at: deleted.entry.created_at,
            session_key: deleted.entry.session_key,
        })
        .await
        .unwrap();
        assert_eq!(restored.id, id);
        assert_eq!(restored.created_at, Some(7));
        assert_eq!(std::fs::read_to_string(&path).unwrap(), original);
    }

    #[tokio::test]
    async fn delete_last_and_only_entries() {
        let dir = tempfile::tempdir().unwrap();
        let path = memory_file(&dir, "A\n\nB");
        let last = list(&path).await.unwrap()[1].id.clone();
        delete(&path, &last).await.unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "A");
        let only = list(&path).await.unwrap()[0].id.clone();
        delete(&path, &only).await.unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "");
    }

    #[tokio::test]
    async fn delete_unknown_id_fails() {
        let dir = tempfile::tempdir().unwrap();
        let path = memory_file(&dir, "A");
        assert!(matches!(
            delete(&path, "nope").await,
            Err(EntriesError::NotFound(_))
        ));
    }

    #[tokio::test]
    async fn restore_without_index_appends() {
        let dir = tempfile::tempdir().unwrap();
        let path = memory_file(&dir, "A\n");
        restore(&path, &RestoreEntry {
            text: "B".into(),
            ..Default::default()
        })
        .await
        .unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "A\n\nB\n");

        let empty = dir.path().join("notes.md");
        restore(&empty, &RestoreEntry {
            text: "Only".into(),
            ..Default::default()
        })
        .await
        .unwrap();
        assert_eq!(std::fs::read_to_string(&empty).unwrap(), "Only");
    }

    #[tokio::test]
    async fn restore_rejects_empty_and_oversized_text() {
        let dir = tempfile::tempdir().unwrap();
        let path = memory_file(&dir, "");
        assert!(matches!(
            restore(&path, &RestoreEntry::default()).await,
            Err(EntriesError::Empty)
        ));
        let big = RestoreEntry {
            text: "x".repeat(MAX_ENTRY_BYTES + 1),
            ..Default::default()
        };
        assert!(matches!(
            restore(&path, &big).await,
            Err(EntriesError::TooLarge(_))
        ));
    }

    #[tokio::test]
    async fn record_saved_prunes_stale_metadata() {
        let dir = tempfile::tempdir().unwrap();
        let path = memory_file(&dir, "Old");
        record_saved(&path, "Old", None, 1).await.unwrap();
        std::fs::write(&path, "New").unwrap();
        record_saved(&path, "New", None, 2).await.unwrap();
        let sidecar = read_sidecar(&path).await.unwrap();
        assert_eq!(sidecar.entries.len(), 1);
        assert_eq!(sidecar.entries[0].text, "New");
    }
}
