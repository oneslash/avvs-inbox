use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result};
use keyring::Entry;
use parking_lot::Mutex;
use rand::Rng;
use rusqlite::types::Value;
use rusqlite::{params, params_from_iter, Connection, OptionalExtension};
use tauri::AppHandle;
use tauri::Manager;
use uuid::Uuid;

use crate::models::{
    ActiveProfile, Checkpoint, MessagePage, MessageQuery, MessageSource, NewMessage,
    SourceCapability, SourceCapabilityStatus, UnifiedMessage, UpsertCounts,
};
use crate::utils::now_rfc3339;

const KEYRING_SERVICE: &str = "aws-msg-tauri";
const KEYRING_USERNAME: &str = "db-key";
const SETTINGS_KEY_ACTIVE_PROFILE: &str = "active_profile";
const RAW_PAYLOAD_HISTORY_LIMIT: i64 = 20;

pub struct Store {
    conn: Mutex<Connection>,
}

impl Store {
    pub fn new(app: &AppHandle) -> Result<Self> {
        let app_dir = app
            .path()
            .app_data_dir()
            .context("failed to resolve app data directory")?;
        fs::create_dir_all(&app_dir)
            .with_context(|| format!("failed to create {}", app_dir.display()))?;

        let db_path = app_dir.join("aws_messages.db");
        let key_hex = load_or_create_db_key()?;
        let conn = match open_encrypted_connection(&db_path, &key_hex) {
            Ok(conn) => conn,
            Err(err) => {
                if db_path.exists() && should_recreate_db_from_error(&err) {
                    let backup_path = backup_unreadable_db(&db_path).with_context(|| {
                        format!(
                            "failed to move unreadable DB aside at {}",
                            db_path.display()
                        )
                    })?;
                    tracing::warn!(
                        "local DB at {} was unreadable and has been backed up to {}: {}",
                        db_path.display(),
                        backup_path.display(),
                        err
                    );
                    open_encrypted_connection(&db_path, &key_hex).with_context(|| {
                        format!(
                            "failed to recreate encrypted DB after backing up unreadable file at {}",
                            db_path.display()
                        )
                    })?
                } else {
                    return Err(err);
                }
            }
        };

        let store = Self {
            conn: Mutex::new(conn),
        };

        if let Err(err) = store.init_schema() {
            if db_path.exists() && should_recreate_db_from_error(&err) {
                {
                    let mut guard = store.conn.lock();
                    *guard = Connection::open_in_memory().context(
                        "failed to create temporary in-memory connection while repairing local store",
                    )?;
                }

                let backup_path = backup_unreadable_db(&db_path).with_context(|| {
                    format!(
                        "failed to move unreadable DB aside at {}",
                        db_path.display()
                    )
                })?;
                tracing::warn!(
                    "local DB at {} failed schema initialization and was backed up to {}: {}",
                    db_path.display(),
                    backup_path.display(),
                    err
                );

                let repaired_conn =
                    open_encrypted_connection(&db_path, &key_hex).with_context(|| {
                        format!(
                            "failed to recreate encrypted DB after schema init failure at {}",
                            db_path.display()
                        )
                    })?;
                {
                    let mut guard = store.conn.lock();
                    *guard = repaired_conn;
                }

                store.init_schema().with_context(|| {
                    format!(
                        "failed to initialize database schema after recreating {}",
                        db_path.display()
                    )
                })?;
            } else {
                return Err(err);
            }
        }

        Ok(store)
    }

