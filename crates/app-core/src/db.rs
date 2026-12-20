use std::path::Path; //ใช้ sqlite จัดการรฐานข้อมูลในเครื่อง
use std::time::{SystemTime, UNIX_EPOCH};

use rusqlite::{Connection, OptionalExtension, params};
use thiserror::Error;

use crate::models::{AppSettings, Bookmark, FileKind, HistoryEntry, RecentFile};

#[derive(Debug, Error)]
pub enum DbError {
    #[error("sqlite error: {0}")]
    Sqlite(#[from] rusqlite::Error),
    #[error("json error: {0}")]
    Json(#[from] serde_json::Error),
    #[error("invalid data in database: {0}")]
    InvalidData(String),
}

pub type DbResult<T> = Result<T, DbError>;

const SETTINGS_KEY: &str = "app_settings_v1";

pub struct CoreDb {
    conn: Connection,
}

impl CoreDb { //เปิดไฟล์ meitnerium.db จริงบนเครื่อง (ถ้ายังไม่มีจะสร้างให้) แล้วสั่ง init_schema() สร้างตารางทั้ง 3 อันอัตโนมัติ - Moei
    pub fn open(path: &Path) -> DbResult<Self> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).ok();
        }
        let conn = Connection::open(path)?;
        let db = Self { conn };
        db.init_schema()?;
        Ok(db)
    }

    pub fn open_in_memory() -> DbResult<Self> { //จําาลองแรมตอน cargo test - Moei
        let conn = Connection::open_in_memory()?;
        let db = Self { conn };
        db.init_schema()?;
        Ok(db)
    }

    fn init_schema(&self) -> DbResult<()> {
        self.conn.execute_batch(
            "
            PRAGMA journal_mode = WAL;
            PRAGMA synchronous = NORMAL;
            PRAGMA foreign_keys = ON;

            CREATE TABLE IF NOT EXISTS recent_files (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                path TEXT NOT NULL UNIQUE,
                title TEXT NOT NULL,
                kind TEXT NOT NULL CHECK(kind IN ('note', 'work')),
                last_opened_at INTEGER NOT NULL
            );

            CREATE INDEX IF NOT EXISTS idx_recent_files_last_opened
                ON recent_files(last_opened_at DESC);

            CREATE TABLE IF NOT EXISTS bookmarks (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                url TEXT NOT NULL UNIQUE,
                title TEXT NOT NULL,
                folder TEXT NOT NULL DEFAULT '',
                created_at INTEGER NOT NULL
            );

            CREATE TABLE IF NOT EXISTS history (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                url TEXT NOT NULL,
                title TEXT NOT NULL,
                visited_at INTEGER NOT NULL
            );

            CREATE INDEX IF NOT EXISTS idx_history_visited_at
                ON history(visited_at DESC);

            CREATE TABLE IF NOT EXISTS settings (
                key TEXT PRIMARY KEY,
                value TEXT NOT NULL
            );
            ",
        )?;
        Ok(())
    }

    pub fn upsert_recent_file( //Recent File Section จําหรับ Note/Work - Moei
        &self,
        path: &str,
        title: &str,
        kind: FileKind,
    ) -> DbResult<RecentFile> {
        let now = unix_now_ms();
        self.conn.execute(
            "
            INSERT INTO recent_files (path, title, kind, last_opened_at)
            VALUES (?1, ?2, ?3, ?4)
            ON CONFLICT(path) DO UPDATE SET
                title = excluded.title,
                kind = excluded.kind,
                last_opened_at = excluded.last_opened_at
            ",
            params![path, title, kind.as_str(), now],
        )?;

        let row = self.conn.query_row(
            "SELECT id, path, title, kind, last_opened_at FROM recent_files WHERE path = ?1",
            params![path],
            |r| {
                let kind_str: String = r.get(3)?;
                let kind = FileKind::from_db(&kind_str).unwrap_or(FileKind::Note);
                Ok(RecentFile {
                    id: r.get(0)?,
                    path: r.get(1)?,
                    title: r.get(2)?,
                    kind,
                    last_opened_at: r.get(4)?,
                })
            },
        )?;
        Ok(row)
    }

    pub fn list_recent_files(&self, limit: usize) -> DbResult<Vec<RecentFile>> {
        let mut stmt = self.conn.prepare(
            "
            SELECT id, path, title, kind, last_opened_at
            FROM recent_files
            ORDER BY last_opened_at DESC, id DESC
            LIMIT ?1
            ",
        )?;

        let rows = stmt.query_map(params![limit as i64], |r| {
            let kind_str: String = r.get(3)?;
            let kind = FileKind::from_db(&kind_str).unwrap_or(FileKind::Note);
            Ok(RecentFile {
                id: r.get(0)?,
                path: r.get(1)?,
                title: r.get(2)?,
                kind,
                last_opened_at: r.get(4)?,
            })
        })?;

        let mut items = Vec::new();
        for item in rows {
            items.push(item?);
        }
        Ok(items)
    }

    pub fn remove_recent_file(&self, id: i64) -> DbResult<bool> {
        let changed = self
            .conn
            .execute("DELETE FROM recent_files WHERE id = ?1", params![id])?;
        Ok(changed > 0)
    }

    pub fn upsert_bookmark( //Bookmark Section ตัวจัดการฐานข้อมูล SQLite - Moei
        &self,
        url: &str,
        title: &str,
        folder: &str,
    ) -> DbResult<Bookmark> {
        let now = unix_now_ms();
        self.conn.execute(
            "
            INSERT INTO bookmarks (url, title, folder, created_at)
            VALUES (?1, ?2, ?3, ?4)
            ON CONFLICT(url) DO UPDATE SET
                title = excluded.title,
                folder = excluded.folder
            ",
            params![url, title, folder, now],
        )?;

        let row = self.conn.query_row(
            "SELECT id, url, title, folder, created_at FROM bookmarks WHERE url = ?1",
            params![url],
            |r| {
                Ok(Bookmark {
                    id: r.get(0)?,
                    url: r.get(1)?,
                    title: r.get(2)?,
                    folder: r.get(3)?,
                    created_at: r.get(4)?,
                })
            },
        )?;
        Ok(row)
    }

    pub fn list_bookmarks(&self) -> DbResult<Vec<Bookmark>> {
        let mut stmt = self.conn.prepare(
            "
            SELECT id, url, title, folder, created_at
            FROM bookmarks
            ORDER BY folder ASC, created_at DESC, id DESC
            ",
        )?;

        let rows = stmt.query_map([], |r| {
            Ok(Bookmark {
                id: r.get(0)?,
                url: r.get(1)?,
                title: r.get(2)?,
                folder: r.get(3)?,
                created_at: r.get(4)?,
            })
        })?; //plan ว่าจะทําเป็นไฟล์ sidebar - moei

        let mut items = Vec::new();
        for item in rows {
            items.push(item?);
        }
        Ok(items)
    }

    pub fn remove_bookmark(&self, id: i64) -> DbResult<bool> {
        let changed = self
            .conn
            .execute("DELETE FROM bookmarks WHERE id = ?1", params![id])?;
        Ok(changed > 0)
    }

    pub fn record_history(&self, url: &str, title: &str) -> DbResult<HistoryEntry> {
        let now = unix_now_ms();
        self.conn.execute(
            "INSERT INTO history (url, title, visited_at) VALUES (?1, ?2, ?3)",
            params![url, title, now],
        )?;
        let id = self.conn.last_insert_rowid();
        Ok(HistoryEntry {
            id,
            url: url.to_string(),
            title: title.to_string(),
            visited_at: now,
        })
    }

    pub fn list_history(&self, limit: usize) -> DbResult<Vec<HistoryEntry>> {
        let mut stmt = self.conn.prepare(
            "
            SELECT id, url, title, visited_at
            FROM history
            ORDER BY visited_at DESC, id DESC
            LIMIT ?1
            ",
        )?;

        let rows = stmt.query_map(params![limit as i64], |r| {
            Ok(HistoryEntry {
                id: r.get(0)?,
                url: r.get(1)?,
                title: r.get(2)?,
                visited_at: r.get(3)?,
            })
        })?;

        let mut items = Vec::new();
        for item in rows {
            items.push(item?);
        }
        Ok(items)
    }

    pub fn search_history(&self, query: &str, limit: usize) -> DbResult<Vec<HistoryEntry>> {
        let pattern = format!("%{query}%");
        let mut stmt = self.conn.prepare(
            "
            SELECT id, url, title, visited_at
            FROM history
            WHERE url LIKE ?1 OR title LIKE ?1
            ORDER BY visited_at DESC, id DESC
            LIMIT ?2
            ",
        )?;

        let rows = stmt.query_map(params![pattern, limit as i64], |r| {
            Ok(HistoryEntry {
                id: r.get(0)?,
                url: r.get(1)?,
                title: r.get(2)?,
                visited_at: r.get(3)?,
            })
        })?;

        let mut items = Vec::new();
        for item in rows {
            items.push(item?);
        }
        Ok(items)
    }

    pub fn clear_history(&self) -> DbResult<usize> {
        let deleted = self.conn.execute("DELETE FROM history", [])?;
        Ok(deleted)
    }

    pub fn load_settings(&self) -> DbResult<AppSettings> {
        let raw: Option<String> = self
            .conn
            .query_row(
                "SELECT value FROM settings WHERE key = ?1",
                params![SETTINGS_KEY],
                |r| r.get(0),
            )
            .optional()?;

        match raw {
            Some(json) => Ok(serde_json::from_str(&json)?),
            None => Ok(AppSettings::default()),
        }
    }

    pub fn save_settings(&self, settings: &AppSettings) -> DbResult<()> {
        let json = serde_json::to_string(settings)?;
        self.conn.execute(
            "
            INSERT INTO settings (key, value)
            VALUES (?1, ?2)
            ON CONFLICT(key) DO UPDATE SET value = excluded.value
            ",
            params![SETTINGS_KEY, json],
        )?;
        Ok(())
    }
}

