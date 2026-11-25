//! Crash-safe session state in SQLite.
//!
//! The connection lives on a writer thread so a slow disk can never hold up a
//! frame. Editor text, the production queue and the last export's partial
//! progress are written independently. A clean exit stamps the session closed;
//! an abrupt exit leaves it open, which is exactly the signal the next start
//! uses to restore work.

use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, Sender};
use std::thread::JoinHandle;

use rusqlite::{params, Connection, OptionalExtension};

use crate::error::{AppError, Result};
use crate::paths;

pub const ACTIVE_EXPORT: &str = "active-export";

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct InterruptedJob {
    pub stage: String,
    pub done: u32,
    pub total: u32,
    pub chars_done: usize,
    pub chars_total: usize,
    pub note: String,
}

#[derive(Clone, Debug, Default)]
pub struct SessionSnapshot {
    /// True when a previous process stopped without closing the database.
    pub recovered: bool,
    pub text: String,
    pub queue_json: Option<String>,
    pub interrupted: Option<InterruptedJob>,
}

#[derive(Debug)]
enum Write {
    Text(String),
    Queue(String),
    Partial(InterruptedJob),
    ClearPartial,
    Close,
}

pub struct SessionStore {
    path: PathBuf,
    sender: Option<Sender<Write>>,
    writer: Option<JoinHandle<()>>,
    pub error: Option<String>,
}

impl SessionStore {
    pub fn open() -> (Self, SessionSnapshot) {
        Self::open_at(paths::session_path())
    }

    pub fn open_at(path: PathBuf) -> (Self, SessionSnapshot) {
        match Self::open_inner(&path) {
            Ok((store, snapshot)) => (store, snapshot),
            Err(error) => (
                Self {
                    path,
                    sender: None,
                    writer: None,
                    error: Some(error.to_string()),
                },
                SessionSnapshot::default(),
            ),
        }
    }

    fn open_inner(path: &Path) -> Result<(Self, SessionSnapshot)> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)
                .map_err(|e| AppError::io("create the session folder", parent, e))?;
        }
        let connection = Connection::open(path)
            .map_err(|e| AppError::msg(format!("The session store could not be opened: {e}")))?;
        prepare(&connection).map_err(db_error)?;

        let row: Option<(String, Option<String>, i64)> = connection
            .query_row(
                "SELECT text, queue_json, closed FROM session WHERE id = 1",
                [],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )
            .optional()
            .map_err(db_error)?;
        let was_open = row.as_ref().is_some_and(|(_, _, closed)| *closed == 0);
        let text = row
            .as_ref()
            .filter(|(_, _, closed)| *closed == 0)
            .map(|(text, _, _)| text.clone())
            .unwrap_or_default();
        let queue_json = row
            .as_ref()
            .filter(|(_, _, closed)| *closed == 0)
            .and_then(|(_, queue, _)| queue.clone())
            .filter(|text| !text.trim().is_empty());
        let interrupted = if was_open {
            connection
                .query_row(
                    "SELECT stage, done, total, chars_done, chars_total, note FROM partial_jobs WHERE id = ?1",
                    params![ACTIVE_EXPORT],
                    |row| {
                        Ok(InterruptedJob {
                            stage: row.get(0)?,
                            done: row.get::<_, i64>(1)? as u32,
                            total: row.get::<_, i64>(2)? as u32,
                            chars_done: row.get::<_, i64>(3)? as usize,
                            chars_total: row.get::<_, i64>(4)? as usize,
                            note: row.get(5)?,
                        })
                    },
                )
                .optional()
                .map_err(db_error)?
        } else {
            None
        };
        // A clean snapshot is history, not recoverable work. Clear it before
        // opening the new crash window; otherwise a crash before the first
        // autosave would replay the previous clean session's text and queue.
        if !was_open {
            connection
                .execute(
                    "UPDATE session SET text = '', queue_json = NULL WHERE id = 1",
                    [],
                )
                .map_err(db_error)?;
            connection
                .execute("DELETE FROM partial_jobs", [])
                .map_err(db_error)?;
        }
        connection
            .execute(
                "INSERT INTO session (id, closed, updated_ms) VALUES (1, 0, ?1)
                 ON CONFLICT(id) DO UPDATE SET closed = 0, updated_ms = excluded.updated_ms",
                params![now_ms()],
            )
            .map_err(db_error)?;

        let (sender, receiver) = channel::<Write>();
        let writer_path = path.to_path_buf();
        let writer = std::thread::Builder::new()
            .name("bd-tts-session".into())
            .spawn(move || {
                if let Err(error) = writer_loop(connection, receiver) {
                    tracing::warn!(path = %writer_path.display(), error = %error, "session writer stopped");
                }
            })
            .map_err(|e| AppError::msg(format!("The session writer could not start: {e}")))?;

        let recovered =
            was_open && (!text.trim().is_empty() || queue_json.is_some() || interrupted.is_some());
        Ok((
            Self {
                path: path.to_path_buf(),
                sender: Some(sender),
                writer: Some(writer),
                error: None,
            },
            SessionSnapshot {
                recovered,
                text,
                queue_json,
                interrupted,
            },
        ))
    }

    pub fn save_text(&self, text: &str) {
        self.send(Write::Text(text.to_string()));
    }

    pub fn save_queue(&self, json: &str) {
        self.send(Write::Queue(json.to_string()));
    }

    pub fn save_partial(&self, job: InterruptedJob) {
        self.send(Write::Partial(job));
    }

    pub fn clear_partial(&self) {
        self.send(Write::ClearPartial);
    }

    fn send(&self, write: Write) {
        if let Some(sender) = &self.sender {
            let _ = sender.send(write);
        }
    }

    /// Flushes every queued write and marks the session closed. Called from the
    /// framework's exit hook, not from a frame.
    pub fn close(&mut self) {
        let Some(sender) = self.sender.take() else {
            return;
        };
        let _ = sender.send(Write::Close);
        drop(sender);
        if let Some(writer) = self.writer.take() {
            let _ = writer.join();
        }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }
}