    fn init_schema(&self) -> Result<()> {
        let mut conn = self.conn.lock();
        conn.execute_batch(
            r#"
            CREATE TABLE IF NOT EXISTS profiles (
              profile_name TEXT PRIMARY KEY,
              account_id TEXT NOT NULL,
              arn TEXT NOT NULL,
              default_region TEXT,
              last_validated_at TEXT NOT NULL,
              active INTEGER NOT NULL DEFAULT 0
            );

            CREATE TABLE IF NOT EXISTS messages (
              id TEXT PRIMARY KEY,
              profile_name TEXT NOT NULL,
              dedupe_key TEXT NOT NULL UNIQUE,
              source TEXT NOT NULL,
              source_message_id TEXT NOT NULL,
              title TEXT NOT NULL,
              body TEXT NOT NULL,
              severity TEXT NOT NULL,
              category TEXT NOT NULL,
              service TEXT,
              region TEXT,
              created_at TEXT NOT NULL,
              updated_at TEXT NOT NULL,
              first_seen_at TEXT NOT NULL,
              last_seen_at TEXT NOT NULL,
              is_read INTEGER NOT NULL DEFAULT 0,
              console_url TEXT
            );

            CREATE TABLE IF NOT EXISTS message_raw (
              id TEXT PRIMARY KEY,
              message_id TEXT NOT NULL,
              payload_json TEXT NOT NULL,
              fetched_at TEXT NOT NULL,
              FOREIGN KEY(message_id) REFERENCES messages(id)
            );

            CREATE TABLE IF NOT EXISTS sync_checkpoints (
              profile_name TEXT NOT NULL,
              source TEXT NOT NULL,
              region TEXT NOT NULL,
              checkpoint_ts TEXT NOT NULL,
              page_token TEXT,
              last_success_at TEXT NOT NULL,
              PRIMARY KEY(profile_name, source, region)
            );

            CREATE TABLE IF NOT EXISTS source_capabilities (
              profile_name TEXT NOT NULL,
              source TEXT NOT NULL,
              status TEXT NOT NULL,
              reason TEXT,
              last_checked_at TEXT NOT NULL,
              PRIMARY KEY(profile_name, source)
            );

            CREATE TABLE IF NOT EXISTS app_settings (
              key TEXT PRIMARY KEY,
              value TEXT NOT NULL
            );

            CREATE INDEX IF NOT EXISTS idx_messages_created_at ON messages(created_at DESC);
            CREATE INDEX IF NOT EXISTS idx_messages_source ON messages(source);
            CREATE INDEX IF NOT EXISTS idx_messages_region ON messages(region);
            CREATE INDEX IF NOT EXISTS idx_messages_is_read ON messages(is_read);
            CREATE INDEX IF NOT EXISTS idx_messages_profile_name ON messages(profile_name);
            CREATE INDEX IF NOT EXISTS idx_message_raw_message_fetched ON message_raw(message_id, fetched_at DESC);
            "#,
        )
        .context("failed to initialize database schema")?;
        ensure_messages_profile_column(&mut conn)?;
        Ok(())
    }

    pub fn set_active_profile(&self, profile: &ActiveProfile) -> Result<()> {
        let mut conn = self.conn.lock();
        let tx = conn
            .transaction()
            .context("failed to start profile transaction")?;

        tx.execute("UPDATE profiles SET active = 0", [])
            .context("failed to deactivate existing profiles")?;

        tx.execute(
            r#"
            INSERT INTO profiles(profile_name, account_id, arn, default_region, last_validated_at, active)
            VALUES (?1, ?2, ?3, ?4, ?5, 1)
            ON CONFLICT(profile_name) DO UPDATE SET
              account_id=excluded.account_id,
              arn=excluded.arn,
              default_region=excluded.default_region,
              last_validated_at=excluded.last_validated_at,
              active=1
            "#,
            params![
                profile.profile_name,
                profile.account_id,
                profile.arn,
                profile.default_region,
                profile.validated_at,
            ],
        )
        .context("failed to upsert active profile")?;

        tx.execute(
            r#"
            INSERT INTO app_settings(key, value)
            VALUES (?1, ?2)
            ON CONFLICT(key) DO UPDATE SET value=excluded.value
            "#,
            params![SETTINGS_KEY_ACTIVE_PROFILE, profile.profile_name],
        )
        .context("failed to store active profile setting")?;

        tx.commit()
            .context("failed to commit profile transaction")?;
        Ok(())
    }

    pub fn get_active_profile(&self) -> Result<Option<ActiveProfile>> {
        let conn = self.conn.lock();
        let profile = conn
            .query_row(
                r#"
                SELECT profile_name, account_id, arn, default_region, last_validated_at
                FROM profiles
                WHERE active = 1
                LIMIT 1
                "#,
                [],
                |row| {
                    Ok(ActiveProfile {
                        profile_name: row.get(0)?,
                        account_id: row.get(1)?,
                        arn: row.get(2)?,
                        default_region: row.get(3)?,
                        validated_at: row.get(4)?,
                    })
                },
            )
            .optional()
            .context("failed to query active profile")?;

        Ok(profile)
    }

