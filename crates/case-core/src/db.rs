use crate::types::{
    CaseError, ChatRecord, CreateChatRequest, DownloadFileSpec, DownloadRecord, DownloadStatus,
    MessageMetrics, MessageRecord, ModelParameters, ModelRecord, PresetRecord, Result,
    UpdateChatRequest,
};
use rusqlite::{params, Connection, OptionalExtension, Row};
use std::path::Path;
use std::sync::Mutex;

const SCHEMA_V1: &str = r#"
CREATE TABLE IF NOT EXISTS schema_migrations (
  version     INTEGER PRIMARY KEY,
  applied_at  TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS models (
  id                TEXT PRIMARY KEY,
  display_name      TEXT NOT NULL,
  source            TEXT NOT NULL,
  hf_repo           TEXT,
  hf_filename       TEXT,
  file_path         TEXT NOT NULL,
  split_files_json  TEXT,
  mmproj_path       TEXT,
  file_size_bytes   INTEGER NOT NULL,
  sha256            TEXT,
  architecture      TEXT,
  parameter_label   TEXT,
  quantization      TEXT,
  context_length    INTEGER,
  capabilities_json TEXT NOT NULL,
  model_card_md     TEXT,
  license           TEXT,
  created_at        TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS presets (
  id              TEXT PRIMARY KEY,
  base_model_id   TEXT NOT NULL REFERENCES models(id) ON DELETE CASCADE,
  system_prompt   TEXT,
  template        TEXT,
  parameters_json TEXT NOT NULL,
  modelfile_raw   TEXT,
  created_at      TEXT NOT NULL,
  updated_at      TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS chats (
  id            TEXT PRIMARY KEY,
  title         TEXT NOT NULL,
  model_id      TEXT NOT NULL,
  system_prompt TEXT,
  params_json   TEXT,
  created_at    TEXT NOT NULL,
  updated_at    TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS messages (
  id           TEXT PRIMARY KEY,
  chat_id      TEXT NOT NULL REFERENCES chats(id) ON DELETE CASCADE,
  role         TEXT NOT NULL,
  content      TEXT NOT NULL,
  reasoning    TEXT,
  images_json  TEXT,
  metrics_json TEXT,
  created_at   TEXT NOT NULL
);

CREATE INDEX IF NOT EXISTS idx_messages_chat_id ON messages(chat_id, created_at);

CREATE TABLE IF NOT EXISTS downloads (
  id               TEXT PRIMARY KEY,
  model_id         TEXT NOT NULL,
  hf_repo          TEXT NOT NULL,
  files_json       TEXT NOT NULL,
  status           TEXT NOT NULL,
  bytes_downloaded INTEGER NOT NULL DEFAULT 0,
  bytes_total      INTEGER NOT NULL DEFAULT 0,
  error_message    TEXT,
  created_at       TEXT NOT NULL,
  updated_at       TEXT NOT NULL
);
"#;

/// Thread-safe bundled SQLite database handle.
pub struct Database {
    conn: Mutex<Connection>,
}

fn db_err(e: rusqlite::Error) -> CaseError {
    CaseError::Database(e.to_string())
}

impl Database {
    pub fn open(path: &Path) -> Result<Self> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let conn = Connection::open(path).map_err(db_err)?;
        Self::init_conn(conn)
    }

    pub fn open_in_memory() -> Result<Self> {
        let conn = Connection::open_in_memory().map_err(db_err)?;
        Self::init_conn(conn)
    }

    fn init_conn(conn: Connection) -> Result<Self> {
        conn.execute_batch(
            "PRAGMA journal_mode = WAL;
             PRAGMA foreign_keys = ON;
             PRAGMA busy_timeout = 5000;",
        )
        .map_err(db_err)?;

        conn.execute_batch(SCHEMA_V1).map_err(db_err)?;

        let applied: Option<i64> = conn
            .query_row(
                "SELECT version FROM schema_migrations WHERE version = 1",
                [],
                |row| row.get(0),
            )
            .optional()
            .map_err(db_err)?;
        if applied.is_none() {
            conn.execute(
                "INSERT INTO schema_migrations (version, applied_at) VALUES (1, ?1)",
                params![chrono::Utc::now().to_rfc3339()],
            )
            .map_err(db_err)?;
        }

        // Mark any previously interrupted in-flight downloads as paused on startup.
        conn.execute(
            "UPDATE downloads SET status = 'paused', updated_at = ?1 WHERE status IN ('downloading', 'queued', 'verifying')",
            params![chrono::Utc::now().to_rfc3339()],
        )
        .map_err(db_err)?;

        Ok(Self {
            conn: Mutex::new(conn),
        })
    }

    // -----------------------------------------------------------------------
    // Models CRUD
    // -----------------------------------------------------------------------

    pub fn list_models(&self) -> Result<Vec<ModelRecord>> {
        let conn = self.conn.lock().expect("db mutex poisoned");
        let mut stmt = conn
            .prepare(
                "SELECT id, display_name, source, hf_repo, hf_filename, file_path,
                        split_files_json, mmproj_path, file_size_bytes, sha256, architecture,
                        parameter_label, quantization, context_length, capabilities_json,
                        model_card_md, license, created_at
                 FROM models
                 ORDER BY created_at DESC",
            )
            .map_err(db_err)?;
        let rows = stmt
            .query_map([], map_model_row)
            .map_err(db_err)?
            .collect::<std::result::Result<Vec<_>, _>>()
            .map_err(db_err)?;
        Ok(rows)
    }

    pub fn get_model(&self, id: &str) -> Result<Option<ModelRecord>> {
        let conn = self.conn.lock().expect("db mutex poisoned");
        conn.query_row(
            "SELECT id, display_name, source, hf_repo, hf_filename, file_path,
                    split_files_json, mmproj_path, file_size_bytes, sha256, architecture,
                    parameter_label, quantization, context_length, capabilities_json,
                    model_card_md, license, created_at
             FROM models WHERE id = ?1",
            params![id],
            map_model_row,
        )
        .optional()
        .map_err(db_err)
    }

    pub fn upsert_model(&self, m: &ModelRecord) -> Result<()> {
        let conn = self.conn.lock().expect("db mutex poisoned");
        let split_json = if m.split_files.is_empty() {
            None
        } else {
            Some(serde_json::to_string(&m.split_files).unwrap_or_else(|_| "[]".into()))
        };
        let caps_json = serde_json::to_string(&m.capabilities).unwrap_or_else(|_| "[]".into());
        conn.execute(
            "INSERT INTO models (
                id, display_name, source, hf_repo, hf_filename, file_path,
                split_files_json, mmproj_path, file_size_bytes, sha256, architecture,
                parameter_label, quantization, context_length, capabilities_json,
                model_card_md, license, created_at
             ) VALUES (
                ?1, ?2, ?3, ?4, ?5, ?6,
                ?7, ?8, ?9, ?10, ?11,
                ?12, ?13, ?14, ?15,
                ?16, ?17, ?18
             )
             ON CONFLICT(id) DO UPDATE SET
                display_name = excluded.display_name,
                source = excluded.source,
                hf_repo = excluded.hf_repo,
                hf_filename = excluded.hf_filename,
                file_path = excluded.file_path,
                split_files_json = excluded.split_files_json,
                mmproj_path = excluded.mmproj_path,
                file_size_bytes = excluded.file_size_bytes,
                sha256 = excluded.sha256,
                architecture = excluded.architecture,
                parameter_label = excluded.parameter_label,
                quantization = excluded.quantization,
                context_length = excluded.context_length,
                capabilities_json = excluded.capabilities_json,
                model_card_md = COALESCE(excluded.model_card_md, models.model_card_md),
                license = COALESCE(excluded.license, models.license)",
            params![
                m.id,
                m.display_name,
                m.source,
                m.hf_repo,
                m.hf_filename,
                m.file_path,
                split_json,
                m.mmproj_path,
                m.file_size_bytes as i64,
                m.sha256,
                m.architecture,
                m.parameter_label,
                m.quantization,
                m.context_length.map(|v| v as i64),
                caps_json,
                m.model_card_md,
                m.license,
                m.created_at,
            ],
        )
        .map_err(db_err)?;
        Ok(())
    }

    pub fn delete_model(&self, id: &str) -> Result<bool> {
        let conn = self.conn.lock().expect("db mutex poisoned");
        let n = conn
            .execute("DELETE FROM models WHERE id = ?1", params![id])
            .map_err(db_err)?;
        Ok(n > 0)
    }

    // -----------------------------------------------------------------------
    // Presets CRUD
    // -----------------------------------------------------------------------

    pub fn list_presets(&self) -> Result<Vec<PresetRecord>> {
        let conn = self.conn.lock().expect("db mutex poisoned");
        let mut stmt = conn
            .prepare(
                "SELECT id, base_model_id, system_prompt, template, parameters_json,
                        modelfile_raw, created_at, updated_at
                 FROM presets
                 ORDER BY updated_at DESC",
            )
            .map_err(db_err)?;
        let rows = stmt
            .query_map([], map_preset_row)
            .map_err(db_err)?
            .collect::<std::result::Result<Vec<_>, _>>()
            .map_err(db_err)?;
        Ok(rows)
    }

    pub fn get_preset(&self, id: &str) -> Result<Option<PresetRecord>> {
        let conn = self.conn.lock().expect("db mutex poisoned");
        conn.query_row(
            "SELECT id, base_model_id, system_prompt, template, parameters_json,
                    modelfile_raw, created_at, updated_at
             FROM presets WHERE id = ?1",
            params![id],
            map_preset_row,
        )
        .optional()
        .map_err(db_err)
    }

    pub fn upsert_preset(&self, p: &PresetRecord) -> Result<()> {
        let conn = self.conn.lock().expect("db mutex poisoned");
        let params_json = serde_json::to_string(&p.parameters).unwrap_or_else(|_| "{}".into());
        conn.execute(
            "INSERT INTO presets (
                id, base_model_id, system_prompt, template, parameters_json,
                modelfile_raw, created_at, updated_at
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
             ON CONFLICT(id) DO UPDATE SET
                base_model_id = excluded.base_model_id,
                system_prompt = excluded.system_prompt,
                template = excluded.template,
                parameters_json = excluded.parameters_json,
                modelfile_raw = excluded.modelfile_raw,
                updated_at = excluded.updated_at",
            params![
                p.id,
                p.base_model_id,
                p.system_prompt,
                p.template,
                params_json,
                p.modelfile_raw,
                p.created_at,
                p.updated_at,
            ],
        )
        .map_err(db_err)?;
        Ok(())
    }

    pub fn delete_preset(&self, id: &str) -> Result<bool> {
        let conn = self.conn.lock().expect("db mutex poisoned");
        let n = conn
            .execute("DELETE FROM presets WHERE id = ?1", params![id])
            .map_err(db_err)?;
        Ok(n > 0)
    }

    // -----------------------------------------------------------------------
    // Chats CRUD
    // -----------------------------------------------------------------------

    pub fn list_chats(&self) -> Result<Vec<ChatRecord>> {
        let conn = self.conn.lock().expect("db mutex poisoned");
        let mut stmt = conn
            .prepare(
                "SELECT id, title, model_id, system_prompt, params_json, created_at, updated_at
                 FROM chats
                 ORDER BY updated_at DESC",
            )
            .map_err(db_err)?;
        let rows = stmt
            .query_map([], map_chat_row)
            .map_err(db_err)?
            .collect::<std::result::Result<Vec<_>, _>>()
            .map_err(db_err)?;
        Ok(rows)
    }

    pub fn get_chat(&self, id: &str) -> Result<Option<ChatRecord>> {
        let conn = self.conn.lock().expect("db mutex poisoned");
        get_chat_with_conn(&conn, id)
    }

    pub fn create_chat(&self, req: CreateChatRequest) -> Result<ChatRecord> {
        let now = chrono::Utc::now().to_rfc3339();
        let chat = ChatRecord {
            id: uuid::Uuid::new_v4().to_string(),
            title: req
                .title
                .filter(|t| !t.trim().is_empty())
                .unwrap_or_else(|| "New Chat".to_string()),
            model_id: req.model_id,
            system_prompt: req.system_prompt,
            params: req.params,
            created_at: now.clone(),
            updated_at: now,
        };
        let params_json = chat
            .params
            .as_ref()
            .and_then(|p| serde_json::to_string(p).ok());

        let conn = self.conn.lock().expect("db mutex poisoned");
        conn.execute(
            "INSERT INTO chats (id, title, model_id, system_prompt, params_json, created_at, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![
                chat.id,
                chat.title,
                chat.model_id,
                chat.system_prompt,
                params_json,
                chat.created_at,
                chat.updated_at,
            ],
        )
        .map_err(db_err)?;
        Ok(chat)
    }

    pub fn update_chat(&self, id: &str, req: UpdateChatRequest) -> Result<ChatRecord> {
        let conn = self.conn.lock().expect("db mutex poisoned");
        let mut chat = get_chat_with_conn(&conn, id)?
            .ok_or_else(|| CaseError::NotFound(format!("chat '{id}' not found")))?;
        if let Some(title) = req.title {
            if !title.trim().is_empty() {
                chat.title = title.trim().to_string();
            }
        }
        if let Some(model_id) = req.model_id {
            if !model_id.trim().is_empty() {
                chat.model_id = model_id;
            }
        }
        if let Some(sp) = req.system_prompt {
            chat.system_prompt = if sp.is_empty() { None } else { Some(sp) };
        }
        if let Some(params) = req.params {
            chat.params = Some(params);
        }
        chat.updated_at = chrono::Utc::now().to_rfc3339();
        let params_json = chat
            .params
            .as_ref()
            .and_then(|p| serde_json::to_string(p).ok());

        conn.execute(
            "UPDATE chats SET title = ?2, model_id = ?3, system_prompt = ?4, params_json = ?5, updated_at = ?6
             WHERE id = ?1",
            params![
                chat.id,
                chat.title,
                chat.model_id,
                chat.system_prompt,
                params_json,
                chat.updated_at,
            ],
        )
        .map_err(db_err)?;
        Ok(chat)
    }

    pub fn touch_chat(&self, id: &str) -> Result<()> {
        let conn = self.conn.lock().expect("db mutex poisoned");
        conn.execute(
            "UPDATE chats SET updated_at = ?2 WHERE id = ?1",
            params![id, chrono::Utc::now().to_rfc3339()],
        )
        .map_err(db_err)?;
        Ok(())
    }

    pub fn delete_chat(&self, id: &str) -> Result<bool> {
        let conn = self.conn.lock().expect("db mutex poisoned");
        let n = conn
            .execute("DELETE FROM chats WHERE id = ?1", params![id])
            .map_err(db_err)?;
        Ok(n > 0)
    }

    // -----------------------------------------------------------------------
    // Messages CRUD
    // -----------------------------------------------------------------------

    pub fn list_messages(&self, chat_id: &str) -> Result<Vec<MessageRecord>> {
        let conn = self.conn.lock().expect("db mutex poisoned");
        let mut stmt = conn
            .prepare(
                "SELECT id, chat_id, role, content, reasoning, images_json, metrics_json, created_at
                 FROM messages
                 WHERE chat_id = ?1
                 ORDER BY rowid ASC",
            )
            .map_err(db_err)?;
        let rows = stmt
            .query_map(params![chat_id], map_message_row)
            .map_err(db_err)?
            .collect::<std::result::Result<Vec<_>, _>>()
            .map_err(db_err)?;
        Ok(rows)
    }

    pub fn add_message(&self, msg: &MessageRecord) -> Result<()> {
        let images_json = if msg.images.is_empty() {
            None
        } else {
            Some(serde_json::to_string(&msg.images).unwrap_or_else(|_| "[]".into()))
        };
        let metrics_json = msg
            .metrics
            .as_ref()
            .and_then(|m| serde_json::to_string(m).ok());

        let conn = self.conn.lock().expect("db mutex poisoned");
        conn.execute(
            "INSERT INTO messages (id, chat_id, role, content, reasoning, images_json, metrics_json, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            params![
                msg.id,
                msg.chat_id,
                msg.role,
                msg.content,
                msg.reasoning,
                images_json,
                metrics_json,
                msg.created_at,
            ],
        )
        .map_err(db_err)?;
        conn.execute(
            "UPDATE chats SET updated_at = ?2 WHERE id = ?1",
            params![msg.chat_id, msg.created_at],
        )
        .map_err(db_err)?;
        Ok(())
    }

    pub fn delete_message(&self, id: &str) -> Result<bool> {
        let conn = self.conn.lock().expect("db mutex poisoned");
        let n = conn
            .execute("DELETE FROM messages WHERE id = ?1", params![id])
            .map_err(db_err)?;
        Ok(n > 0)
    }

    pub fn delete_messages_after(&self, chat_id: &str, message_id: &str) -> Result<usize> {
        let conn = self.conn.lock().expect("db mutex poisoned");
        let target_rowid: Option<i64> = conn
            .query_row(
                "SELECT rowid FROM messages WHERE id = ?1 AND chat_id = ?2",
                params![message_id, chat_id],
                |r| r.get(0),
            )
            .optional()
            .map_err(db_err)?;
        if let Some(rowid) = target_rowid {
            let deleted = conn
                .execute(
                    "DELETE FROM messages WHERE chat_id = ?1 AND rowid > ?2",
                    params![chat_id, rowid],
                )
                .map_err(db_err)?;
            Ok(deleted)
        } else {
            Ok(0)
        }
    }

    pub fn delete_last_assistant_message(&self, chat_id: &str) -> Result<bool> {
        let conn = self.conn.lock().expect("db mutex poisoned");
        let last: Option<(i64, String)> = conn
            .query_row(
                "SELECT rowid, role FROM messages WHERE chat_id = ?1 ORDER BY rowid DESC LIMIT 1",
                params![chat_id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()
            .map_err(db_err)?;
        if let Some((rowid, role)) = last {
            if role == "assistant" {
                conn.execute("DELETE FROM messages WHERE rowid = ?1", params![rowid])
                    .map_err(db_err)?;
                return Ok(true);
            }
        }
        Ok(false)
    }

    // -----------------------------------------------------------------------
    // Downloads CRUD
    // -----------------------------------------------------------------------

    pub fn list_downloads(&self) -> Result<Vec<DownloadRecord>> {
        let conn = self.conn.lock().expect("db mutex poisoned");
        let mut stmt = conn
            .prepare(
                "SELECT id, model_id, hf_repo, files_json, status, bytes_downloaded,
                        bytes_total, error_message, created_at, updated_at
                 FROM downloads
                 ORDER BY created_at DESC",
            )
            .map_err(db_err)?;
        let rows = stmt
            .query_map([], map_download_row)
            .map_err(db_err)?
            .collect::<std::result::Result<Vec<_>, _>>()
            .map_err(db_err)?;
        Ok(rows)
    }

    pub fn get_download(&self, id: &str) -> Result<Option<DownloadRecord>> {
        let conn = self.conn.lock().expect("db mutex poisoned");
        conn.query_row(
            "SELECT id, model_id, hf_repo, files_json, status, bytes_downloaded,
                    bytes_total, error_message, created_at, updated_at
             FROM downloads WHERE id = ?1",
            params![id],
            map_download_row,
        )
        .optional()
        .map_err(db_err)
    }

    pub fn upsert_download(&self, d: &DownloadRecord) -> Result<()> {
        let conn = self.conn.lock().expect("db mutex poisoned");
        let files_json = serde_json::to_string(&d.files).unwrap_or_else(|_| "[]".into());
        conn.execute(
            "INSERT INTO downloads (
                id, model_id, hf_repo, files_json, status, bytes_downloaded,
                bytes_total, error_message, created_at, updated_at
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)
             ON CONFLICT(id) DO UPDATE SET
                model_id = excluded.model_id,
                hf_repo = excluded.hf_repo,
                files_json = excluded.files_json,
                status = excluded.status,
                bytes_downloaded = excluded.bytes_downloaded,
                bytes_total = excluded.bytes_total,
                error_message = excluded.error_message,
                updated_at = excluded.updated_at",
            params![
                d.id,
                d.model_id,
                d.hf_repo,
                files_json,
                d.status.as_str(),
                d.bytes_downloaded as i64,
                d.bytes_total as i64,
                d.error_message,
                d.created_at,
                d.updated_at,
            ],
        )
        .map_err(db_err)?;
        Ok(())
    }

    pub fn update_download_progress(
        &self,
        id: &str,
        status: DownloadStatus,
        bytes_downloaded: u64,
        bytes_total: u64,
        error_message: Option<&str>,
    ) -> Result<()> {
        let conn = self.conn.lock().expect("db mutex poisoned");
        conn.execute(
            "UPDATE downloads
             SET status = ?2, bytes_downloaded = ?3, bytes_total = ?4, error_message = ?5, updated_at = ?6
             WHERE id = ?1",
            params![
                id,
                status.as_str(),
                bytes_downloaded as i64,
                bytes_total as i64,
                error_message,
                chrono::Utc::now().to_rfc3339(),
            ],
        )
        .map_err(db_err)?;
        Ok(())
    }

    pub fn delete_download(&self, id: &str) -> Result<bool> {
        let conn = self.conn.lock().expect("db mutex poisoned");
        let n = conn
            .execute("DELETE FROM downloads WHERE id = ?1", params![id])
            .map_err(db_err)?;
        Ok(n > 0)
    }
}

fn map_model_row(row: &Row<'_>) -> rusqlite::Result<ModelRecord> {
    let split_json: Option<String> = row.get(6)?;
    let caps_json: String = row.get(14)?;
    let split_files: Vec<String> = split_json
        .as_deref()
        .and_then(|s| serde_json::from_str(s).ok())
        .unwrap_or_default();
    let capabilities: Vec<String> = serde_json::from_str(&caps_json).unwrap_or_default();
    let size_i64: i64 = row.get(8)?;
    let ctx_i64: Option<i64> = row.get(13)?;

    Ok(ModelRecord {
        id: row.get(0)?,
        display_name: row.get(1)?,
        source: row.get(2)?,
        hf_repo: row.get(3)?,
        hf_filename: row.get(4)?,
        file_path: row.get(5)?,
        split_files,
        mmproj_path: row.get(7)?,
        file_size_bytes: size_i64.max(0) as u64,
        sha256: row.get(9)?,
        architecture: row.get(10)?,
        parameter_label: row.get(11)?,
        quantization: row.get(12)?,
        context_length: ctx_i64.map(|v| v.max(0) as u32),
        capabilities,
        model_card_md: row.get(15)?,
        license: row.get(16)?,
        created_at: row.get(17)?,
    })
}

fn map_preset_row(row: &Row<'_>) -> rusqlite::Result<PresetRecord> {
    let params_json: String = row.get(4)?;
    let parameters: ModelParameters = serde_json::from_str(&params_json).unwrap_or_default();
    Ok(PresetRecord {
        id: row.get(0)?,
        base_model_id: row.get(1)?,
        system_prompt: row.get(2)?,
        template: row.get(3)?,
        parameters,
        modelfile_raw: row.get(5)?,
        created_at: row.get(6)?,
        updated_at: row.get(7)?,
    })
}

fn get_chat_with_conn(conn: &Connection, id: &str) -> Result<Option<ChatRecord>> {
    conn.query_row(
        "SELECT id, title, model_id, system_prompt, params_json, created_at, updated_at
         FROM chats WHERE id = ?1",
        params![id],
        map_chat_row,
    )
    .optional()
    .map_err(db_err)
}

fn map_chat_row(row: &Row<'_>) -> rusqlite::Result<ChatRecord> {
    let params_json: Option<String> = row.get(4)?;
    let params = params_json
        .as_deref()
        .and_then(|s| serde_json::from_str::<ModelParameters>(s).ok());
    Ok(ChatRecord {
        id: row.get(0)?,
        title: row.get(1)?,
        model_id: row.get(2)?,
        system_prompt: row.get(3)?,
        params,
        created_at: row.get(5)?,
        updated_at: row.get(6)?,
    })
}

fn map_message_row(row: &Row<'_>) -> rusqlite::Result<MessageRecord> {
    let images_json: Option<String> = row.get(5)?;
    let metrics_json: Option<String> = row.get(6)?;
    let images: Vec<String> = images_json
        .as_deref()
        .and_then(|s| serde_json::from_str(s).ok())
        .unwrap_or_default();
    let metrics = metrics_json
        .as_deref()
        .and_then(|s| serde_json::from_str::<MessageMetrics>(s).ok());
    Ok(MessageRecord {
        id: row.get(0)?,
        chat_id: row.get(1)?,
        role: row.get(2)?,
        content: row.get(3)?,
        reasoning: row.get(4)?,
        images,
        metrics,
        created_at: row.get(7)?,
    })
}

fn map_download_row(row: &Row<'_>) -> rusqlite::Result<DownloadRecord> {
    let files_json: String = row.get(3)?;
    let status_str: String = row.get(4)?;
    let files: Vec<DownloadFileSpec> = serde_json::from_str(&files_json).unwrap_or_default();
    let dl_i64: i64 = row.get(5)?;
    let tot_i64: i64 = row.get(6)?;
    Ok(DownloadRecord {
        id: row.get(0)?,
        model_id: row.get(1)?,
        hf_repo: row.get(2)?,
        files,
        status: DownloadStatus::parse_status(&status_str),
        bytes_downloaded: dl_i64.max(0) as u64,
        bytes_total: tot_i64.max(0) as u64,
        speed_bytes_per_sec: 0.0,
        eta_seconds: None,
        current_file: None,
        error_message: row.get(7)?,
        created_at: row.get(8)?,
        updated_at: row.get(9)?,
    })
}
