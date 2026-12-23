//! Durable metadata only. Reading this store never connects to an Agent.
use crate::model::{AgentKind, ExternalAgentProfile};
use rusqlite::{params, Connection, OptionalExtension, Transaction, TransactionBehavior};
use sha2::{Digest, Sha256};
use std::{collections::HashSet, path::Path, sync::Mutex, time::Duration};
use time::{format_description::well_known::Rfc3339, OffsetDateTime};

const MAX_ENTRIES: usize = 10_000;
const MAX_FIELD_BYTES: usize = 65_536;
const MAX_TITLE_CHARS: usize = 120;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct HistorySource {
    pub agent: AgentKind,
    pub invocation: String,
}

impl HistorySource {
    pub(crate) fn external(profile: &ExternalAgentProfile) -> Result<Self, String> {
        let bytes = serde_json::to_vec(&(&profile.command, &profile.args))
            .map_err(|error| error.to_string())?;
        Ok(Self {
            agent: AgentKind::External(profile.id),
            invocation: Sha256::digest(bytes)
                .iter()
                .map(|byte| format!("{byte:02x}"))
                .collect(),
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum EntryState {
    Listed,
    LocalOnly,
    NotSeen,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct StoredEntry {
    pub session_id: String,
    pub cwd: String,
    pub title: Option<String>,
    pub provider_updated_at: Option<String>,
    pub local_activity_at: Option<String>,
    pub state: EntryState,
    pub can_load: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct HistoryScope {
    pub source: HistorySource,
    pub cwd: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct HistoryRecord {
    pub source: HistorySource,
    pub entry: StoredEntry,
}

#[derive(Debug, Clone)]
pub(crate) struct HistoryPage {
    pub entries: Vec<HistoryRecord>,
    pub total: usize,
    pub revision: i64,
}

#[derive(Debug, Clone)]
pub(crate) struct ListedEntry {
    pub session_id: String,
    pub title: Option<String>,
    pub provider_updated_at: Option<String>,
}

#[derive(Debug, Clone, Default)]
pub(crate) enum Patch<T> {
    #[default]
    Missing,
    Null,
    Value(T),
}

#[derive(Debug, Clone, Default)]
pub(crate) struct InfoPatch {
    pub title: Patch<String>,
    pub provider_updated_at: Patch<String>,
}

#[derive(Debug, Clone)]
pub(crate) struct ScanToken {
    pub source: HistorySource,
    pub cwd: String,
    revision: i64,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum ScanOutcome {
    #[default]
    Never,
    Complete,
    Partial,
    Failed,
}
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct ScanSummary {
    pub checked_at: Option<String>,
    pub outcome: ScanOutcome,
    pub notice: Option<String>,
}

pub(crate) struct HistoryStore {
    connection: Mutex<Connection>,
}

fn error(value: impl std::fmt::Display) -> String {
    format!("Session history storage: {value}")
}
fn agent_key(source: &HistorySource) -> Result<String, String> {
    serde_json::to_string(&source.agent).map_err(error)
}
fn field(value: &str) -> Result<(), String> {
    if value.len() > MAX_FIELD_BYTES || value.contains('\0') {
        return Err(error("metadata field exceeds capacity or contains NUL"));
    }
    Ok(())
}
pub(crate) fn normalize_title(title: &str) -> String {
    let mut characters = title.chars().filter(|character| *character != '\0');
    let mut normalized: String = characters.by_ref().take(MAX_TITLE_CHARS).collect();
    if characters.next().is_some() {
        normalized.pop();
        normalized.push('…');
    }
    normalized
}
fn scope(source: &HistorySource, cwd: &str) -> Result<(), String> {
    field(&source.invocation)?;
    field(cwd)?;
    if source.invocation.is_empty() || !Path::new(cwd).is_absolute() {
        return Err(error("invalid connection identity or working directory"));
    }
    Ok(())
}
fn session_id(id: &str) -> Result<(), String> {
    field(id)?;
    if id.is_empty() {
        return Err(error("empty session ID"));
    }
    Ok(())
}
fn optional(value: &Option<String>) -> Result<(), String> {
    if let Some(value) = value {
        field(value)?;
    }
    Ok(())
}
fn revision(tx: &Transaction<'_>) -> rusqlite::Result<i64> {
    tx.query_row(
        "UPDATE history_clock SET revision = revision + 1 WHERE id = 1 RETURNING revision",
        [],
        |row| row.get(0),
    )
}
fn current(tx: &Transaction<'_>, token: &ScanToken) -> Result<bool, String> {
    let value: Option<i64> = tx
        .query_row(
            "SELECT revision FROM history_scans WHERE agent = ?1 AND invocation = ?2 AND cwd = ?3",
            params![
                agent_key(&token.source)?,
                token.source.invocation,
                token.cwd
            ],
            |r| r.get(0),
        )
        .optional()
        .map_err(error)?;
    Ok(value == Some(token.revision))
}
fn capacity(tx: &Transaction<'_>, source: &HistorySource, cwd: &str) -> Result<(), String> {
    let count: i64 = tx.query_row("SELECT count(*) FROM history_entries WHERE agent = ?1 AND invocation = ?2 AND cwd = ?3",
        params![agent_key(source)?, source.invocation, cwd], |r| r.get(0)).map_err(error)?;
    if count > MAX_ENTRIES as i64 {
        return Err(error(
            "metadata capacity exceeded for this Agent and directory",
        ));
    }
    Ok(())
}

fn read_records(connection: &Connection) -> Result<Vec<HistoryRecord>, String> {
    let mut statement = connection.prepare(
        "SELECT agent,invocation,session_id,cwd,title,provider_updated_at,local_activity_at,state,can_load
         FROM history_entries ORDER BY agent,invocation,cwd,session_id"
    ).map_err(error)?;
    let records = statement
        .query_map([], |row| {
            let agent: String = row.get(0)?;
            let agent = serde_json::from_str(&agent).map_err(|cause| {
                rusqlite::Error::FromSqlConversionFailure(
                    0,
                    rusqlite::types::Type::Text,
                    Box::new(cause),
                )
            })?;
            let state = match row.get::<_, i64>(7)? {
                0 => EntryState::Listed,
                1 => EntryState::LocalOnly,
                2 => EntryState::NotSeen,
                _ => return Err(rusqlite::Error::InvalidQuery),
            };
            Ok(HistoryRecord {
                source: HistorySource {
                    agent,
                    invocation: row.get(1)?,
                },
                entry: StoredEntry {
                    session_id: row.get(2)?,
                    cwd: row.get(3)?,
                    title: row.get(4)?,
                    provider_updated_at: row.get(5)?,
                    local_activity_at: row.get(6)?,
                    state,
                    can_load: row.get(8)?,
                },
            })
        })
        .map_err(error)?
        .collect::<Result<Vec<_>, _>>()
        .map_err(error);
    records
}

fn activity(entry: &StoredEntry) -> Option<OffsetDateTime> {
    [&entry.provider_updated_at, &entry.local_activity_at]
        .into_iter()
        .filter_map(|value| {
            value
                .as_deref()
                .and_then(|value| OffsetDateTime::parse(value, &Rfc3339).ok())
        })
        .max()
}
impl HistoryStore {
    pub fn open(path: &Path) -> Result<Self, String> {
        if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
            std::fs::create_dir_all(parent).map_err(error)?;
        }
        Self::initialize(Connection::open(path).map_err(error)?)
    }

    #[cfg(test)]
    pub fn memory() -> Result<Self, String> {
        Self::initialize(Connection::open_in_memory().map_err(error)?)
    }

    fn initialize(mut connection: Connection) -> Result<Self, String> {
        connection
            .busy_timeout(Duration::from_millis(250))
            .map_err(error)?;
        // Serialize schema initialization before reading the version.
        let tx = connection
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(error)?;
        let version: i64 = tx
            .pragma_query_value(None, "user_version", |row| row.get(0))
            .map_err(error)?;
        match version {
            0 => tx.execute_batch(
                "CREATE TABLE history_clock (id INTEGER PRIMARY KEY CHECK(id = 1), revision INTEGER NOT NULL);
                 INSERT INTO history_clock VALUES (1, 0);
                 CREATE TABLE history_scans (
                   agent TEXT NOT NULL, invocation TEXT NOT NULL, cwd TEXT NOT NULL, revision INTEGER NOT NULL,
                   checked_at TEXT, outcome INTEGER NOT NULL DEFAULT 0 CHECK(outcome IN (0,1,2,3)), notice TEXT,
                   PRIMARY KEY(agent, invocation, cwd));
                 CREATE TABLE history_entries (
                   agent TEXT NOT NULL, invocation TEXT NOT NULL, cwd TEXT NOT NULL, session_id TEXT NOT NULL,
                   title TEXT, provider_updated_at TEXT, local_activity_at TEXT,
                   state INTEGER NOT NULL CHECK(state IN (0,1,2)), can_load INTEGER CHECK(can_load IN (0,1)),
                   revision INTEGER NOT NULL,
                   PRIMARY KEY(agent, invocation, cwd, session_id));
                 PRAGMA user_version = 3;"
            ).map_err(error)?,
            1..=3 => {
                // Validate the expected schema before exposing a supposedly usable cache.
                tx.prepare("SELECT title, provider_updated_at, local_activity_at, state, can_load, revision FROM history_entries LIMIT 0").map_err(error)?;
                tx.prepare("SELECT revision,checked_at,outcome,notice FROM history_scans LIMIT 0").map_err(error)?;
                tx.query_row("SELECT revision FROM history_clock WHERE id = 1", [], |r| r.get::<_, i64>(0)).map_err(error)?;
                if version == 1 {
                    Self::migrate_titles(&tx)?;
                }
                if version < 3 {
                    Self::migrate_antigravity(&tx)?;
                    tx.pragma_update(None, "user_version", 3).map_err(error)?;
                }
            }
            _ => return Err(error(format!("unsupported schema version {version}"))),
        }
        tx.commit().map_err(error)?;
        Ok(Self {
            connection: Mutex::new(connection),
        })
    }

    fn migrate_antigravity(tx: &Transaction<'_>) -> Result<(), String> {
        // Only the original preset command may inherit the managed session namespace.
        let preset = ExternalAgentProfile::antigravity_preset();
        let target = HistorySource::external(&preset)?;
        let key = agent_key(&target)?;
        for table in ["history_entries", "history_scans"] {
            tx.execute(
                &format!(
                    "UPDATE {table} SET agent = ?1, invocation = ?2
                          WHERE agent = ?3 AND invocation = 'managed-antigravity-v1'"
                ),
                params![key, target.invocation, r#""antigravity""#],
            )
            .map_err(error)?;
        }
        Ok(())
    }

    fn migrate_titles(tx: &Transaction<'_>) -> Result<(), String> {
        // Version 1 already removed NULs, so both SQLite functions count Unicode
        // code points and use the same boundary as normalize_title.
        tx.execute(
            "UPDATE history_entries SET title = substr(title, 1, ?1 - 1) || '…'
             WHERE length(title) > ?1",
            [MAX_TITLE_CHARS as i64],
        )
        .map_err(error)?;
        Ok(())
    }

    pub fn current_revision(&self) -> Result<i64, String> {
        self.connection
            .lock()
            .map_err(error)?
            .query_row("SELECT revision FROM history_clock WHERE id=1", [], |row| {
                row.get(0)
            })
            .map_err(error)
    }

    /// The page includes every stored namespace and undated entries. Parsed instants
    /// preserve provider timezone and subsecond precision; stable identities break ties.
    pub fn page(&self, offset: usize, limit: usize) -> Result<HistoryPage, String> {
        if limit == 0 || limit > 200 {
            return Err(error("history page size must be between 1 and 200"));
        }
        let mut connection = self.connection.lock().map_err(error)?;
        let tx = connection.transaction().map_err(error)?;
        let revision = tx
            .query_row("SELECT revision FROM history_clock WHERE id=1", [], |row| {
                row.get(0)
            })
            .map_err(error)?;
        let mut entries = read_records(&tx)?;
        entries.sort_by(|a, b| {
            activity(&b.entry)
                .cmp(&activity(&a.entry))
                .then_with(|| a.source.agent.cmp(&b.source.agent))
                .then_with(|| a.source.invocation.cmp(&b.source.invocation))
                .then_with(|| a.entry.cwd.cmp(&b.entry.cwd))
                .then_with(|| a.entry.session_id.cmp(&b.entry.session_id))
        });
        let total = entries.len();
        let entries = entries.into_iter().skip(offset).take(limit).collect();
        tx.commit().map_err(error)?;
        Ok(HistoryPage {
            entries,
            total,
            revision,
        })
    }

    pub fn records(&self) -> Result<Vec<HistoryRecord>, String> {
        let connection = self.connection.lock().map_err(error)?;
        read_records(&connection)
    }

    /// Includes previously checked empty scopes as well as locally recorded scopes.
    pub fn scopes(&self) -> Result<Vec<HistoryScope>, String> {
        let connection = self.connection.lock().map_err(error)?;
        let mut statement = connection
            .prepare(
                "SELECT agent,invocation,cwd FROM history_entries UNION
             SELECT agent,invocation,cwd FROM history_scans ORDER BY agent,invocation,cwd",
            )
            .map_err(error)?;
        let records = statement
            .query_map([], |row| {
                let agent: String = row.get(0)?;
                let agent = serde_json::from_str(&agent).map_err(|cause| {
                    rusqlite::Error::FromSqlConversionFailure(
                        0,
                        rusqlite::types::Type::Text,
                        Box::new(cause),
                    )
                })?;
                Ok(HistoryScope {
                    source: HistorySource {
                        agent,
                        invocation: row.get(1)?,
                    },
                    cwd: row.get(2)?,
                })
            })
            .map_err(error)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(error);
        records
    }

    /// Explicit synchronization may prune an identity that no longer has a matching
    /// configured connection. Transport failures are never grounds for this operation.
    /// The caller owns scope admission; the token rejects superseded observations.
    pub fn prune_scope(&self, token: &ScanToken) -> Result<usize, String> {
        let mut connection = self.connection.lock().map_err(error)?;
        let tx = connection.transaction().map_err(error)?;
        if !current(&tx, token)? {
            return Err(error("history scope changed before pruning"));
        }
        let agent = agent_key(&token.source)?;
        let newer: bool = tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM history_entries WHERE agent=?1 AND invocation=?2 AND cwd=?3 AND revision>?4)",
            params![agent, token.source.invocation, token.cwd, token.revision], |row| row.get(0)
        ).map_err(error)?;
        if newer {
            return Err(error("history scope changed before pruning"));
        }
        let removed = tx
            .execute(
                "DELETE FROM history_entries WHERE agent=?1 AND invocation=?2 AND cwd=?3",
                params![agent, token.source.invocation, token.cwd],
            )
            .map_err(error)?;
        tx.execute(
            "DELETE FROM history_scans WHERE agent=?1 AND invocation=?2 AND cwd=?3",
            params![agent, token.source.invocation, token.cwd],
        )
        .map_err(error)?;
        revision(&tx).map_err(error)?;
        tx.commit().map_err(error)?;
        Ok(removed)
    }

    pub fn begin_scan(&self, source: &HistorySource, cwd: &str) -> Result<ScanToken, String> {
        scope(source, cwd)?;
        let mut connection = self.connection.lock().map_err(error)?;
        let tx = connection.transaction().map_err(error)?;
        let revision = revision(&tx).map_err(error)?;
        tx.execute("INSERT INTO history_scans (agent, invocation, cwd, revision) VALUES (?1, ?2, ?3, ?4) ON CONFLICT(agent, invocation, cwd) DO UPDATE SET revision=excluded.revision",
            params![agent_key(source)?, source.invocation, cwd, revision]).map_err(error)?;
        tx.commit().map_err(error)?;
        Ok(ScanToken {
            source: source.clone(),
            cwd: cwd.into(),
            revision,
        })
    }

    pub fn finish_scan(
        &self,
        token: &ScanToken,
        checked_at: &str,
        outcome: ScanOutcome,
        notice: Option<&str>,
    ) -> Result<bool, String> {
        field(checked_at)?;
        if let Some(notice) = notice {
            field(notice)?;
        }
        let outcome = match outcome {
            ScanOutcome::Never => return Err(error("a completed scan must have an outcome")),
            ScanOutcome::Complete => 1,
            ScanOutcome::Partial => 2,
            ScanOutcome::Failed => 3,
        };
        let mut connection = self.connection.lock().map_err(error)?;
        let tx = connection.transaction().map_err(error)?;
        if !current(&tx, token)? {
            return Ok(false);
        }
        tx.execute("UPDATE history_scans SET checked_at=?4,outcome=?5,notice=?6 WHERE agent=?1 AND invocation=?2 AND cwd=?3",
            params![agent_key(&token.source)?,token.source.invocation,token.cwd,checked_at,outcome,notice]).map_err(error)?;
        tx.commit().map_err(error)?;
        Ok(true)
    }

    pub fn scan_summary(&self, source: &HistorySource, cwd: &str) -> Result<ScanSummary, String> {
        scope(source, cwd)?;
        let connection = self.connection.lock().map_err(error)?;
        connection.query_row("SELECT checked_at,outcome,notice FROM history_scans WHERE agent=?1 AND invocation=?2 AND cwd=?3",
            params![agent_key(source)?,source.invocation,cwd], |row| {
                let outcome = match row.get::<_,i64>(1)? {
                    0 => ScanOutcome::Never, 1 => ScanOutcome::Complete,
                    2 => ScanOutcome::Partial, 3 => ScanOutcome::Failed,
                    _ => return Err(rusqlite::Error::InvalidQuery),
                };
                Ok(ScanSummary {checked_at:row.get(0)?,outcome,notice:row.get(2)?})
            }).optional().map_err(error).map(Option::unwrap_or_default)
    }

    /// Returns false when a newer scan superseded this result. Missing rows are
    /// only marked NotSeen, never treated as evidence of remote deletion.
    pub fn apply_listing(
        &self,
        token: &ScanToken,
        entries: &[ListedEntry],
        complete: bool,
        can_load: Option<bool>,
    ) -> Result<bool, String> {
        if entries.len() > MAX_ENTRIES {
            return Err(error("listing exceeds metadata capacity"));
        }
        let mut seen = HashSet::new();
        for entry in entries {
            session_id(&entry.session_id)?;
            optional(&entry.provider_updated_at)?;
            if !seen.insert(entry.session_id.as_str()) {
                return Err(error("duplicate session ID in listing"));
            }
        }
        let mut connection = self.connection.lock().map_err(error)?;
        let tx = connection.transaction().map_err(error)?;
        if !current(&tx, token)? {
            return Ok(false);
        }
        let agent = agent_key(&token.source)?;
        let next_revision = revision(&tx).map_err(error)?;
        if let Some(can_load) = can_load {
            // Initialize advertises a provider capability, including when list is
            // unsupported or omits a cached session. This is not session activity:
            // preserve row revisions so metadata and absence guards remain valid.
            tx.execute(
                "UPDATE history_entries SET can_load=?4 WHERE agent=?1 AND invocation=?2 AND cwd=?3",
                params![agent, token.source.invocation, token.cwd, can_load],
            ).map_err(error)?;
        }
        for entry in entries {
            let title = entry.title.as_deref().map(normalize_title);
            tx.execute(
                "INSERT INTO history_entries (agent, invocation, cwd, session_id, title, provider_updated_at, state, can_load, revision)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, 0, ?7, ?8)
                 ON CONFLICT(agent, invocation, cwd, session_id) DO UPDATE SET
                 title=coalesce(excluded.title, history_entries.title),
                 provider_updated_at=coalesce(excluded.provider_updated_at, history_entries.provider_updated_at),
                 state=0, can_load=coalesce(excluded.can_load, history_entries.can_load), revision=excluded.revision
                 WHERE history_entries.revision <= ?9",
                params![agent, token.source.invocation, token.cwd, entry.session_id, title, entry.provider_updated_at, can_load, next_revision, token.revision]
            ).map_err(error)?;
        }
        if complete {
            // Updated or newly created local rows (and the upserts above) have a
            // newer revision and cannot be marked absent by this older snapshot.
            tx.execute("UPDATE history_entries SET state=2, revision=?4 WHERE agent=?1 AND invocation=?2 AND cwd=?3 AND revision<=?5",
                params![agent, token.source.invocation, token.cwd, next_revision, token.revision]).map_err(error)?;
        }
        capacity(&tx, &token.source, &token.cwd)?;
        tx.commit().map_err(error)?;
        Ok(true)
    }

    /// Local lifecycle events preserve provider metadata already learned by sync.
    pub fn record_local(&self, source: &HistorySource, entry: &StoredEntry) -> Result<(), String> {
        scope(source, &entry.cwd)?;
        session_id(&entry.session_id)?;
        let title = entry.title.as_deref().map(normalize_title);
        optional(&entry.provider_updated_at)?;
        optional(&entry.local_activity_at)?;
        let mut connection = self.connection.lock().map_err(error)?;
        let tx = connection.transaction().map_err(error)?;
        let revision = revision(&tx).map_err(error)?;
        tx.execute("INSERT INTO history_entries VALUES (?1,?2,?3,?4,?5,?6,?7,1,?8,?9)
            ON CONFLICT(agent,invocation,cwd,session_id) DO UPDATE SET
            title=coalesce(history_entries.title,excluded.title),
            provider_updated_at=coalesce(history_entries.provider_updated_at,excluded.provider_updated_at),
            local_activity_at=coalesce(excluded.local_activity_at,history_entries.local_activity_at),
            can_load=coalesce(excluded.can_load,history_entries.can_load),
            state=CASE WHEN history_entries.state=2 THEN 1 ELSE history_entries.state END,
            revision=excluded.revision",
            params![agent_key(source)?, source.invocation, entry.cwd, entry.session_id, title, entry.provider_updated_at, entry.local_activity_at, entry.can_load, revision]).map_err(error)?;
        capacity(&tx, source, &entry.cwd)?;
        tx.commit().map_err(error)
    }

    /// Sparse ACP updates affect existing known sessions only. Explicit null and
    /// omission remain distinct, so title clearing never becomes a no-op.
    pub fn apply_info_patch(
        &self,
        source: &HistorySource,
        id: &str,
        cwd: &str,
        patch: InfoPatch,
    ) -> Result<bool, String> {
        scope(source, cwd)?;
        session_id(id)?;
        let title_patch = match patch.title {
            Patch::Value(title) => Patch::Value(normalize_title(&title)),
            patch => patch,
        };
        let (title_present, title) = patch_value(title_patch)?;
        let (time_present, time) = patch_value(patch.provider_updated_at)?;
        if !title_present && !time_present {
            return Ok(false);
        }
        let mut connection = self.connection.lock().map_err(error)?;
        let tx = connection.transaction().map_err(error)?;
        let revision = revision(&tx).map_err(error)?;
        let changed = tx
            .execute(
                "UPDATE history_entries SET title=CASE WHEN ?5 THEN ?6 ELSE title END,
            provider_updated_at=CASE WHEN ?7 THEN ?8 ELSE provider_updated_at END, revision=?9
            WHERE agent=?1 AND invocation=?2 AND cwd=?3 AND session_id=?4",
                params![
                    agent_key(source)?,
                    source.invocation,
                    cwd,
                    id,
                    title_present,
                    title,
                    time_present,
                    time,
                    revision
                ],
            )
            .map_err(error)?;
        tx.commit().map_err(error)?;
        Ok(changed != 0)
    }

    /// Successful replay is positive availability evidence even when list omitted
    /// the session. LocalOnly means locally observed, not exclusively Lens-created.
    pub fn mark_loaded(&self, token: &ScanToken, id: &str) -> Result<bool, String> {
        session_id(id)?;
        let mut connection = self.connection.lock().map_err(error)?;
        let tx = connection.transaction().map_err(error)?;
        if !current(&tx, token)? {
            return Ok(false);
        }
        let next_revision = revision(&tx).map_err(error)?;
        let changed = tx
            .execute(
                "UPDATE history_entries SET state=CASE WHEN state=2 THEN 1 ELSE state END,
             can_load=1, revision=?5 WHERE agent=?1 AND invocation=?2 AND cwd=?3 AND session_id=?4",
                params![
                    agent_key(&token.source)?,
                    token.source.invocation,
                    token.cwd,
                    id,
                    next_revision
                ],
            )
            .map_err(error)?;
        tx.commit().map_err(error)?;
        Ok(changed != 0)
    }

    #[cfg(test)]
    fn remove_confirmed(&self, token: &ScanToken, id: &str) -> Result<bool, String> {
        self.remove_confirmed_batch(token, &[id.to_owned()])
            .map(|count| count != 0)
    }

    /// Only IDs positively confirmed by the Agent may enter this operation. One
    /// transaction removes the batch and consumes the scan, including empty rows,
    /// preventing any delayed result carrying that token from recreating metadata.
    pub fn remove_confirmed_batch(
        &self,
        token: &ScanToken,
        ids: &[String],
    ) -> Result<usize, String> {
        for id in ids {
            session_id(id)?;
        }
        if ids.is_empty() {
            return Ok(0);
        }
        let mut connection = self.connection.lock().map_err(error)?;
        let tx = connection.transaction().map_err(error)?;
        if !current(&tx, token)? {
            return Ok(0);
        }
        let agent = agent_key(&token.source)?;
        let mut removed = 0;
        for id in ids.iter().collect::<HashSet<_>>() {
            removed += tx.execute(
                "DELETE FROM history_entries WHERE agent=?1 AND invocation=?2 AND cwd=?3 AND session_id=?4 AND revision<=?5",
                params![agent, token.source.invocation, token.cwd, id, token.revision]
            ).map_err(error)?;
        }
        let next_revision = revision(&tx).map_err(error)?;
        tx.execute(
            "UPDATE history_scans SET revision=?4 WHERE agent=?1 AND invocation=?2 AND cwd=?3",
            params![agent, token.source.invocation, token.cwd, next_revision],
        )
        .map_err(error)?;
        tx.commit().map_err(error)?;
        Ok(removed)
    }

    pub fn entries(&self, source: &HistorySource, cwd: &str) -> Result<Vec<StoredEntry>, String> {
        scope(source, cwd)?;
        let connection = self.connection.lock().map_err(error)?;
        let mut statement = connection.prepare("SELECT session_id,cwd,title,provider_updated_at,local_activity_at,state,can_load FROM history_entries WHERE agent=?1 AND invocation=?2 AND cwd=?3 ORDER BY session_id LIMIT ?4").map_err(error)?;
        let entries = statement
            .query_map(
                params![
                    agent_key(source)?,
                    source.invocation,
                    cwd,
                    MAX_ENTRIES as i64 + 1
                ],
                |row| {
                    let state = match row.get::<_, i64>(5)? {
                        0 => EntryState::Listed,
                        1 => EntryState::LocalOnly,
                        2 => EntryState::NotSeen,
                        _ => return Err(rusqlite::Error::InvalidQuery),
                    };
                    Ok(StoredEntry {
                        session_id: row.get(0)?,
                        cwd: row.get(1)?,
                        title: row.get(2)?,
                        provider_updated_at: row.get(3)?,
                        local_activity_at: row.get(4)?,
                        state,
                        can_load: row.get(6)?,
                    })
                },
            )
            .map_err(error)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(error)?;
        if entries.len() > MAX_ENTRIES {
            return Err(error("stored metadata exceeds capacity"));
        }
        Ok(entries)
    }
}

fn patch_value(patch: Patch<String>) -> Result<(bool, Option<String>), String> {
    match patch {
        Patch::Missing => Ok((false, None)),
        Patch::Null => Ok((true, None)),
        Patch::Value(value) => {
            field(&value)?;
            Ok((true, Some(value)))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn source() -> HistorySource {
        HistorySource {
            agent: AgentKind::Claude,
            invocation: "installed".into(),
        }
    }
    fn local(id: &str) -> StoredEntry {
        StoredEntry {
            session_id: id.into(),
            cwd: "/work".into(),
            title: Some("Local title".into()),
            provider_updated_at: None,
            local_activity_at: Some("2026-09-20T00:00:00Z".into()),
            state: EntryState::LocalOnly,
            can_load: None,
        }
    }
    fn listed(id: &str) -> ListedEntry {
        ListedEntry {
            session_id: id.into(),
            title: Some("Remote title".into()),
            provider_updated_at: Some("2026-09-21T00:00:00Z".into()),
        }
    }

    #[test]
    fn scope_capacity_does_not_limit_global_pages_and_failed_writes_roll_back() {
        let store = HistoryStore::memory().unwrap();
        {
            let connection = store.connection.lock().unwrap();
            connection.execute(
                "WITH RECURSIVE ids(id) AS (SELECT 1 UNION ALL SELECT id+1 FROM ids WHERE id<10000)
                 INSERT INTO history_entries(agent,invocation,cwd,session_id,state,revision)
                 SELECT ?1,?2,'/work',CAST(id AS TEXT),1,0 FROM ids",
                params![agent_key(&source()).unwrap(), source().invocation]
            ).unwrap();
        }
        assert!(store.record_local(&source(), &local("overflow")).is_err());
        let mut elsewhere = local("elsewhere");
        elsewhere.cwd = "/other".into();
        store.record_local(&source(), &elsewhere).unwrap();
        let page = store.page(10_000, 200).unwrap();
        assert_eq!(page.total, 10_001);
        assert_eq!(page.entries.len(), 1);
        assert_eq!(store.records().unwrap().len(), 10_001);
    }

    #[test]
    fn global_pages_include_old_namespaces_undated_and_precise_chronology() {
        let store = HistoryStore::memory().unwrap();
        let mut old = source();
        old.invocation = "old".into();
        let mut first = local("one");
        first.provider_updated_at = Some("2026-10-18T10:00:00.000000001+09:00".into());
        first.local_activity_at = None;
        store.record_local(&old, &first).unwrap();
        let mut second = local("two");
        second.cwd = "/other".into();
        second.provider_updated_at = Some("2026-10-18T01:00:00.000000002Z".into());
        second.local_activity_at = None;
        store.record_local(&source(), &second).unwrap();
        let mut undated = local("three");
        undated.provider_updated_at = Some("invalid".into());
        undated.local_activity_at = None;
        store.record_local(&source(), &undated).unwrap();
        let page = store.page(0, 2).unwrap();
        assert_eq!(page.total, 3);
        assert_eq!(page.revision, store.current_revision().unwrap());
        assert_eq!(
            page.entries
                .iter()
                .map(|row| row.entry.session_id.as_str())
                .collect::<Vec<_>>(),
            ["two", "one"]
        );
        assert_eq!(
            store.page(2, 2).unwrap().entries[0].entry.session_id,
            "three"
        );
        assert!(store.page(3, 2).unwrap().entries.is_empty());
        assert!(store.page(0, 0).is_err());
        assert!(store.page(0, 201).is_err());
        assert_eq!(store.records().unwrap().len(), 3);
    }

    #[test]
    fn scopes_union_local_rows_and_empty_scan_namespaces_without_duplicates() {
        let store = HistoryStore::memory().unwrap();
        store.record_local(&source(), &local("one")).unwrap();
        store.begin_scan(&source(), "/work").unwrap();
        store.begin_scan(&source(), "/empty").unwrap();
        let scopes = store.scopes().unwrap();
        assert_eq!(scopes.len(), 2);
        assert_eq!(scopes[0].cwd, "/empty");
        assert_eq!(scopes[1].cwd, "/work");
    }

    #[test]
    fn confirmed_batch_invalidates_scan_and_preserves_newer_local_rows() {
        let store = HistoryStore::memory().unwrap();
        for id in ["one", "two", "three"] {
            store.record_local(&source(), &local(id)).unwrap();
        }
        let token = store.begin_scan(&source(), "/work").unwrap();
        store.record_local(&source(), &local("three")).unwrap();
        assert_eq!(
            store
                .remove_confirmed_batch(
                    &token,
                    &["one".into(), "two".into(), "three".into(), "one".into()]
                )
                .unwrap(),
            2
        );
        assert_eq!(
            store.entries(&source(), "/work").unwrap()[0].session_id,
            "three"
        );
        assert!(!store
            .apply_listing(&token, &[listed("one")], true, None)
            .unwrap());
        let token = store.begin_scan(&source(), "/work").unwrap();
        assert_eq!(
            store
                .remove_confirmed_batch(&token, &["absent".into()])
                .unwrap(),
            0
        );
        assert!(!store
            .apply_listing(&token, &[listed("absent")], true, None)
            .unwrap());
    }

    #[test]
    fn obsolete_scope_pruning_rejects_stale_and_concurrently_changed_rows() {
        let store = HistoryStore::memory().unwrap();
        store.record_local(&source(), &local("one")).unwrap();
        let stale = store.begin_scan(&source(), "/work").unwrap();
        let current = store.begin_scan(&source(), "/work").unwrap();
        assert!(store.prune_scope(&stale).is_err());
        store.record_local(&source(), &local("one")).unwrap();
        assert!(store.prune_scope(&current).is_err());
        let token = store.begin_scan(&source(), "/work").unwrap();
        assert_eq!(store.prune_scope(&token).unwrap(), 1);
        assert!(store.scopes().unwrap().is_empty());
        assert!(!store
            .apply_listing(&token, &[listed("one")], true, None)
            .unwrap());
        let token = store.begin_scan(&source(), "/empty").unwrap();
        assert_eq!(store.prune_scope(&token).unwrap(), 0);
        assert!(store.scopes().unwrap().is_empty());
    }

    #[test]
    fn title_projection_is_utf8_safe_bounded_and_removes_nul() {
        let prefix = "\u{732b}".repeat(MAX_TITLE_CHARS - 1);
        let exact = format!("{prefix}🦀");
        assert_eq!(normalize_title(&exact), exact);
        let title = format!("{prefix}\0🦀a");
        let normalized = normalize_title(&title);
        assert_eq!(normalized, format!("{prefix}…"));
        assert_eq!(normalize_title(&normalized), normalized);
        assert_eq!(normalize_title("A\0B\0\u{732b}"), "AB\u{732b}");
        assert_eq!(normalize_title("\0"), "");
        assert_eq!(normalize_title("Exact title"), "Exact title");
        assert!(title.contains('\0'));
    }

    #[test]
    fn unrelated_oversized_provider_title_does_not_block_valid_session_listing() {
        let store = HistoryStore::memory().unwrap();
        store.record_local(&source(), &local("target")).unwrap();
        let token = store.begin_scan(&source(), "/work").unwrap();
        let title = "x".repeat(324_561);
        let entries = [
            listed("target"),
            ListedEntry {
                session_id: "unrelated".into(),
                title: Some(title.clone()),
                provider_updated_at: None,
            },
        ];
        assert!(store
            .apply_listing(&token, &entries, true, Some(true))
            .unwrap());
        let rows = store.entries(&source(), "/work").unwrap();
        assert_eq!(
            rows.iter()
                .find(|row| row.session_id == "target")
                .unwrap()
                .title
                .as_deref(),
            Some("Remote title")
        );
        assert_eq!(
            rows.iter()
                .find(|row| row.session_id == "unrelated")
                .unwrap()
                .title
                .as_deref(),
            Some(format!("{}…", "x".repeat(MAX_TITLE_CHARS - 1)).as_str())
        );
        assert_eq!(entries[1].title.as_ref().unwrap().len(), 324_561);
    }

    #[test]
    fn all_title_ingress_normalizes_without_changing_patch_or_identity_semantics() {
        let store = HistoryStore::memory().unwrap();
        let mut entry = local("one");
        entry.title = Some(format!("\0{}", "\u{732b}".repeat(MAX_FIELD_BYTES)));
        store.record_local(&source(), &entry).unwrap();
        let bounded = store.entries(&source(), "/work").unwrap()[0].title.clone();
        assert_eq!(
            bounded.as_deref(),
            Some(format!("{}…", "\u{732b}".repeat(MAX_TITLE_CHARS - 1)).as_str())
        );
        assert!(!store
            .apply_info_patch(&source(), "one", "/work", InfoPatch::default())
            .unwrap());
        assert_eq!(store.entries(&source(), "/work").unwrap()[0].title, bounded);
        store
            .apply_info_patch(
                &source(),
                "one",
                "/work",
                InfoPatch {
                    title: Patch::Value(format!("Updated\0{}", "a".repeat(MAX_FIELD_BYTES))),
                    provider_updated_at: Patch::Missing,
                },
            )
            .unwrap();
        let rows = store.entries(&source(), "/work").unwrap();
        assert_eq!(
            rows[0].title.as_ref().unwrap().chars().count(),
            MAX_TITLE_CHARS
        );
        assert!(rows[0].title.as_ref().unwrap().ends_with('…'));
        assert!(rows[0].title.as_ref().unwrap().starts_with("Updated"));
        store
            .apply_info_patch(
                &source(),
                "one",
                "/work",
                InfoPatch {
                    title: Patch::Null,
                    provider_updated_at: Patch::Missing,
                },
            )
            .unwrap();
        assert_eq!(store.entries(&source(), "/work").unwrap()[0].title, None);
        assert!(store
            .apply_info_patch(
                &source(),
                "one",
                "/work",
                InfoPatch {
                    title: Patch::Missing,
                    provider_updated_at: Patch::Value("bad\0time".into())
                }
            )
            .is_err());
        assert!(store
            .record_local(&source(), &local(&"x".repeat(MAX_FIELD_BYTES + 1)))
            .is_err());
    }

    #[test]
    fn migrates_managed_antigravity_sessions_and_scans_once() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("history.sqlite3");
        let store = HistoryStore::open(&path).unwrap();
        let entry = local("same-id");
        store.record_local(&source(), &entry).unwrap();
        drop(store);
        let db = Connection::open(&path).unwrap();
        db.execute_batch(
            r#"
            PRAGMA user_version = 2;
            INSERT INTO history_entries
                SELECT '"antigravity"', 'managed-antigravity-v1', cwd, session_id, title,
                       provider_updated_at, local_activity_at, state, can_load, revision
                FROM history_entries;
            INSERT INTO history_scans (agent, invocation, cwd, revision, checked_at)
                VALUES ('"antigravity"', 'managed-antigravity-v1', '/work', 1, 'before');
        "#,
        )
        .unwrap();
        drop(db);

        let mut config = crate::model::AppConfig::new("/work".into());
        let preset = ExternalAgentProfile::antigravity_preset();
        let agent = AgentKind::External(preset.id);
        let cli = crate::history_catalog::source(&config, agent).unwrap();
        config
            .external_agents
            .iter_mut()
            .find(|p| p.id == preset.id)
            .unwrap()
            .command = "/other".into();
        let edited = crate::history_catalog::source(&config, agent).unwrap();
        for _ in 0..2 {
            let store = HistoryStore::open(&path).unwrap();
            let expected = std::slice::from_ref(&entry);
            assert_eq!(store.entries(&cli, "/work").unwrap(), expected);
            assert_eq!(store.entries(&source(), "/work").unwrap(), expected);
            assert!(store.entries(&edited, "/work").unwrap().is_empty());
            assert_eq!(
                store
                    .scan_summary(&cli, "/work")
                    .unwrap()
                    .checked_at
                    .as_deref(),
                Some("before")
            );
        }
    }

    #[test]
    fn migrates_existing_titles_without_changing_other_metadata() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("history.sqlite3");
        let store = HistoryStore::open(&path).unwrap();
        let mut oversized = local("oversized");
        let short = local("short");
        let mut at_limit = local("at-limit");
        at_limit.title = Some("\u{732b}".repeat(MAX_TITLE_CHARS));
        let mut untitled = local("untitled");
        untitled.title = None;
        for entry in [&at_limit, &oversized, &short, &untitled] {
            store.record_local(&source(), entry).unwrap();
        }
        let revision = store.current_revision().unwrap();
        drop(store);

        let connection = Connection::open(&path).unwrap();
        connection.pragma_update(None, "user_version", 1).unwrap();
        connection
            .execute(
                "UPDATE history_entries SET title = ?1 WHERE session_id = 'oversized'",
                ["\u{732b}".repeat(20_000)],
            )
            .unwrap();
        drop(connection);

        oversized.title = Some(format!("{}…", "\u{732b}".repeat(MAX_TITLE_CHARS - 1)));
        for _ in 0..2 {
            let store = HistoryStore::open(&path).unwrap();
            assert_eq!(store.current_revision().unwrap(), revision);
            assert_eq!(
                store.entries(&source(), "/work").unwrap(),
                vec![
                    at_limit.clone(),
                    oversized.clone(),
                    short.clone(),
                    untitled.clone()
                ]
            );
            assert_eq!(
                store
                    .connection
                    .lock()
                    .unwrap()
                    .pragma_query_value(None, "user_version", |row| row.get::<_, i64>(0))
                    .unwrap(),
                3
            );
        }
    }

    #[test]
    fn reopen_retains_metadata_and_rejects_unknown_schema() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("history.sqlite3");
        HistoryStore::open(&path)
            .unwrap()
            .record_local(&source(), &local("one"))
            .unwrap();
        let reopened = HistoryStore::open(&path).unwrap();
        assert_eq!(
            reopened.entries(&source(), "/work").unwrap(),
            vec![local("one")]
        );
        drop(reopened);
        Connection::open(&path)
            .unwrap()
            .pragma_update(None, "user_version", 9)
            .unwrap();
        assert!(HistoryStore::open(&path)
            .err()
            .unwrap()
            .contains("unsupported schema"));
    }
    #[test]
    fn complete_and_partial_listings_preserve_concurrent_local_updates() {
        let store = HistoryStore::memory().unwrap();
        for id in ["old", "changed", "seen"] {
            store.record_local(&source(), &local(id)).unwrap();
        }
        let partial = store.begin_scan(&source(), "/work").unwrap();
        store
            .apply_listing(&partial, &[], false, Some(true))
            .unwrap();
        assert!(store
            .entries(&source(), "/work")
            .unwrap()
            .iter()
            .all(|e| e.state == EntryState::LocalOnly));
        let scan = store.begin_scan(&source(), "/work").unwrap();
        store
            .apply_info_patch(
                &source(),
                "changed",
                "/work",
                InfoPatch {
                    title: Patch::Value("Newer".into()),
                    ..Default::default()
                },
            )
            .unwrap();
        store.record_local(&source(), &local("created")).unwrap();
        store
            .apply_listing(
                &scan,
                &[listed("seen"), listed("changed")],
                true,
                Some(true),
            )
            .unwrap();
        let entries = store.entries(&source(), "/work").unwrap();
        let entry = |id: &str| entries.iter().find(|e| e.session_id == id).unwrap();
        assert_eq!(entry("old").state, EntryState::NotSeen);
        assert_eq!(entry("created").state, EntryState::LocalOnly);
        assert_eq!(entry("changed").title.as_deref(), Some("Newer"));
        assert_eq!(entry("seen").state, EntryState::Listed);
        assert_eq!(entry("seen").can_load, Some(true));
    }
    #[test]
    fn newer_scan_supersedes_old_results_and_physical_deletion_is_conditional() {
        let store = HistoryStore::memory().unwrap();
        store.record_local(&source(), &local("one")).unwrap();
        let old = store.begin_scan(&source(), "/work").unwrap();
        let current = store.begin_scan(&source(), "/work").unwrap();
        assert!(!store.apply_listing(&old, &[], true, None).unwrap());
        assert!(!store.remove_confirmed(&old, "one").unwrap());
        assert!(store.remove_confirmed(&current, "one").unwrap());
        assert!(store.entries(&source(), "/work").unwrap().is_empty());
        assert!(!store
            .apply_listing(&current, &[listed("one")], true, None)
            .unwrap());
        store.record_local(&source(), &local("one")).unwrap();
        assert!(!store.remove_confirmed(&current, "one").unwrap());
        assert_eq!(store.entries(&source(), "/work").unwrap().len(), 1);
    }
    #[test]
    fn scan_status_survives_reopen_and_rejects_stale_completion() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("history.sqlite3");
        let store = HistoryStore::open(&path).unwrap();
        assert_eq!(
            store.scan_summary(&source(), "/work").unwrap(),
            ScanSummary::default()
        );
        let old = store.begin_scan(&source(), "/work").unwrap();
        let current = store.begin_scan(&source(), "/work").unwrap();
        assert!(!store
            .finish_scan(&old, "old", ScanOutcome::Complete, None)
            .unwrap());
        assert!(store
            .finish_scan(&current, "now", ScanOutcome::Failed, Some("unavailable"))
            .unwrap());
        drop(store);
        assert_eq!(
            HistoryStore::open(&path)
                .unwrap()
                .scan_summary(&source(), "/work")
                .unwrap(),
            ScanSummary {
                checked_at: Some("now".into()),
                outcome: ScanOutcome::Failed,
                notice: Some("unavailable".into())
            }
        );
    }

    #[test]
    fn provider_capability_updates_complete_partial_and_empty_cached_listings() {
        for complete in [false, true] {
            for can_load in [false, true] {
                for with_entries in [false, true] {
                    let store = HistoryStore::memory().unwrap();
                    for id in ["retained", "returned", "concurrent"] {
                        let mut entry = local(id);
                        entry.can_load = Some(!can_load);
                        store.record_local(&source(), &entry).unwrap();
                    }
                    let token = store.begin_scan(&source(), "/work").unwrap();
                    store
                        .apply_info_patch(
                            &source(),
                            "concurrent",
                            "/work",
                            InfoPatch {
                                title: Patch::Value("New local title".into()),
                                ..Default::default()
                            },
                        )
                        .unwrap();
                    store
                        .record_local(&source(), &local("created-during-scan"))
                        .unwrap();
                    let entries = if with_entries {
                        vec![listed("returned")]
                    } else {
                        vec![]
                    };
                    store
                        .apply_listing(&token, &entries, complete, Some(can_load))
                        .unwrap();
                    let rows = store.entries(&source(), "/work").unwrap();
                    assert_eq!(rows.len(), 4);
                    assert!(rows.iter().all(|row| row.can_load == Some(can_load)));
                    let row = |id: &str| rows.iter().find(|row| row.session_id == id).unwrap();
                    let absent_state = if complete {
                        EntryState::NotSeen
                    } else {
                        EntryState::LocalOnly
                    };
                    assert_eq!(row("retained").state, absent_state);
                    assert_eq!(row("retained").title, local("retained").title);
                    assert_eq!(row("retained").provider_updated_at, None);
                    assert_eq!(
                        row("retained").local_activity_at,
                        local("retained").local_activity_at
                    );
                    assert_eq!(
                        row("returned").state,
                        if with_entries {
                            EntryState::Listed
                        } else {
                            absent_state
                        }
                    );
                    assert_eq!(row("concurrent").state, EntryState::LocalOnly);
                    assert_eq!(row("concurrent").title.as_deref(), Some("New local title"));
                    assert_eq!(row("concurrent").provider_updated_at, None);
                    assert_eq!(
                        row("concurrent").local_activity_at,
                        local("concurrent").local_activity_at
                    );
                    assert_eq!(row("created-during-scan").state, EntryState::LocalOnly);
                }
            }
        }
    }

    #[test]
    fn provider_capability_respects_scope_current_scan_and_unknown_value() {
        let store = HistoryStore::memory().unwrap();
        let base = source();
        let mut other_invocation = base.clone();
        other_invocation.invocation = "other".into();
        let mut other_agent = base.clone();
        other_agent.agent = AgentKind::Codex;
        let mut entry = local("one");
        entry.can_load = Some(true);
        for scope in [&base, &other_invocation, &other_agent] {
            store.record_local(scope, &entry).unwrap();
        }
        let mut elsewhere = entry.clone();
        elsewhere.cwd = "/elsewhere".into();
        store.record_local(&base, &elsewhere).unwrap();
        let old = store.begin_scan(&base, "/work").unwrap();
        let current = store.begin_scan(&base, "/work").unwrap();
        assert!(!store.apply_listing(&old, &[], false, Some(false)).unwrap());
        assert_eq!(
            store.entries(&base, "/work").unwrap()[0].can_load,
            Some(true)
        );
        store.apply_listing(&current, &[], false, None).unwrap();
        assert_eq!(
            store.entries(&base, "/work").unwrap()[0].can_load,
            Some(true)
        );
        store
            .apply_listing(&current, &[], false, Some(false))
            .unwrap();
        assert_eq!(
            store.entries(&base, "/work").unwrap()[0].can_load,
            Some(false)
        );
        assert_eq!(store.entries(&other_agent, "/work").unwrap()[0], entry);
        assert_eq!(store.entries(&other_invocation, "/work").unwrap()[0], entry);
        assert_eq!(store.entries(&base, "/elsewhere").unwrap()[0], elsewhere);
    }

    #[test]
    fn successful_load_reconciles_absence_without_changing_activity() {
        let store = HistoryStore::memory().unwrap();
        store.record_local(&source(), &local("one")).unwrap();
        let token = store.begin_scan(&source(), "/work").unwrap();
        store.apply_listing(&token, &[], true, Some(false)).unwrap();
        assert_eq!(
            store.entries(&source(), "/work").unwrap()[0].state,
            EntryState::NotSeen
        );
        assert!(store.mark_loaded(&token, "one").unwrap());
        let row = store.entries(&source(), "/work").unwrap().remove(0);
        assert_eq!(row.state, EntryState::LocalOnly);
        assert_eq!(row.can_load, Some(true));
        assert_eq!(row.local_activity_at, local("one").local_activity_at);
        assert_eq!(row.provider_updated_at, None);
        let next = store.begin_scan(&source(), "/work").unwrap();
        assert!(!store.mark_loaded(&token, "one").unwrap());
        store
            .apply_listing(&next, &[listed("one")], true, Some(true))
            .unwrap();
        assert!(store.mark_loaded(&next, "one").unwrap());
        assert_eq!(
            store.entries(&source(), "/work").unwrap()[0].state,
            EntryState::Listed
        );
    }

    #[test]
    fn sparse_patches_and_identity_scopes_are_independent() {
        let store = HistoryStore::memory().unwrap();
        let mut changed_source = source();
        changed_source.invocation = "different".into();
        let mut changed_agent = source();
        changed_agent.agent = AgentKind::Codex;
        for source in [source(), changed_source.clone(), changed_agent.clone()] {
            store.record_local(&source, &local("one")).unwrap();
        }
        let mut elsewhere = local("one");
        elsewhere.cwd = "/elsewhere".into();
        store.record_local(&source(), &elsewhere).unwrap();
        store
            .apply_info_patch(
                &source(),
                "one",
                "/work",
                InfoPatch {
                    title: Patch::Null,
                    provider_updated_at: Patch::Value("time".into()),
                },
            )
            .unwrap();
        let row = store.entries(&source(), "/work").unwrap().remove(0);
        assert_eq!(row.title, None);
        assert_eq!(row.provider_updated_at.as_deref(), Some("time"));
        assert_eq!(row.local_activity_at, local("one").local_activity_at);
        assert!(!store
            .apply_info_patch(&source(), "one", "/work", InfoPatch::default())
            .unwrap());
        assert_eq!(
            store.entries(&changed_source, "/work").unwrap(),
            vec![local("one")]
        );
        assert_eq!(
            store.entries(&changed_agent, "/work").unwrap(),
            vec![local("one")]
        );
        assert_eq!(
            store.entries(&source(), "/elsewhere").unwrap(),
            vec![elsewhere]
        );
    }
}