    pub fn upsert_messages(
        &self,
        profile_name: &str,
        messages: &[NewMessage],
    ) -> Result<UpsertCounts> {
        let mut counts = UpsertCounts {
            inserted: 0,
            updated: 0,
            skipped: 0,
        };

        let now = now_rfc3339();
        let mut conn = self.conn.lock();
        let tx = conn
            .transaction()
            .context("failed to start message transaction")?;

        for message in messages {
            let existing: Option<(String, String, String, String)> = tx
                .query_row(
                    "SELECT id, updated_at, title, body FROM messages WHERE profile_name = ?1 AND dedupe_key = ?2",
                    params![profile_name, message.dedupe_key],
                    |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
                )
                .optional()
                .context("failed to query existing message")?;

            if let Some((id, updated_at, title, body)) = existing {
                if updated_at == message.updated_at
                    && title == message.title
                    && body == message.body
                {
                    tx.execute(
                        "UPDATE messages SET last_seen_at = ?1 WHERE id = ?2",
                        params![now, id],
                    )
                    .context("failed to update last_seen_at")?;
                    counts.skipped += 1;
                } else {
                    tx.execute(
                        r#"
                        UPDATE messages
                        SET source = ?1,
                            source_message_id = ?2,
                            title = ?3,
                            body = ?4,
                            severity = ?5,
                            category = ?6,
                            service = ?7,
                            region = ?8,
                            created_at = ?9,
                            updated_at = ?10,
                            last_seen_at = ?11,
                            console_url = ?12
                        WHERE id = ?13
                        "#,
                        params![
                            message.source.as_str(),
                            message.source_message_id,
                            message.title,
                            message.body,
                            message.severity,
                            message.category,
                            message.service,
                            message.region,
                            message.created_at,
                            message.updated_at,
                            now,
                            message.console_url,
                            id,
                        ],
                    )
                    .context("failed to update message")?;
                    counts.updated += 1;
                }

                if let Some(raw) = &message.payload_json {
                    let fetched_at = now_rfc3339();
                    store_raw_payload_snapshot(&tx, &id, raw, &fetched_at)
                        .context("failed to insert raw payload snapshot for existing message")?;
                }
            } else {
                let id = Uuid::new_v4().to_string();
                tx.execute(
                    r#"
                    INSERT INTO messages(
                      id, profile_name, dedupe_key, source, source_message_id, title, body, severity,
                      category, service, region, created_at, updated_at, first_seen_at,
                      last_seen_at, is_read, console_url
                    )
                    VALUES (
                      ?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8,
                      ?9, ?10, ?11, ?12, ?13, ?14,
                      ?14, 0, ?15
                    )
                    "#,
                    params![
                        id,
                        profile_name,
                        message.dedupe_key,
                        message.source.as_str(),
                        message.source_message_id,
                        message.title,
                        message.body,
                        message.severity,
                        message.category,
                        message.service,
                        message.region,
                        message.created_at,
                        message.updated_at,
                        now,
                        message.console_url,
                    ],
                )
                .context("failed to insert message")?;

                if let Some(raw) = &message.payload_json {
                    let fetched_at = now_rfc3339();
                    store_raw_payload_snapshot(&tx, &id, raw, &fetched_at)
                        .context("failed to insert raw payload snapshot")?;
                }

                counts.inserted += 1;
            }
        }

        tx.commit()
            .context("failed to commit message transaction")?;
        Ok(counts)
    }

    pub fn list_messages(&self, profile_name: &str, query: &MessageQuery) -> Result<MessagePage> {
        let conn = self.conn.lock();
        let (query_filters, mut where_params) = build_message_filters(query);
        let where_sql = format!("profile_name = ? AND {query_filters}");
        where_params.insert(0, Value::from(profile_name.to_string()));

        let count_sql = format!("SELECT COUNT(*) FROM messages WHERE {where_sql}");
        let total: i64 = conn
            .query_row(&count_sql, params_from_iter(where_params.clone()), |row| {
                row.get(0)
            })
            .context("failed to count messages")?;

        let page = query.page.max(1);
        let page_size = query.page_size.clamp(1, 200);
        let offset = ((page - 1) * page_size) as i64;

        let mut data_params = where_params;
        data_params.push(Value::Integer(page_size as i64));
        data_params.push(Value::Integer(offset));

        let data_sql = format!(
            r#"
            SELECT id, dedupe_key, source, source_message_id, title, body, severity, category,
                   service, region, created_at, updated_at, is_read, console_url
            FROM messages
            WHERE {where_sql}
            ORDER BY datetime(created_at) DESC
            LIMIT ? OFFSET ?
            "#
        );

        let mut stmt = conn
            .prepare(&data_sql)
            .context("failed to prepare message query")?;
        let rows = stmt
            .query_map(params_from_iter(data_params), row_to_message)
            .context("failed to fetch message rows")?;

        let mut items = Vec::new();
        for row in rows {
            items.push(row.context("failed to map message row")?);
        }

        Ok(MessagePage {
            items,
            total: total.max(0) as u64,
            page,
            page_size,
        })
    }

