use std::fs;
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use thiserror::Error;
use uuid::Uuid;

use crate::machine::count_words;
use crate::presets::PolishPreset;
use crate::shortcuts::ShortcutRule;

#[derive(Debug, Error)]
pub enum StoreError {
    #[error("SQLite error: {0}")]
    Sqlite(#[from] rusqlite::Error),
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
    #[error("invalid input: {0}")]
    InvalidInput(String),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TakeRecord {
    pub id: String,
    pub created_at: i64,
    pub kind: String,
    pub app_name: String,
    pub window_title: String,
    pub raw_text: String,
    pub final_text: String,
    pub preset_id: String,
    pub model: String,
    pub duration_ms: u64,
    pub word_count: usize,
    pub tokens: u64,
}

#[derive(Debug, Clone, Default)]
pub struct NewTake {
    pub kind: String,
    pub app_name: String,
    pub window_title: String,
    pub raw_text: String,
    pub final_text: String,
    pub preset_id: String,
    pub model: String,
    pub duration_ms: u64,
    pub tokens: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Hotword {
    pub id: String,
    pub word: String,
    pub created_at: i64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct UsageStats {
    pub total_takes: u64,
    pub total_words: u64,
    pub avg_duration_ms: u64,
    pub total_tokens: u64,
}

pub struct Store {
    conn: Connection,
}

impl Store {
    pub fn open(path: impl AsRef<Path>) -> Result<Self, StoreError> {
        let path = path.as_ref();
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        let conn = Connection::open(path)?;
        conn.pragma_update(None, "journal_mode", "WAL")?;
        let store = Self { conn };
        store.init_schema()?;
        Ok(store)
    }

    pub fn open_in_memory() -> Result<Self, StoreError> {
        let conn = Connection::open_in_memory()?;
        let store = Self { conn };
        store.init_schema()?;
        Ok(store)
    }

    fn init_schema(&self) -> Result<(), StoreError> {
        self.conn.execute_batch(
            r#"
            CREATE TABLE IF NOT EXISTS takes (
                id TEXT PRIMARY KEY,
                created_at INTEGER NOT NULL,
                kind TEXT NOT NULL,
                app_name TEXT NOT NULL,
                window_title TEXT NOT NULL,
                raw_text TEXT NOT NULL,
                final_text TEXT NOT NULL,
                preset_id TEXT NOT NULL,
                model TEXT NOT NULL,
                duration_ms INTEGER NOT NULL,
                word_count INTEGER NOT NULL,
                tokens INTEGER NOT NULL
            );
            CREATE INDEX IF NOT EXISTS idx_takes_created_at ON takes (created_at DESC);

            CREATE TABLE IF NOT EXISTS hotwords (
                id TEXT PRIMARY KEY,
                word TEXT NOT NULL UNIQUE COLLATE NOCASE,
                created_at INTEGER NOT NULL
            );

            CREATE TABLE IF NOT EXISTS shortcuts (
                id TEXT PRIMARY KEY,
                trigger TEXT NOT NULL UNIQUE COLLATE NOCASE,
                replacement TEXT NOT NULL,
                description TEXT NOT NULL,
                created_at INTEGER NOT NULL
            );

            CREATE TABLE IF NOT EXISTS custom_presets (
                id TEXT PRIMARY KEY,
                name TEXT NOT NULL,
                description TEXT NOT NULL,
                system_prompt TEXT NOT NULL,
                created_at INTEGER NOT NULL
            );
            "#,
        )?;
        Ok(())
    }

    // --- Takes ---

    pub fn insert_take(&self, new_take: &NewTake) -> Result<TakeRecord, StoreError> {
        let record = TakeRecord {
            id: Uuid::new_v4().to_string(),
            created_at: now_unix_ms(),
            kind: if new_take.kind.trim().is_empty() {
                "dictation".to_string()
            } else {
                new_take.kind.clone()
            },
            app_name: new_take.app_name.clone(),
            window_title: new_take.window_title.clone(),
            raw_text: new_take.raw_text.clone(),
            final_text: new_take.final_text.clone(),
            preset_id: new_take.preset_id.clone(),
            model: new_take.model.clone(),
            duration_ms: new_take.duration_ms,
            word_count: count_words(&new_take.final_text),
            tokens: new_take.tokens,
        };

        self.conn.execute(
            r#"
            INSERT INTO takes (
                id, created_at, kind, app_name, window_title,
                raw_text, final_text, preset_id, model,
                duration_ms, word_count, tokens
            ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)
            "#,
            params![
                record.id,
                record.created_at,
                record.kind,
                record.app_name,
                record.window_title,
                record.raw_text,
                record.final_text,
                record.preset_id,
                record.model,
                record.duration_ms as i64,
                record.word_count as i64,
                record.tokens as i64,
            ],
        )?;

        Ok(record)
    }

    pub fn get_take(&self, id: &str) -> Result<Option<TakeRecord>, StoreError> {
        let record = self
            .conn
            .query_row(
                r#"
                SELECT id, created_at, kind, app_name, window_title,
                       raw_text, final_text, preset_id, model,
                       duration_ms, word_count, tokens
                FROM takes
                WHERE id = ?1
                "#,
                params![id],
                row_to_take,
            )
            .optional()?;
        Ok(record)
    }

    pub fn list_takes(
        &self,
        limit: usize,
        search: Option<&str>,
    ) -> Result<Vec<TakeRecord>, StoreError> {
        let limit_i64 = limit.min(i64::MAX as usize) as i64;
        let query = search.map(str::trim).filter(|s| !s.is_empty());

        if let Some(q) = query {
            let escaped = escape_like(q);
            let pattern = format!("%{escaped}%");
            let mut stmt = self.conn.prepare(
                r#"
                SELECT id, created_at, kind, app_name, window_title,
                       raw_text, final_text, preset_id, model,
                       duration_ms, word_count, tokens
                FROM takes
                WHERE raw_text LIKE ?1 ESCAPE '\'
                   OR final_text LIKE ?1 ESCAPE '\'
                   OR app_name LIKE ?1 ESCAPE '\'
                   OR window_title LIKE ?1 ESCAPE '\'
                ORDER BY created_at DESC, rowid DESC
                LIMIT ?2
                "#,
            )?;
            let rows = stmt
                .query_map(params![pattern, limit_i64], row_to_take)?
                .collect::<Result<Vec<_>, _>>()?;
            Ok(rows)
        } else {
            let mut stmt = self.conn.prepare(
                r#"
                SELECT id, created_at, kind, app_name, window_title,
                       raw_text, final_text, preset_id, model,
                       duration_ms, word_count, tokens
                FROM takes
                ORDER BY created_at DESC, rowid DESC
                LIMIT ?1
                "#,
            )?;
            let rows = stmt
                .query_map(params![limit_i64], row_to_take)?
                .collect::<Result<Vec<_>, _>>()?;
            Ok(rows)
        }
    }

    pub fn delete_take(&self, id: &str) -> Result<bool, StoreError> {
        let deleted = self.conn.execute("DELETE FROM takes WHERE id = ?1", params![id])?;
        Ok(deleted > 0)
    }

    pub fn clear_takes(&self) -> Result<usize, StoreError> {
        let deleted = self.conn.execute("DELETE FROM takes", [])?;
        Ok(deleted)
    }

    pub fn stats(&self) -> Result<UsageStats, StoreError> {
        let stats = self.conn.query_row(
            r#"
            SELECT
                COUNT(*),
                COALESCE(SUM(word_count), 0),
                COALESCE(CAST(ROUND(AVG(duration_ms)) AS INTEGER), 0),
                COALESCE(SUM(tokens), 0)
            FROM takes
            "#,
            [],
            |row| {
                Ok(UsageStats {
                    total_takes: row.get::<_, i64>(0)?.max(0) as u64,
                    total_words: row.get::<_, i64>(1)?.max(0) as u64,
                    avg_duration_ms: row.get::<_, i64>(2)?.max(0) as u64,
                    total_tokens: row.get::<_, i64>(3)?.max(0) as u64,
                })
            },
        )?;
        Ok(stats)
    }

    // --- Hotwords ---

    pub fn upsert_hotword(&self, word: &str) -> Result<Hotword, StoreError> {
        let trimmed = word.trim();
        if trimmed.is_empty() {
            return Err(StoreError::InvalidInput("hotword cannot be empty".into()));
        }

        if let Some(existing) = self
            .conn
            .query_row(
                "SELECT id, word, created_at FROM hotwords WHERE word = ?1 COLLATE NOCASE",
                params![trimmed],
                |row| {
                    Ok(Hotword {
                        id: row.get(0)?,
                        word: row.get(1)?,
                        created_at: row.get(2)?,
                    })
                },
            )
            .optional()?
        {
            self.conn.execute(
                "UPDATE hotwords SET word = ?1 WHERE id = ?2",
                params![trimmed, existing.id],
            )?;
            return Ok(Hotword {
                id: existing.id,
                word: trimmed.to_string(),
                created_at: existing.created_at,
            });
        }

        let hotword = Hotword {
            id: Uuid::new_v4().to_string(),
            word: trimmed.to_string(),
            created_at: now_unix_ms(),
        };
        self.conn.execute(
            "INSERT INTO hotwords (id, word, created_at) VALUES (?1, ?2, ?3)",
            params![hotword.id, hotword.word, hotword.created_at],
        )?;
        Ok(hotword)
    }

    pub fn list_hotwords(&self) -> Result<Vec<Hotword>, StoreError> {
        let mut stmt = self.conn.prepare(
            "SELECT id, word, created_at FROM hotwords ORDER BY created_at DESC, rowid DESC",
        )?;
        let rows = stmt
            .query_map([], |row| {
                Ok(Hotword {
                    id: row.get(0)?,
                    word: row.get(1)?,
                    created_at: row.get(2)?,
                })
            })?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    pub fn hotword_strings(&self) -> Result<Vec<String>, StoreError> {
        Ok(self.list_hotwords()?.into_iter().map(|h| h.word).collect())
    }

    pub fn delete_hotword(&self, id: &str) -> Result<bool, StoreError> {
        let deleted = self
            .conn
            .execute("DELETE FROM hotwords WHERE id = ?1", params![id])?;
        Ok(deleted > 0)
    }

    // --- Shortcuts ---

    pub fn upsert_shortcut(
        &self,
        id: Option<&str>,
        trigger: &str,
        replacement: &str,
        description: &str,
    ) -> Result<ShortcutRule, StoreError> {
        let trigger = trigger.trim();
        if trigger.is_empty() {
            return Err(StoreError::InvalidInput(
                "shortcut trigger cannot be empty".into(),
            ));
        }

        if let Some(existing_id) = id {
            let updated = self.conn.execute(
                "UPDATE shortcuts SET trigger = ?1, replacement = ?2, description = ?3 WHERE id = ?4",
                params![trigger, replacement, description.trim(), existing_id],
            )?;
            if updated > 0 {
                let created_at: i64 = self.conn.query_row(
                    "SELECT created_at FROM shortcuts WHERE id = ?1",
                    params![existing_id],
                    |row| row.get(0),
                )?;
                return Ok(ShortcutRule {
                    id: existing_id.to_string(),
                    trigger: trigger.to_string(),
                    replacement: replacement.to_string(),
                    description: description.trim().to_string(),
                    created_at,
                });
            }
        }

        if let Some((existing_id, created_at)) = self
            .conn
            .query_row(
                "SELECT id, created_at FROM shortcuts WHERE trigger = ?1 COLLATE NOCASE",
                params![trigger],
                |row| Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)?)),
            )
            .optional()?
        {
            self.conn.execute(
                "UPDATE shortcuts SET trigger = ?1, replacement = ?2, description = ?3 WHERE id = ?4",
                params![trigger, replacement, description.trim(), existing_id],
            )?;
            return Ok(ShortcutRule {
                id: existing_id,
                trigger: trigger.to_string(),
                replacement: replacement.to_string(),
                description: description.trim().to_string(),
                created_at,
            });
        }

        let rule = ShortcutRule {
            id: id.map(ToOwned::to_owned).unwrap_or_else(|| Uuid::new_v4().to_string()),
            trigger: trigger.to_string(),
            replacement: replacement.to_string(),
            description: description.trim().to_string(),
            created_at: now_unix_ms(),
        };
        self.conn.execute(
            "INSERT INTO shortcuts (id, trigger, replacement, description, created_at) VALUES (?1, ?2, ?3, ?4, ?5)",
            params![
                rule.id,
                rule.trigger,
                rule.replacement,
                rule.description,
                rule.created_at
            ],
        )?;
        Ok(rule)
    }

    pub fn list_shortcuts(&self) -> Result<Vec<ShortcutRule>, StoreError> {
        let mut stmt = self.conn.prepare(
            "SELECT id, trigger, replacement, description, created_at FROM shortcuts ORDER BY created_at DESC, rowid DESC",
        )?;
        let rows = stmt
            .query_map([], |row| {
                Ok(ShortcutRule {
                    id: row.get(0)?,
                    trigger: row.get(1)?,
                    replacement: row.get(2)?,
                    description: row.get(3)?,
                    created_at: row.get(4)?,
                })
            })?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    pub fn delete_shortcut(&self, id: &str) -> Result<bool, StoreError> {
        let deleted = self
            .conn
            .execute("DELETE FROM shortcuts WHERE id = ?1", params![id])?;
        Ok(deleted > 0)
    }

    // --- Custom Presets ---

    pub fn upsert_custom_preset(
        &self,
        id: Option<&str>,
        name: &str,
        description: &str,
        system_prompt: &str,
    ) -> Result<PolishPreset, StoreError> {
        let name = name.trim();
        if name.is_empty() {
            return Err(StoreError::InvalidInput(
                "preset name cannot be empty".into(),
            ));
        }

        let preset_id = id
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToOwned::to_owned)
            .unwrap_or_else(|| format!("custom-{}", Uuid::new_v4().simple()));

        let now = now_unix_ms();
        self.conn.execute(
            r#"
            INSERT INTO custom_presets (id, name, description, system_prompt, created_at)
            VALUES (?1, ?2, ?3, ?4, ?5)
            ON CONFLICT(id) DO UPDATE SET
                name = excluded.name,
                description = excluded.description,
                system_prompt = excluded.system_prompt
            "#,
            params![preset_id, name, description.trim(), system_prompt, now],
        )?;

        Ok(PolishPreset {
            id: preset_id,
            name: name.to_string(),
            description: description.trim().to_string(),
            system_prompt: system_prompt.to_string(),
            builtin: false,
        })
    }

    pub fn list_custom_presets(&self) -> Result<Vec<PolishPreset>, StoreError> {
        let mut stmt = self.conn.prepare(
            "SELECT id, name, description, system_prompt FROM custom_presets ORDER BY created_at DESC, rowid DESC",
        )?;
        let rows = stmt
            .query_map([], |row| {
                Ok(PolishPreset {
                    id: row.get(0)?,
                    name: row.get(1)?,
                    description: row.get(2)?,
                    system_prompt: row.get(3)?,
                    builtin: false,
                })
            })?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    pub fn delete_custom_preset(&self, id: &str) -> Result<bool, StoreError> {
        let deleted = self
            .conn
            .execute("DELETE FROM custom_presets WHERE id = ?1", params![id])?;
        Ok(deleted > 0)
    }
}

fn row_to_take(row: &rusqlite::Row<'_>) -> rusqlite::Result<TakeRecord> {
    Ok(TakeRecord {
        id: row.get(0)?,
        created_at: row.get(1)?,
        kind: row.get(2)?,
        app_name: row.get(3)?,
        window_title: row.get(4)?,
        raw_text: row.get(5)?,
        final_text: row.get(6)?,
        preset_id: row.get(7)?,
        model: row.get(8)?,
        duration_ms: row.get::<_, i64>(9)?.max(0) as u64,
        word_count: row.get::<_, i64>(10)?.max(0) as usize,
        tokens: row.get::<_, i64>(11)?.max(0) as u64,
    })
}

fn escape_like(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for ch in input.chars() {
        match ch {
            '\\' | '%' | '_' => {
                out.push('\\');
                out.push(ch);
            }
            _ => out.push(ch),
        }
    }
    out
}

fn now_unix_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn takes_crud_search_and_stats() {
        let store = Store::open_in_memory().unwrap();
        assert_eq!(store.stats().unwrap(), UsageStats::default());

        let t1 = store
            .insert_take(&NewTake {
                kind: "dictation".into(),
                app_name: "Ghostty".into(),
                window_title: "zsh".into(),
                raw_text: "git status please".into(),
                final_text: "git status".into(),
                preset_id: "code".into(),
                model: "stepaudio-3-asr-max".into(),
                duration_ms: 1000,
                tokens: 100,
            })
            .unwrap();
        let t2 = store
            .insert_take(&NewTake {
                kind: "voice_edit".into(),
                app_name: "Slack".into(),
                window_title: "#eng".into(),
                raw_text: "make it concise".into(),
                final_text: "Shipped the fix for 100% pass rate.".into(),
                preset_id: "raw".into(),
                model: "stepaudio-2.5-asr-stream".into(),
                duration_ms: 3000,
                tokens: 250,
            })
            .unwrap();

        assert_eq!(store.get_take(&t1.id).unwrap(), Some(t1.clone()));
        assert_eq!(store.list_takes(10, None).unwrap().len(), 2);

        // Search escapes '%' literally and matches across fields.
        let pct_hits = store.list_takes(10, Some("100%")).unwrap();
        assert_eq!(pct_hits.len(), 1);
        assert_eq!(pct_hits[0].id, t2.id);

        let app_hits = store.list_takes(10, Some("Ghostty")).unwrap();
        assert_eq!(app_hits.len(), 1);
        assert_eq!(app_hits[0].id, t1.id);

        let stats = store.stats().unwrap();
        assert_eq!(stats.total_takes, 2);
        assert_eq!(stats.total_words, (t1.word_count + t2.word_count) as u64);
        assert_eq!(stats.avg_duration_ms, 2000);
        assert_eq!(stats.total_tokens, 350);

        assert!(store.delete_take(&t1.id).unwrap());
        assert!(!store.delete_take(&t1.id).unwrap());
        assert_eq!(store.list_takes(10, None).unwrap().len(), 1);
        assert_eq!(store.clear_takes().unwrap(), 1);
        assert_eq!(store.stats().unwrap().total_takes, 0);
    }

    #[test]
    fn hotwords_shortcuts_and_custom_presets_crud() {
        let dir = tempdir().unwrap();
        let db_path = dir.path().join("data").join("stepmurmur.db");
        let store = Store::open(&db_path).unwrap();

        // Hotwords deduplicate case-insensitively
        let h1 = store.upsert_hotword("StepMurmur").unwrap();
        let h2 = store.upsert_hotword("stepmurmur").unwrap();
        assert_eq!(h1.id, h2.id);
        assert_eq!(store.hotword_strings().unwrap(), vec!["stepmurmur"]);
        assert!(store.upsert_hotword("   ").is_err());
        assert!(store.delete_hotword(&h1.id).unwrap());
        assert!(store.list_hotwords().unwrap().is_empty());

        // Shortcuts upsert & edit
        let s1 = store
            .upsert_shortcut(None, "my email", "parth@example.com", "Personal email")
            .unwrap();
        let s2 = store
            .upsert_shortcut(Some(&s1.id), "my email", "new@example.com", "Updated")
            .unwrap();
        assert_eq!(s1.id, s2.id);
        assert_eq!(s2.replacement, "new@example.com");
        assert_eq!(store.list_shortcuts().unwrap().len(), 1);
        assert!(store.delete_shortcut(&s1.id).unwrap());

        // Custom presets upsert & update
        let p1 = store
            .upsert_custom_preset(None, "Commit Msg", "Conventional commits", "Format as conventional commit.")
            .unwrap();
        assert!(!p1.builtin);
        let p2 = store
            .upsert_custom_preset(Some(&p1.id), "Commit Msg v2", "Updated", "Prompt v2")
            .unwrap();
        assert_eq!(p1.id, p2.id);
        assert_eq!(store.list_custom_presets().unwrap(), vec![p2.clone()]);
        assert!(store.delete_custom_preset(&p1.id).unwrap());
        assert!(store.list_custom_presets().unwrap().is_empty());
    }
}