fn unix_now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recent_files_crud_and_upsert() {
        let db = CoreDb::open_in_memory().expect("open in-memory db"); //RAM ชั่วคราว - Moei

        let f1 = db
            .upsert_recent_file("C:/notes/calculus.note", "Calculus Ch1", FileKind::Note)
            .unwrap();
        let f2 = db
            .upsert_recent_file("C:/notes/board.work", "Physics Mindmap", FileKind::Work)
            .unwrap();

        let list = db.list_recent_files(10).unwrap();
        assert_eq!(list.len(), 2);
        assert_eq!(list[0].id, f2.id);

        // Upserting existing path updates title without creating a duplicate row
        let updated = db
            .upsert_recent_file("C:/notes/calculus.note", "Calculus Ch1-2", FileKind::Note)
            .unwrap();
        assert_eq!(updated.id, f1.id);
        assert_eq!(updated.title, "Calculus Ch1-2");
        assert_eq!(db.list_recent_files(10).unwrap().len(), 2);

        assert!(db.remove_recent_file(f1.id).unwrap());
        assert_eq!(db.list_recent_files(10).unwrap().len(), 1);
    }

    #[test]
    fn bookmarks_crud() {
        let db = CoreDb::open_in_memory().expect("open in-memory db"); //RAM ชั่วคราว - Moei

        let b1 = db
            .upsert_bookmark("https://doc.rust-lang.org", "Rust Docs", "CS")
            .unwrap();
        let b2 = db
            .upsert_bookmark("https://lichess.org", "Lichess", "")
            .unwrap();

        let all = db.list_bookmarks().unwrap();
        assert_eq!(all.len(), 2);
        assert_eq!(all[0].id, b2.id);
        assert_eq!(all[1].id, b1.id);

        assert!(db.remove_bookmark(b1.id).unwrap());
        assert_eq!(db.list_bookmarks().unwrap().len(), 1);
    }

    #[test]
    fn history_record_search_and_clear() {
        let db = CoreDb::open_in_memory().expect("open in-memory db");

        db.record_history("https://doc.rust-lang.org/book/", "The Rust Book")
            .unwrap();
        db.record_history("https://en.wikipedia.org/wiki/Meitnerium", "Meitnerium")
            .unwrap();

        let recent = db.list_history(10).unwrap();
        assert_eq!(recent.len(), 2);
        assert_eq!(recent[0].title, "Meitnerium");

        let hits = db.search_history("rust", 10).unwrap();
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].title, "The Rust Book");

        assert_eq!(db.clear_history().unwrap(), 2);
        assert!(db.list_history(10).unwrap().is_empty());
    }

    #[test]
    fn settings_roundtrip() { //AppSetting
        let db = CoreDb::open_in_memory().expect("open in-memory db");
        let defaults = db.load_settings().unwrap();
        assert!(defaults.adblock_enabled);
        assert!(!defaults.study_focus_enabled);

        let mut custom = defaults; //เดะเปลี่ยนจะคิดอีกที ไม่แน่
        custom.study_focus_enabled = true;
        custom.ai_model = "qwen2.5:7b".to_string();
        db.save_settings(&custom).unwrap();

        let loaded = db.load_settings().unwrap();
        assert_eq!(loaded, custom);
    }
}