    pub fn get_message(&self, profile_name: &str, id: &str) -> Result<Option<UnifiedMessage>> {
        let conn = self.conn.lock();
        let message = conn
            .query_row(
                r#"
                SELECT id, dedupe_key, source, source_message_id, title, body, severity, category,
                       service, region, created_at, updated_at, is_read, console_url
                FROM messages
                WHERE id = ?1 AND profile_name = ?2
                LIMIT 1
                "#,
                params![id, profile_name],
                row_to_message,
            )
            .optional()
            .context("failed to get message by id")?;
        Ok(message)
    }

    pub fn set_message_read(&self, profile_name: &str, id: &str, read: bool) -> Result<()> {
        let conn = self.conn.lock();
        conn.execute(
            "UPDATE messages SET is_read = ?1 WHERE id = ?2 AND profile_name = ?3",
            params![if read { 1 } else { 0 }, id, profile_name],
        )
        .context("failed to update read flag")?;
        Ok(())
    }

    pub fn clear_cached_message_data(&self) -> Result<()> {
        let mut conn = self.conn.lock();
        let tx = conn
            .transaction()
            .context("failed to start cache reset transaction")?;

        tx.execute("DELETE FROM message_raw", [])
            .context("failed to clear raw message payloads")?;
        tx.execute("DELETE FROM messages", [])
            .context("failed to clear cached messages")?;
        tx.execute("DELETE FROM sync_checkpoints", [])
            .context("failed to clear sync checkpoints")?;
        tx.execute("DELETE FROM source_capabilities", [])
            .context("failed to clear source capabilities")?;

        tx.commit()
            .context("failed to commit cache reset transaction")?;
        Ok(())
    }

    pub fn set_source_capability(
        &self,
        profile_name: &str,
        source: MessageSource,
        status: SourceCapabilityStatus,
        reason: Option<String>,
    ) -> Result<()> {
        let conn = self.conn.lock();
        conn.execute(
            r#"
            INSERT INTO source_capabilities(profile_name, source, status, reason, last_checked_at)
            VALUES (?1, ?2, ?3, ?4, ?5)
            ON CONFLICT(profile_name, source) DO UPDATE SET
              status = excluded.status,
              reason = excluded.reason,
              last_checked_at = excluded.last_checked_at
            "#,
            params![
                profile_name,
                source.as_str(),
                status.as_str(),
                reason,
                now_rfc3339(),
            ],
        )
        .context("failed to set source capability")?;
        Ok(())
    }

    pub fn list_source_capabilities(&self, profile_name: &str) -> Result<Vec<SourceCapability>> {
        let conn = self.conn.lock();
        let mut stmt = conn
            .prepare(
                r#"
                SELECT source, status, reason, last_checked_at
                FROM source_capabilities
                WHERE profile_name = ?1
                "#,
            )
            .context("failed to prepare source capabilities query")?;

        let rows = stmt
            .query_map(params![profile_name], |row| {
                let source_raw: String = row.get(0)?;
                let status_raw: String = row.get(1)?;
                Ok(SourceCapability {
                    source: source_from_db(&source_raw),
                    status: SourceCapabilityStatus::from_str(&status_raw),
                    reason: row.get(2)?,
                    last_checked_at: row.get(3)?,
                })
            })
            .context("failed to query source capabilities")?;

        let mut items = Vec::new();
        for row in rows {
            items.push(row.context("failed to map source capability row")?);
        }
        Ok(items)
    }

