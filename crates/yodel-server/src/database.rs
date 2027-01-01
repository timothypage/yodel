//! Channels and chat history in SQLite. Everything here blocks on the disk, so
//! the server reaches it through [`crate::storage`].

use std::{fs::DirBuilder, path::Path, time::Duration};

use anyhow::{Context, Result, ensure};
use rusqlite::{Connection, ErrorCode, Transaction, TransactionBehavior, params};
use yodel_proto::{Channel, Message};

const FILE_NAME: &str = "yodel.db";

/// Each entry upgrades the schema by one version, starting from an empty
/// database. Released entries must never change; add new ones instead.
const MIGRATIONS: &[&str] = &["
    CREATE TABLE channels (
        id   INTEGER PRIMARY KEY,
        name TEXT NOT NULL UNIQUE
    );
    CREATE TABLE messages (
        id         INTEGER PRIMARY KEY,
        channel_id INTEGER NOT NULL REFERENCES channels(id),
        author     TEXT NOT NULL,
        text       TEXT NOT NULL,
        ts_unix_ms INTEGER NOT NULL
    );
    CREATE INDEX messages_by_channel ON messages (channel_id, id);
    INSERT INTO channels (id, name) VALUES (1, 'lobby');
"];

/// Most messages in one page of history.
pub const MAX_PAGE_MESSAGES: u16 = 100;

/// Most encoded messages in one page, in bytes. Leaves room for the rest of the
/// reply within `MAX_FRAME_SIZE`.
const MAX_PAGE_BYTES: usize = 48 * 1024;

/// Upper bound on what encoding adds to a message's author and text: three
/// integers of up to 10 bytes, and two lengths of up to 5.
const MESSAGE_OVERHEAD_BYTES: usize = 40;

/// A run of consecutive messages from one channel.
#[derive(Debug, PartialEq, Eq)]
pub struct Page {
    /// Oldest first.
    pub messages: Vec<Message>,
    /// Whether the channel has messages older than these.
    pub more: bool,
}

pub struct Database {
    connection: Connection,
}

impl Database {
    /// Opens the database in `dir`, creating both if needed. Only one
    /// `Database` can have it open at a time.
    pub fn open(dir: &Path) -> Result<Self> {
        create_private_dir(dir)
            .with_context(|| format!("failed to create data directory {}", dir.display()))?;
        let path = dir.join(FILE_NAME);
        Self::open_file(&path).map_err(|e| {
            let in_use = e
                .downcast_ref::<rusqlite::Error>()
                .and_then(rusqlite::Error::sqlite_error_code)
                == Some(ErrorCode::DatabaseBusy);
            let path = path.display();
            if in_use {
                e.context(format!("{path} is in use by another server"))
            } else {
                e.context(format!("failed to open database {path}"))
            }
        })
    }

    fn open_file(path: &Path) -> Result<Self> {
        let mut connection = Connection::open(path)?;
        // The lock is held for as long as a server runs, so waiting is pointless.
        connection.busy_timeout(Duration::ZERO)?;
        // The locking mode comes first, so that it covers switching to WAL.
        connection.execute_batch(
            "PRAGMA locking_mode = EXCLUSIVE;
             PRAGMA journal_mode = WAL;
             PRAGMA synchronous = NORMAL;
             PRAGMA foreign_keys = ON;",
        )?;
        // The exclusive lock is only taken on first use. An immediate
        // transaction makes that now, even when there is nothing to migrate.
        let transaction = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
        migrate(&transaction)?;
        transaction.commit()?;
        Ok(Self { connection })
    }

    /// All channels, oldest first.
    pub fn channels(&self) -> Result<Vec<Channel>> {
        let mut statement = self
            .connection
            .prepare("SELECT id, name FROM channels ORDER BY id")?;
        let channels = statement.query_map([], |row| {
            Ok(Channel {
                id: row.get::<_, i64>(0)? as u64,
                name: row.get(1)?,
            })
        })?;
        Ok(channels.collect::<rusqlite::Result<_>>()?)
    }

    /// The highest message ID in any channel, or 0 if there are no messages.
    pub fn last_message_id(&self) -> Result<u64> {
        let id: i64 =
            self.connection
                .query_row("SELECT ifnull(max(id), 0) FROM messages", [], |row| {
                    row.get(0)
                })?;
        Ok(id as u64)
    }

    /// Returns `None` if the name is taken.
    pub fn insert_channel(&self, name: &str) -> Result<Option<Channel>> {
        let inserted = self.connection.execute(
            "INSERT INTO channels (name) VALUES (?1) ON CONFLICT (name) DO NOTHING",
            [name],
        )?;
        Ok((inserted > 0).then(|| Channel {
            id: self.connection.last_insert_rowid() as u64,
            name: name.to_string(),
        }))
    }

    pub fn insert_message(&self, message: &Message) -> Result<()> {
        self.connection
            .prepare_cached(
                "INSERT INTO messages (id, channel_id, author, text, ts_unix_ms)
                 VALUES (?1, ?2, ?3, ?4, ?5)",
            )?
            .execute(params![
                i64::try_from(message.id)?,
                i64::try_from(message.channel_id)?,
                message.author,
                message.text,
                i64::try_from(message.ts_unix_ms)?,
            ])?;
        Ok(())
    }

    /// The newest messages in a channel with an ID below `before`, or the newest
    /// of all. Returns at least one message if there are any, and otherwise
    /// stops at `limit`, `MAX_PAGE_MESSAGES`, or `MAX_PAGE_BYTES`.
    pub fn history(&self, channel_id: u64, before: Option<u64>, limit: u16) -> Result<Page> {
        let limit = usize::from(limit.clamp(1, MAX_PAGE_MESSAGES));
        // Clients choose these, so they may be beyond what SQLite can hold.
        let channel_id = i64::try_from(channel_id)?;
        let before = before.map_or(i64::MAX, |id| i64::try_from(id).unwrap_or(i64::MAX));

        let mut statement = self.connection.prepare_cached(
            "SELECT id, channel_id, author, text, ts_unix_ms FROM messages
             WHERE channel_id = ?1 AND id < ?2 ORDER BY id DESC",
        )?;
        let mut rows = statement.query(params![channel_id, before])?;

        let mut messages = Vec::new();
        let mut bytes = 0;
        let mut more = false;
        while let Some(row) = rows.next()? {
            let message = Message {
                id: row.get::<_, i64>(0)? as u64,
                channel_id: row.get::<_, i64>(1)? as u64,
                author: row.get(2)?,
                text: row.get(3)?,
                ts_unix_ms: row.get::<_, i64>(4)? as u64,
            };
            bytes += message.author.len() + message.text.len() + MESSAGE_OVERHEAD_BYTES;
            let full = messages.len() == limit || bytes > MAX_PAGE_BYTES;
            if full && !messages.is_empty() {
                more = true;
                break;
            }
            messages.push(message);
        }
        messages.reverse();
        Ok(Page { messages, more })
    }

    /// Closes the database, reporting any error that dropping it would hide.
    pub fn close(self) -> Result<()> {
        self.connection.close().map_err(|(_, e)| e.into())
    }
}

fn migrate(transaction: &Transaction) -> Result<()> {
    let latest = MIGRATIONS.len();
    let version: i64 = transaction.pragma_query_value(None, "user_version", |row| row.get(0))?;
    let version = usize::try_from(version).context("invalid schema version")?;
    ensure!(
        version <= latest,
        "it was written by a newer yodel-server (schema version {version}, this one supports {latest})"
    );
    for migration in &MIGRATIONS[version..] {
        transaction.execute_batch(migration)?;
    }
    transaction.pragma_update(None, "user_version", latest as i64)?;
    Ok(())
}

/// Creates a directory that only its owner can read, along with any missing
/// parents. An existing directory is left as it is.
fn create_private_dir(dir: &Path) -> std::io::Result<()> {
    let mut builder = DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
    builder.create(dir)
}

#[cfg(test)]
mod tests {
    use tempfile::TempDir;
    use yodel_proto::{LOBBY_ID as LOBBY, MAX_NICKNAME_CHARS, ServerMsg, write_msg};

    use super::*;

    fn message(id: u64, channel_id: u64, text: &str) -> Message {
        Message {
            id,
            channel_id,
            author: "tim".into(),
            text: text.into(),
            ts_unix_ms: 1_000 + id,
        }
    }

    fn open_temp() -> (TempDir, Database) {
        let dir = TempDir::new().unwrap();
        let db = Database::open(dir.path()).unwrap();
        (dir, db)
    }

    fn open_error(dir: &Path) -> String {
        format!("{:#}", Database::open(dir).err().expect("should not open"))
    }

    /// Pages back from the newest message, checking that every page makes
    /// progress. Returns all IDs, oldest first, and the number of pages.
    fn read_back(db: &Database, channel_id: u64, limit: u16) -> (Vec<u64>, usize) {
        let mut ids = Vec::new();
        let mut before = None;
        let mut pages = 0;
        loop {
            let page = db.history(channel_id, before, limit).unwrap();
            pages += 1;
            assert!(!page.messages.is_empty());
            let mut page_ids: Vec<u64> = page.messages.iter().map(|m| m.id).collect();
            before = page_ids.first().copied();
            page_ids.append(&mut ids);
            ids = page_ids;
            if !page.more {
                return (ids, pages);
            }
        }
    }

    #[test]
    fn a_new_database_has_only_a_lobby() {
        let (_dir, db) = open_temp();
        let lobby = Channel {
            id: LOBBY,
            name: "lobby".into(),
        };
        assert_eq!(db.channels().unwrap(), [lobby]);
        assert_eq!(db.last_message_id().unwrap(), 0);
        let page = db.history(LOBBY, None, 20).unwrap();
        assert_eq!((page.messages, page.more), (vec![], false));
    }

    #[test]
    fn reopening_keeps_everything() {
        let (dir, db) = open_temp();
        let chess = db.insert_channel("chess").unwrap().unwrap();
        let sent = message(7, chess.id, "héllo 🎶");
        db.insert_message(&sent).unwrap();
        let channels = db.channels().unwrap();
        db.close().unwrap();

        let db = Database::open(dir.path()).unwrap();
        assert_eq!(db.channels().unwrap(), channels);
        assert_eq!(db.last_message_id().unwrap(), 7);
        assert_eq!(db.history(chess.id, None, 20).unwrap().messages, [sent]);
    }

    #[test]
    fn refuses_duplicate_channel_names() {
        let (_dir, db) = open_temp();
        assert!(db.insert_channel("chess").unwrap().is_some());
        assert_eq!(db.insert_channel("chess").unwrap(), None);
        assert_eq!(db.insert_channel("lobby").unwrap(), None);
        assert_eq!(db.channels().unwrap().len(), 2);
    }

    #[test]
    fn refuses_messages_in_unknown_channels() {
        let (_dir, db) = open_temp();
        assert!(db.insert_message(&message(1, 99, "hi")).is_err());
    }

    #[test]
    fn paging_returns_every_message_once() {
        let (_dir, db) = open_temp();
        let chess = db.insert_channel("chess").unwrap().unwrap().id;
        for id in 1..=100 {
            let channel_id = if id % 2 == 0 { chess } else { LOBBY };
            db.insert_message(&message(id, channel_id, "hi")).unwrap();
        }
        let even: Vec<u64> = (1..=50).map(|n| n * 2).collect();
        // 50 messages: the last page is partly full, exactly full, or the only one.
        assert_eq!(read_back(&db, chess, 20), (even.clone(), 3));
        assert_eq!(read_back(&db, chess, 10), (even.clone(), 5));
        assert_eq!(read_back(&db, chess, 50), (even, 1));
    }

    #[test]
    fn pages_are_limited_in_bytes() {
        let (_dir, db) = open_temp();
        let long = "x".repeat(yodel_proto::MAX_CHAT_BYTES);
        for id in 1..=10 {
            db.insert_message(&message(id, LOBBY, &long)).unwrap();
        }
        // Three would fit without their overhead, so a page holds two.
        assert_eq!(read_back(&db, LOBBY, 100), ((1..=10).collect(), 5));
    }

    /// Tries many message sizes, with every other field as long as it gets.
    #[tokio::test]
    async fn full_pages_fit_in_a_frame() {
        for len in [0, 1, 300, 440, 1000, 5000, yodel_proto::MAX_CHAT_BYTES] {
            let (_dir, db) = open_temp();
            for n in 0..=u64::from(MAX_PAGE_MESSAGES) {
                db.insert_message(&Message {
                    id: i64::MAX as u64 - 1 - n,
                    channel_id: LOBBY,
                    author: "🎶".repeat(MAX_NICKNAME_CHARS),
                    text: "x".repeat(len),
                    ts_unix_ms: i64::MAX as u64,
                })
                .unwrap();
            }
            let Page { messages, more } = db.history(LOBBY, None, u16::MAX).unwrap();
            assert!(more);
            let reply = ServerMsg::History {
                channel_id: LOBBY,
                messages,
                more,
            };
            write_msg(&mut Vec::new(), &reply).await.unwrap();
        }
    }

    #[test]
    fn accepts_any_limit_and_position() {
        let (_dir, db) = open_temp();
        for id in 1..=150 {
            db.insert_message(&message(id, LOBBY, "hi")).unwrap();
        }
        let count = |before, limit| db.history(LOBBY, before, limit).unwrap().messages.len();
        assert_eq!(count(None, 0), 1);
        assert_eq!(count(None, u16::MAX), usize::from(MAX_PAGE_MESSAGES));
        assert_eq!(count(Some(u64::MAX), 20), 20);
        assert_eq!(count(Some(0), 20), 0);
    }

    #[test]
    fn refuses_a_database_that_is_in_use() {
        let (dir, db) = open_temp();
        let error = open_error(dir.path());
        assert!(error.contains("in use by another server"), "{error}");

        // Also when the first server found nothing to migrate.
        drop(db);
        let _db = Database::open(dir.path()).unwrap();
        let error = open_error(dir.path());
        assert!(error.contains("in use by another server"), "{error}");
    }

    #[test]
    fn refuses_a_newer_schema() {
        let (dir, db) = open_temp();
        db.connection
            .pragma_update(None, "user_version", 99)
            .unwrap();
        db.close().unwrap();
        let error = open_error(dir.path());
        assert!(error.contains("newer yodel-server"), "{error}");
    }

    #[cfg(unix)]
    #[test]
    fn creates_a_private_directory() {
        use std::os::unix::fs::PermissionsExt;

        let parent = TempDir::new().unwrap();
        let dir = parent.path().join("a/b");
        Database::open(&dir).unwrap();
        let mode = dir.metadata().unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o700);
    }
}