fn prepare(connection: &Connection) -> rusqlite::Result<()> {
    connection.pragma_update(None, "journal_mode", "WAL")?;
    connection.pragma_update(None, "synchronous", "NORMAL")?;
    connection.execute_batch(
        "CREATE TABLE IF NOT EXISTS session (
            id INTEGER PRIMARY KEY CHECK (id = 1),
            text TEXT NOT NULL DEFAULT '',
            queue_json TEXT,
            closed INTEGER NOT NULL DEFAULT 0,
            updated_ms INTEGER NOT NULL DEFAULT 0
        );
        CREATE TABLE IF NOT EXISTS partial_jobs (
            id TEXT PRIMARY KEY,
            stage TEXT NOT NULL,
            done INTEGER NOT NULL,
            total INTEGER NOT NULL,
            chars_done INTEGER NOT NULL,
            chars_total INTEGER NOT NULL,
            note TEXT NOT NULL,
            updated_ms INTEGER NOT NULL
        );",
    )
}

fn writer_loop(connection: Connection, receiver: std::sync::mpsc::Receiver<Write>) -> Result<()> {
    for write in receiver {
        match write {
            Write::Text(text) => {
                connection
                    .execute(
                        "UPDATE session SET text = ?1, updated_ms = ?2 WHERE id = 1",
                        params![text, now_ms()],
                    )
                    .map_err(db_error)?;
            }
            Write::Queue(json) => {
                connection
                    .execute(
                        "UPDATE session SET queue_json = ?1, updated_ms = ?2 WHERE id = 1",
                        params![json, now_ms()],
                    )
                    .map_err(db_error)?;
            }
            Write::Partial(job) => {
                connection
                    .execute(
                        "INSERT INTO partial_jobs
                            (id, stage, done, total, chars_done, chars_total, note, updated_ms)
                         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
                         ON CONFLICT(id) DO UPDATE SET
                            stage = excluded.stage, done = excluded.done,
                            total = excluded.total, chars_done = excluded.chars_done,
                            chars_total = excluded.chars_total, note = excluded.note,
                            updated_ms = excluded.updated_ms",
                        params![
                            ACTIVE_EXPORT,
                            job.stage,
                            job.done,
                            job.total,
                            job.chars_done,
                            job.chars_total,
                            job.note,
                            now_ms()
                        ],
                    )
                    .map_err(db_error)?;
            }
            Write::ClearPartial => {
                connection
                    .execute(
                        "DELETE FROM partial_jobs WHERE id = ?1",
                        params![ACTIVE_EXPORT],
                    )
                    .map_err(db_error)?;
            }
            Write::Close => {
                connection
                    .execute(
                        "UPDATE session SET closed = 1, updated_ms = ?1 WHERE id = 1",
                        params![now_ms()],
                    )
                    .map_err(db_error)?;
                break;
            }
        }
    }
    Ok(())
}