    pub fn get_checkpoint(
        &self,
        profile: &str,
        source: &str,
        region: &str,
    ) -> Result<Option<Checkpoint>> {
        let conn = self.conn.lock();
        let checkpoint = conn
            .query_row(
                r#"
                SELECT checkpoint_ts
                FROM sync_checkpoints
                WHERE profile_name = ?1 AND source = ?2 AND region = ?3
                LIMIT 1
                "#,
                params![profile, source, region],
                |row| {
                    Ok(Checkpoint {
                        checkpoint_ts: row.get(0)?,
                    })
                },
            )
            .optional()
            .context("failed to get sync checkpoint")?;
        Ok(checkpoint)
    }

    pub fn set_checkpoint(
        &self,
        profile: &str,
        source: &str,
        region: &str,
        checkpoint_ts: &str,
        page_token: Option<String>,
    ) -> Result<()> {
        let conn = self.conn.lock();
        conn.execute(
            r#"
            INSERT INTO sync_checkpoints(profile_name, source, region, checkpoint_ts, page_token, last_success_at)
            VALUES (?1, ?2, ?3, ?4, ?5, ?6)
            ON CONFLICT(profile_name, source, region) DO UPDATE SET
              checkpoint_ts = excluded.checkpoint_ts,
              page_token = excluded.page_token,
              last_success_at = excluded.last_success_at
            "#,
            params![profile, source, region, checkpoint_ts, page_token, now_rfc3339()],
        )
        .context("failed to upsert sync checkpoint")?;
        Ok(())
    }

    pub fn get_setting(&self, key: &str) -> Result<Option<String>> {
        let conn = self.conn.lock();
        let value = conn
            .query_row(
                "SELECT value FROM app_settings WHERE key = ?1",
                params![key],
                |row| row.get(0),
            )
            .optional()
            .context("failed to get app setting")?;
        Ok(value)
    }

    pub fn set_setting(&self, key: &str, value: &str) -> Result<()> {
        let conn = self.conn.lock();
        conn.execute(
            r#"
            INSERT INTO app_settings(key, value)
            VALUES (?1, ?2)
            ON CONFLICT(key) DO UPDATE SET value = excluded.value
            "#,
            params![key, value],
        )
        .context("failed to set app setting")?;
        Ok(())
    }
}

fn row_to_message(row: &rusqlite::Row<'_>) -> rusqlite::Result<UnifiedMessage> {
    let source_raw: String = row.get(2)?;
    let is_read_raw: i64 = row.get(12)?;

    Ok(UnifiedMessage {
        id: row.get(0)?,
        dedupe_key: row.get(1)?,
        source: source_from_db(&source_raw),
        source_message_id: row.get(3)?,
        title: row.get(4)?,
        body: row.get(5)?,
        severity: row.get(6)?,
        category: row.get(7)?,
        service: row.get(8)?,
        region: row.get(9)?,
        created_at: row.get(10)?,
        updated_at: row.get(11)?,
        is_read: is_read_raw != 0,
        console_url: row.get(13)?,
    })
}

fn source_from_db(source: &str) -> MessageSource {
    match source {
        "health" => MessageSource::Health,
        "support" => MessageSource::Support,
        _ => MessageSource::Notifications,
    }
}

fn build_message_filters(query: &MessageQuery) -> (String, Vec<Value>) {
    let mut sql = String::from("1 = 1");
    let mut params = Vec::new();

    if let Some(values) = &query.sources {
        append_in_clause(&mut sql, "source", values, &mut params);
    }
    if let Some(values) = &query.severities {
        append_in_clause(&mut sql, "severity", values, &mut params);
    }
    if let Some(values) = &query.regions {
        append_in_clause(&mut sql, "region", values, &mut params);
    }
    if let Some(search) = query.search.as_ref().map(|value| value.trim()) {
        if !search.is_empty() {
            append_search_clause(&mut sql, search, &mut params);
        }
    }

    if let Some(from) = &query.from {
        sql.push_str(" AND datetime(created_at) >= datetime(?)");
        params.push(Value::from(from.clone()));
    }

    if let Some(to) = &query.to {
        sql.push_str(" AND datetime(created_at) <= datetime(?)");
        params.push(Value::from(to.clone()));
    }

    if query.unread_only.unwrap_or(false) {
        sql.push_str(" AND is_read = 0");
    }

    (sql, params)
}

fn append_in_clause(sql: &mut String, column: &str, values: &[String], params: &mut Vec<Value>) {
    if values.is_empty() {
        return;
    }

    sql.push_str(" AND ");
    sql.push_str(column);
    sql.push_str(" IN (");

    for (index, value) in values.iter().enumerate() {
        if index > 0 {
            sql.push_str(", ");
        }
        sql.push('?');
        params.push(Value::from(value.clone()));
    }

    sql.push(')');
}

fn append_search_clause(sql: &mut String, search: &str, params: &mut Vec<Value>) {
    let pattern = format!("%{}%", escape_like_pattern(&search.to_lowercase()));
    sql.push_str(
        " AND (LOWER(title) LIKE ? ESCAPE '\\' \
          OR LOWER(body) LIKE ? ESCAPE '\\' \
          OR LOWER(category) LIKE ? ESCAPE '\\' \
          OR LOWER(severity) LIKE ? ESCAPE '\\' \
          OR LOWER(COALESCE(service, '')) LIKE ? ESCAPE '\\' \
          OR LOWER(COALESCE(region, '')) LIKE ? ESCAPE '\\' \
          OR LOWER(source) LIKE ? ESCAPE '\\' \
          OR LOWER(source_message_id) LIKE ? ESCAPE '\\')",
    );

    for _ in 0..8 {
        params.push(Value::from(pattern.clone()));
    }
}

fn escape_like_pattern(input: &str) -> String {
    let mut escaped = String::with_capacity(input.len());
    for ch in input.chars() {
        if matches!(ch, '%' | '_' | '\\') {
            escaped.push('\\');
        }
        escaped.push(ch);
    }
    escaped
}

fn store_raw_payload_snapshot(
    tx: &rusqlite::Transaction<'_>,
    message_id: &str,
    payload_json: &str,
    fetched_at: &str,
) -> Result<()> {
    let latest_payload = tx
        .query_row(
            r#"
            SELECT payload_json
            FROM message_raw
            WHERE message_id = ?1
            ORDER BY datetime(fetched_at) DESC, rowid DESC
            LIMIT 1
            "#,
            params![message_id],
            |row| row.get::<_, String>(0),
        )
        .optional()
        .context("failed to read latest raw payload snapshot")?;

    if latest_payload.as_deref() == Some(payload_json) {
        return Ok(());
    }

    tx.execute(
        "INSERT INTO message_raw(id, message_id, payload_json, fetched_at) VALUES (?1, ?2, ?3, ?4)",
        params![
            Uuid::new_v4().to_string(),
            message_id,
            payload_json,
            fetched_at
        ],
    )
    .context("failed to insert raw payload snapshot")?;

    trim_raw_payload_history(tx, message_id, RAW_PAYLOAD_HISTORY_LIMIT)?;
    Ok(())
}

fn trim_raw_payload_history(
    tx: &rusqlite::Transaction<'_>,
    message_id: &str,
    keep_limit: i64,
) -> Result<()> {
    if keep_limit <= 0 {
        return Ok(());
    }

    tx.execute(
        r#"
        DELETE FROM message_raw
        WHERE message_id = ?1
          AND id NOT IN (
              SELECT id
              FROM message_raw
              WHERE message_id = ?1
              ORDER BY datetime(fetched_at) DESC, rowid DESC
              LIMIT ?2
          )
        "#,
        params![message_id, keep_limit],
    )
    .context("failed to trim raw payload history")?;
    Ok(())
}

fn ensure_messages_profile_column(conn: &mut Connection) -> Result<()> {
    let mut has_profile_name = false;
    let mut stmt = conn
        .prepare("PRAGMA table_info(messages)")
        .context("failed to inspect messages schema")?;
    let mut rows = stmt.query([]).context("failed to query messages schema")?;
    while let Some(row) = rows.next().context("failed to read messages schema row")? {
        let column_name: String = row
            .get(1)
            .context("failed to read messages schema column name")?;
        if column_name == "profile_name" {
            has_profile_name = true;
            break;
        }
    }
    drop(rows);
    drop(stmt);

    if !has_profile_name {
        conn.execute(
            "ALTER TABLE messages ADD COLUMN profile_name TEXT NOT NULL DEFAULT ''",
            [],
        )
        .context("failed to add profile_name to messages table")?;

        let fallback_profile = conn
            .query_row(
                "SELECT profile_name FROM profiles WHERE active = 1 LIMIT 1",
                [],
                |row| row.get::<_, String>(0),
            )
            .optional()
            .context("failed to resolve fallback profile for existing messages")?
            .unwrap_or_else(|| "legacy".to_string());

        conn.execute(
            "UPDATE messages SET profile_name = ?1 WHERE profile_name = ''",
            params![fallback_profile],
        )
        .context("failed to backfill profile_name for existing messages")?;
    }

    conn.execute(
        "CREATE INDEX IF NOT EXISTS idx_messages_profile_name ON messages(profile_name)",
        [],
    )
    .context("failed to ensure profile_name index on messages")?;

    Ok(())
}