fn db_error(error: rusqlite::Error) -> AppError {
    AppError::msg(format!("The session store failed: {error}"))
}

fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_millis().min(i64::MAX as u128) as i64)
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn path(tag: &str) -> PathBuf {
        let path = std::env::temp_dir().join(format!(
            "bdtts-session-{tag}-{}-{}.sqlite3",
            std::process::id(),
            paths::serial()
        ));
        let _ = std::fs::remove_file(&path);
        path
    }

    #[test]
    fn a_clean_close_is_not_restored() {
        let path = path("clean");
        let (mut store, snapshot) = SessionStore::open_at(path.clone());
        assert!(!snapshot.recovered);
        store.save_text("clean text");
        store.close();
        let (mut store, snapshot) = SessionStore::open_at(path.clone());
        assert!(!snapshot.recovered);
        assert_eq!(snapshot.text, "");
        store.close();
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn an_abrupt_exit_restores_text_queue_and_partial_progress() {
        let path = path("crash");
        let (store, snapshot) = SessionStore::open_at(path.clone());
        assert!(!snapshot.recovered);
        store.save_text("recovered words");
        store.save_queue("{\"jobs\":[]}");
        store.save_partial(InterruptedJob {
            stage: "Synthesising speech".into(),
            done: 7,
            total: 20,
            chars_done: 700,
            chars_total: 2000,
            note: "cache will reuse seven chunks".into(),
        });
        // Drop without Close: this is the crash case. The writer thread drains
        // its channel, so a short wait is enough to make the writes durable.
        drop(store);
        std::thread::sleep(std::time::Duration::from_millis(150));
        let (mut store, snapshot) = SessionStore::open_at(path.clone());
        assert!(snapshot.recovered);
        assert_eq!(snapshot.text, "recovered words");
        assert_eq!(snapshot.queue_json.as_deref(), Some("{\"jobs\":[]}"));
        let job = snapshot.interrupted.expect("partial job");
        assert_eq!(job.done, 7);
        assert_eq!(job.total, 20);
        store.close();
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn a_clean_snapshot_is_cleared_before_the_new_crash_window() {
        let path = path("clean-then-crash");
        let (mut store, snapshot) = SessionStore::open_at(path.clone());
        assert!(!snapshot.recovered);
        store.save_text("old clean text");
        store.save_queue("{\"jobs\":[1]}");
        store.close();

        // Reopening starts a new crash window, but must not carry the closed
        // snapshot into it. Dropping without Close then simulates a crash.
        let (store, snapshot) = SessionStore::open_at(path.clone());
        assert!(!snapshot.recovered);
        assert_eq!(snapshot.text, "");
        assert_eq!(snapshot.queue_json, None);
        drop(store);
        std::thread::sleep(std::time::Duration::from_millis(150));

        let (mut store, snapshot) = SessionStore::open_at(path.clone());
        assert!(!snapshot.recovered);
        assert_eq!(snapshot.text, "");
        assert_eq!(snapshot.queue_json, None);
        store.close();
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn missing_database_opens_empty_and_writable() {
        let path = path("missing");
        let (mut store, snapshot) = SessionStore::open_at(path.clone());
        assert!(!snapshot.recovered);
        store.save_text("hello");
        store.close();
        let (mut store, snapshot) = SessionStore::open_at(path.clone());
        assert!(!snapshot.recovered);
        store.close();
        let _ = std::fs::remove_file(path);
    }
}