fn load_or_create_db_key() -> Result<String> {
    let entry = Entry::new(KEYRING_SERVICE, KEYRING_USERNAME)
        .context("failed to initialize keyring entry")?;

    match entry.get_password() {
        Ok(existing) if is_valid_hex_key(&existing) => Ok(existing),
        Ok(_) => {
            let key_hex = generate_key_hex();
            entry
                .set_password(&key_hex)
                .context("failed to replace invalid encryption key in keychain")?;
            Ok(key_hex)
        }
        Err(_) => {
            let key_hex = generate_key_hex();
            entry
                .set_password(&key_hex)
                .context("failed to store encryption key in keychain")?;
            Ok(key_hex)
        }
    }
}

fn generate_key_hex() -> String {
    let mut bytes = [0_u8; 32];
    rand::rng().fill(&mut bytes);
    bytes.iter().map(|b| format!("{b:02x}")).collect::<String>()
}

fn is_valid_hex_key(value: &str) -> bool {
    value.len() == 64 && value.chars().all(|ch| ch.is_ascii_hexdigit())
}

fn should_recreate_db_from_error(err: &anyhow::Error) -> bool {
    let message = format!("{err:#}").to_ascii_lowercase();
    message.contains("not a database")
        || message.contains("file opened that is not a database file")
        || message.contains("file is encrypted or is not a database")
}

fn backup_unreadable_db(path: &Path) -> Result<PathBuf> {
    let timestamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis();
    let file_name = path
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("aws_messages.db");
    let backup_name = format!("{file_name}.unreadable-{timestamp}.bak");
    let backup_path = path
        .parent()
        .unwrap_or_else(|| Path::new("."))
        .join(backup_name);

    fs::rename(path, &backup_path).with_context(|| {
        format!(
            "failed to rename {} to {}",
            path.display(),
            backup_path.display()
        )
    })?;

    for suffix in ["-wal", "-shm"] {
        let sidecar = PathBuf::from(format!("{}{}", path.to_string_lossy(), suffix));
        if sidecar.exists() {
            fs::remove_file(&sidecar).with_context(|| {
                format!(
                    "failed to remove sidecar database file {}",
                    sidecar.display()
                )
            })?;
        }
    }

    Ok(backup_path)
}

fn open_encrypted_connection(path: &PathBuf, key_hex: &str) -> Result<Connection> {
    let conn =
        Connection::open(path).with_context(|| format!("failed to open {}", path.display()))?;
    let pragma = format!(
        "PRAGMA key = \"x'{}'\"; PRAGMA cipher_compatibility = 4; PRAGMA foreign_keys = ON;",
        key_hex
    );
    conn.execute_batch(&pragma)
        .context("failed to configure SQLCipher key")?;
    Ok(conn)
}

#[cfg(test)]
mod tests {
    use super::*;
    use rusqlite::Connection;

    #[test]
    fn build_message_filters_applies_search_pattern() {
        let query = MessageQuery {
            sources: None,
            severities: None,
            regions: None,
            search: Some("Health_100%".to_string()),
            from: None,
            to: None,
            unread_only: Some(false),
            page: 1,
            page_size: 30,
        };

        let (sql, params) = build_message_filters(&query);
        assert!(sql.contains("LOWER(title) LIKE ?"));
        assert!(sql.contains("LOWER(body) LIKE ?"));
        assert_eq!(params.len(), 8);
        let expected = Value::from("%health\\_100\\%%".to_string());
        for value in params {
            assert_eq!(value, expected);
        }
    }

    #[test]
    fn store_raw_payload_snapshot_skips_duplicate_payloads() -> Result<()> {
        let mut conn = Connection::open_in_memory().context("failed to open in-memory sqlite")?;
        conn.execute_batch(
            r#"
            CREATE TABLE message_raw (
              id TEXT PRIMARY KEY,
              message_id TEXT NOT NULL,
              payload_json TEXT NOT NULL,
              fetched_at TEXT NOT NULL
            );
            "#,
        )
        .context("failed to create message_raw table")?;

        let tx = conn.transaction().context("failed to start transaction")?;
        store_raw_payload_snapshot(&tx, "msg-1", r#"{"foo":"bar"}"#, "2026-01-01T00:00:00Z")?;
        store_raw_payload_snapshot(&tx, "msg-1", r#"{"foo":"bar"}"#, "2026-01-01T00:01:00Z")?;
        store_raw_payload_snapshot(&tx, "msg-1", r#"{"foo":"baz"}"#, "2026-01-01T00:02:00Z")?;
        tx.commit().context("failed to commit transaction")?;

        let count: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM message_raw WHERE message_id = 'msg-1'",
                [],
                |row| row.get(0),
            )
            .context("failed to count snapshots")?;
        assert_eq!(count, 2);
        Ok(())
    }

    #[test]
    fn trim_raw_payload_history_keeps_latest_limit() -> Result<()> {
        let mut conn = Connection::open_in_memory().context("failed to open in-memory sqlite")?;
        conn.execute_batch(
            r#"
            CREATE TABLE message_raw (
              id TEXT PRIMARY KEY,
              message_id TEXT NOT NULL,
              payload_json TEXT NOT NULL,
              fetched_at TEXT NOT NULL
            );
            "#,
        )
        .context("failed to create message_raw table")?;

        let tx = conn.transaction().context("failed to start transaction")?;
        for minute in 0..(RAW_PAYLOAD_HISTORY_LIMIT + 3) {
            let payload = format!(r#"{{"version":{minute}}}"#);
            let fetched_at = format!("2026-01-01T00:{minute:02}:00Z");
            store_raw_payload_snapshot(&tx, "msg-2", &payload, &fetched_at)?;
        }
        tx.commit().context("failed to commit transaction")?;

        let count: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM message_raw WHERE message_id = 'msg-2'",
                [],
                |row| row.get(0),
            )
            .context("failed to count retained snapshots")?;
        assert_eq!(count, RAW_PAYLOAD_HISTORY_LIMIT);

        let oldest_retained: String = conn
            .query_row(
                r#"
                SELECT payload_json
                FROM message_raw
                WHERE message_id = 'msg-2'
                ORDER BY datetime(fetched_at) ASC, id ASC
                LIMIT 1
                "#,
                [],
                |row| row.get(0),
            )
            .context("failed to query oldest retained payload")?;
        assert_eq!(oldest_retained, r#"{"version":3}"#);
        Ok(())
    }

    #[test]
    fn trim_raw_payload_history_keeps_last_insert_when_timestamps_tie() -> Result<()> {
        let mut conn = Connection::open_in_memory().context("failed to open in-memory sqlite")?;
        conn.execute_batch(
            r#"
            CREATE TABLE message_raw (
              id TEXT PRIMARY KEY,
              message_id TEXT NOT NULL,
              payload_json TEXT NOT NULL,
              fetched_at TEXT NOT NULL
            );
            "#,
        )
        .context("failed to create message_raw table")?;

        let tx = conn.transaction().context("failed to start transaction")?;
        let tied_timestamp = "2026-01-01T00:00:00Z";
        store_raw_payload_snapshot(&tx, "msg-3", r#"{"version":1}"#, tied_timestamp)?;
        store_raw_payload_snapshot(&tx, "msg-3", r#"{"version":2}"#, tied_timestamp)?;
        store_raw_payload_snapshot(&tx, "msg-3", r#"{"version":3}"#, tied_timestamp)?;
        trim_raw_payload_history(&tx, "msg-3", 1)?;
        tx.commit().context("failed to commit transaction")?;

        let retained: String = conn
            .query_row(
                "SELECT payload_json FROM message_raw WHERE message_id = 'msg-3' LIMIT 1",
                [],
                |row| row.get(0),
            )
            .context("failed to query retained payload")?;
        assert_eq!(retained, r#"{"version":3}"#);
        Ok(())
    }
}
