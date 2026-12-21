use std::collections::HashMap;
use std::path::{Path, PathBuf};

use chrono::Utc;
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::ai::{AiSettings, ProjectSummaryRecord};
use crate::diarization::{join_words, DialogueSegment, TimedWord};
use crate::error::{AppResult, MeetupError};
use crate::hardware::DevicePreference;
use crate::vocabulary::{default_profiles, VocabEntry, VocabProfile};

/// Decoding strategy preference.
#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum DecodeMode {
    #[default]
    Greedy,
    BeamSearch,
}

/// Application settings persisted locally in SQLite.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct AppSettings {
    pub models_dir: String,
    pub active_asr_model: Option<String>,
    pub active_vad_model: Option<String>,
    pub active_diarize_model: Option<String>,
    pub ffmpeg_path: Option<String>,
    pub diarization_enabled: bool,
    /// `None` = auto, `Some(2..=10)` = speaker count hint.
    pub speaker_count_hint: Option<u32>,
    pub device_preference: DevicePreference,
    pub cpu_threads: u32,
    pub unload_vram_after_run: bool,
    pub language: String,
    pub vad_threshold: f32,
    pub decode_mode: DecodeMode,
    pub vocab_boost_strength: f32,
}

impl Default for AppSettings {
    fn default() -> Self {
        let default_threads =
            std::thread::available_parallelism().map_or(4, std::num::NonZeroUsize::get);
        Self {
            models_dir: String::new(),
            active_asr_model: None,
            active_vad_model: None,
            active_diarize_model: None,
            ffmpeg_path: None,
            diarization_enabled: true,
            speaker_count_hint: None,
            device_preference: DevicePreference::Auto,
            cpu_threads: u32::try_from(default_threads.clamp(1, 16)).unwrap_or(4),
            unload_vram_after_run: true,
            language: "auto".to_string(),
            vad_threshold: 0.48,
            decode_mode: DecodeMode::Greedy,
            vocab_boost_strength: 0.65,
        }
    }
}

/// Summary row for the recent meetups list.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectSummary {
    pub id: String,
    pub title: String,
    pub media_path: String,
    pub duration_ms: i64,
    pub language: Option<String>,
    pub model_name: Option<String>,
    pub device_label: Option<String>,
    pub segment_count: i64,
    pub speaker_count: i64,
    #[serde(default)]
    pub extra_pass_count: i64,
    #[serde(default)]
    pub has_ai_summary: bool,
    pub created_at: i64,
    pub updated_at: i64,
}

/// Custom speaker display label and soft pastel palette index.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SpeakerMeta {
    pub speaker_id: i32,
    pub display_name: String,
    pub color_index: i32,
}

/// Additional STT hypothesis pass stored for multi-pass consensus & AI reconciliation.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct TranscriptPass {
    pub id: String,
    pub project_id: String,
    pub pass_number: i32,
    pub label: String,
    pub params_summary: String,
    pub segments: Vec<DialogueSegment>,
    pub created_at: i64,
}

/// Complete loaded meetup project with speakers, primary dialogue segments, extra passes, and AI summary.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectDetail {
    pub summary: ProjectSummary,
    pub speakers: Vec<SpeakerMeta>,
    pub segments: Vec<DialogueSegment>,
    #[serde(default)]
    pub passes: Vec<TranscriptPass>,
    #[serde(default)]
    pub ai_summary: Option<ProjectSummaryRecord>,
}

/// Cross-project FTS5 search hit.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SearchHit {
    pub project_id: String,
    pub project_title: String,
    pub segment_id: String,
    pub speaker_id: i32,
    pub start_ms: i64,
    pub snippet: String,
}

/// Local SQLite storage handle (`rusqlite` bundled + WAL + FTS5).
#[derive(Debug, Clone)]
pub struct Storage {
    db_path: PathBuf,
    default_models_dir: PathBuf,
}

/// Connection-private scratch rows: dropping an unfinished run leaves history intact.
pub(crate) struct StagedTranscriptPasses {
    conn: Connection,
    last_pass: i32,
}

impl StagedTranscriptPasses {
    pub(crate) fn push(
        &mut self,
        pass_number: i32,
        label: &str,
        params_summary: &str,
        segments: &[DialogueSegment],
    ) -> AppResult<()> {
        if self.last_pass.checked_add(1) != Some(pass_number) {
            return Err(MeetupError::InvalidInput("нарушен порядок прогонов".into()));
        }
        let json = serde_json::to_string(segments)?;
        self.conn.execute(
            "INSERT INTO temp.staged_passes (id, pass_number, label, params_summary, segments_json, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![Uuid::new_v4().to_string(), pass_number, label, params_summary, json, Utc::now().timestamp()],
        )?;
        self.last_pass = pass_number;
        Ok(())
    }

    pub(crate) fn publish(
        mut self,
        project_id: &str,
        expected_media_path: &str,
        total_passes: i32,
    ) -> AppResult<()> {
        if total_passes != self.last_pass {
            return Err(MeetupError::InvalidInput(
                "цепочка прогонов не завершена".into(),
            ));
        }
        let tx = self.conn.transaction()?;
        // Taking the write lock and checking the source are the same statement: a
        // concurrent relink/delete cannot publish recognition for the old recording.
        if tx.execute(
            "UPDATE projects SET updated_at = ?2 WHERE id = ?1 AND media_path = ?3",
            params![project_id, Utc::now().timestamp(), expected_media_path],
        )? != 1
        {
            return Err(MeetupError::InvalidInput(
                "источник записи изменился или проект удалён".into(),
            ));
        }
        // SQLite requires WHERE to disambiguate UPSERT following SELECT.
        tx.execute(
            "INSERT INTO transcript_passes (id, project_id, pass_number, label, params_summary, segments_json, created_at)
             SELECT id, ?1, pass_number, label, params_summary, segments_json, created_at
             FROM temp.staged_passes WHERE pass_number <= ?2
             ON CONFLICT(project_id, pass_number) DO UPDATE SET
                 label = excluded.label, params_summary = excluded.params_summary,
                 segments_json = excluded.segments_json, created_at = excluded.created_at",
            params![project_id, total_passes],
        )?;
        tx.execute(
            "DELETE FROM transcript_passes WHERE project_id = ?1 AND pass_number > ?2",
            params![project_id, total_passes],
        )?;
        tx.commit()?;
        Ok(())
    }
}

/// A saved position and optional short label within a recording.
#[derive(Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectBookmark {
    pub position_ms: i64,
    pub label: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TimedWordCorrection {
    pub segment_id: String,
    pub expected_text: String,
    pub word_index: usize,
    pub expected_word: String,
    pub replacement: String,
}

impl Storage {
    /// Open or initialize the SQLite database at `db_path` and apply migrations.
    ///
    /// # Errors
    /// Returns [`crate::error::MeetupError::Database`] if schema creation fails.
    pub fn open(
        db_path: impl AsRef<Path>,
        default_models_dir: impl AsRef<Path>,
    ) -> AppResult<Self> {
        let db_path = db_path.as_ref().to_path_buf();
        if let Some(parent) = db_path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let default_models_dir = default_models_dir.as_ref().to_path_buf();
        std::fs::create_dir_all(&default_models_dir)?;

        let storage = Self {
            db_path,
            default_models_dir,
        };
        storage.init_schema()?;
        storage.seed_defaults()?;
        Ok(storage)
    }

    fn connect(&self) -> AppResult<Connection> {
        let conn = Connection::open(&self.db_path)?;
        conn.pragma_update(None, "journal_mode", "WAL")?;
        conn.pragma_update(None, "foreign_keys", "ON")?;
        conn.pragma_update(None, "synchronous", "NORMAL")?;
        Ok(conn)
    }

    fn init_schema(&self) -> AppResult<()> {
        let conn = self.connect()?;
        conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS projects (
                id TEXT PRIMARY KEY,
                title TEXT NOT NULL,
                media_path TEXT NOT NULL,
                duration_ms INTEGER NOT NULL DEFAULT 0,
                language TEXT,
                model_name TEXT,
                device_label TEXT,
                created_at INTEGER NOT NULL,
                updated_at INTEGER NOT NULL
            );

            CREATE TABLE IF NOT EXISTS project_playback_positions (
                project_id TEXT PRIMARY KEY NOT NULL,
                position_ms INTEGER NOT NULL CHECK (position_ms > 0),
                FOREIGN KEY (project_id) REFERENCES projects(id) ON DELETE CASCADE
            );

            CREATE TABLE IF NOT EXISTS project_pins (
                project_id TEXT PRIMARY KEY NOT NULL,
                FOREIGN KEY (project_id) REFERENCES projects(id) ON DELETE CASCADE
            );

            CREATE TABLE IF NOT EXISTS project_bookmarks (
                project_id TEXT NOT NULL,
                position_ms INTEGER NOT NULL CHECK (position_ms >= 0),
                PRIMARY KEY (project_id, position_ms),
                FOREIGN KEY (project_id) REFERENCES projects(id) ON DELETE CASCADE
            );

            CREATE TABLE IF NOT EXISTS project_bookmark_labels (
                project_id TEXT NOT NULL,
                position_ms INTEGER NOT NULL,
                label TEXT NOT NULL,
                PRIMARY KEY (project_id, position_ms),
                FOREIGN KEY (project_id, position_ms)
                    REFERENCES project_bookmarks(project_id, position_ms) ON DELETE CASCADE
            );

            CREATE TABLE IF NOT EXISTS speakers (
                project_id TEXT NOT NULL,
                speaker_id INTEGER NOT NULL,
                display_name TEXT NOT NULL,
                color_index INTEGER NOT NULL DEFAULT 0,
                PRIMARY KEY (project_id, speaker_id),
                FOREIGN KEY (project_id) REFERENCES projects(id) ON DELETE CASCADE
            );

            CREATE TABLE IF NOT EXISTS segments (
                id TEXT PRIMARY KEY,
                project_id TEXT NOT NULL,
                seq_index INTEGER NOT NULL,
                speaker_id INTEGER NOT NULL,
                start_ms INTEGER NOT NULL,
                end_ms INTEGER NOT NULL,
                text TEXT NOT NULL,
                words_json TEXT NOT NULL,
                FOREIGN KEY (project_id) REFERENCES projects(id) ON DELETE CASCADE
            );

            CREATE INDEX IF NOT EXISTS idx_segments_project_seq
                ON segments (project_id, seq_index);

            CREATE VIRTUAL TABLE IF NOT EXISTS segments_fts USING fts5(
                project_id UNINDEXED,
                segment_id UNINDEXED,
                text,
                tokenize = 'unicode61'
            );

            CREATE TABLE IF NOT EXISTS vocab_profiles (
                id TEXT PRIMARY KEY,
                name TEXT NOT NULL,
                enabled INTEGER NOT NULL DEFAULT 0,
                entries_json TEXT NOT NULL,
                updated_at INTEGER NOT NULL
            );

            CREATE TABLE IF NOT EXISTS settings (
                key TEXT PRIMARY KEY,
                value_json TEXT NOT NULL
            );

            CREATE TABLE IF NOT EXISTS transcript_passes (
                id TEXT PRIMARY KEY,
                project_id TEXT NOT NULL,
                pass_number INTEGER NOT NULL,
                label TEXT NOT NULL,
                params_summary TEXT NOT NULL,
                segments_json TEXT NOT NULL,
                created_at INTEGER NOT NULL,
                UNIQUE (project_id, pass_number),
                FOREIGN KEY (project_id) REFERENCES projects(id) ON DELETE CASCADE
            );

            CREATE INDEX IF NOT EXISTS idx_transcript_passes_project
                ON transcript_passes (project_id, pass_number);

            CREATE TABLE IF NOT EXISTS project_summaries (
                project_id TEXT PRIMARY KEY,
                model_name TEXT NOT NULL,
                preset TEXT NOT NULL,
                include_extra_passes INTEGER NOT NULL DEFAULT 0,
                custom_instructions TEXT,
                content_md TEXT NOT NULL,
                created_at INTEGER NOT NULL,
                updated_at INTEGER NOT NULL,
                FOREIGN KEY (project_id) REFERENCES projects(id) ON DELETE CASCADE
            );",
        )?;
        Ok(())
    }

    /// Directory where unified `<meetup_name>.multipass.md` bundles are persisted.
    #[must_use]
    pub fn bundles_dir(&self) -> PathBuf {
        self.db_path
            .parent()
            .unwrap_or_else(|| Path::new("."))
            .join("bundles")
    }

    fn seed_defaults(&self) -> AppResult<()> {
        let conn = self.connect()?;
        let count: i64 =
            conn.query_row("SELECT COUNT(*) FROM vocab_profiles", [], |row| row.get(0))?;
        if count == 0 {
            let now = Utc::now().timestamp();
            for profile in default_profiles(now) {
                let entries_json = serde_json::to_string(&profile.entries)?;
                conn.execute(
                    "INSERT INTO vocab_profiles (id, name, enabled, entries_json, updated_at)
                     VALUES (?1, ?2, ?3, ?4, ?5)",
                    params![
                        profile.id,
                        profile.name,
                        i32::from(profile.enabled),
                        entries_json,
                        profile.updated_at,
                    ],
                )?;
            }
        }
        Ok(())
    }

    /// Load application settings, filling `models_dir` with the app-data default if empty.
    ///
    /// # Errors
    /// Returns an error if SQLite or JSON deserialization fails.
    pub fn load_settings(&self) -> AppResult<AppSettings> {
        let conn = self.connect()?;
        let raw: Option<String> = conn
            .query_row(
                "SELECT value_json FROM settings WHERE key = 'app_settings'",
                [],
                |row| row.get(0),
            )
            .optional()?;

        let mut settings = raw
            .as_deref()
            .map(serde_json::from_str::<AppSettings>)
            .transpose()?
            .unwrap_or_default();

        if settings.models_dir.trim().is_empty() {
            settings.models_dir = self.default_models_dir.to_string_lossy().into_owned();
        }
        Ok(settings)
    }

    /// Persist application settings.
    ///
    /// # Errors
    /// Returns an error if SQLite or JSON serialization fails.
    pub fn save_settings(&self, mut settings: AppSettings) -> AppResult<AppSettings> {
        let conn = self.connect()?;
        // Keep the default location implicit on disk: a copied portable profile immediately
        // finds its own data/models, even if the old machine/path still exists.
        let default_path = (Path::new(&settings.models_dir) == self.default_models_dir)
            .then(|| std::mem::take(&mut settings.models_dir));
        let json = serde_json::to_string(&settings)?;
        conn.execute(
            "INSERT INTO settings (key, value_json) VALUES ('app_settings', ?1)
             ON CONFLICT(key) DO UPDATE SET value_json = excluded.value_json",
            params![json],
        )?;
        if let Some(default_path) = default_path {
            settings.models_dir = default_path;
        }
        Ok(settings)
    }

    /// Load OpenAI-compatible AI provider settings (with optional empty `api_key`).
    ///
    /// # Errors
    /// Returns an error if SQLite query fails.
    pub fn load_ai_settings(&self) -> AppResult<AiSettings> {
        let conn = self.connect()?;
        let raw: Option<String> = conn
            .query_row(
                "SELECT value_json FROM settings WHERE key = 'ai_settings'",
                [],
                |row| row.get(0),
            )
            .optional()?;

        Ok(raw
            .as_deref()
            .map(serde_json::from_str::<AiSettings>)
            .transpose()?
            .unwrap_or_default())
    }

    /// Persist OpenAI-compatible AI provider settings.
    ///
    /// # Errors
    /// Returns an error if SQLite or JSON serialization fails.
    pub fn save_ai_settings(&self, settings: &AiSettings) -> AppResult<()> {
        let conn = self.connect()?;
        let json = serde_json::to_string(settings)?;
        conn.execute(
            "INSERT INTO settings (key, value_json) VALUES ('ai_settings', ?1)
             ON CONFLICT(key) DO UPDATE SET value_json = excluded.value_json",
            params![json],
        )?;
        Ok(())
    }

    /// Create or refresh a meetup project record for a local video/audio file.
    ///
    /// # Errors
    /// Returns an error if SQLite insertion fails.
    pub fn create_project(
        &self,
        title: &str,
        media_path: &str,
        duration_ms: i64,
        language: Option<&str>,
        model_name: Option<&str>,
        device_label: Option<&str>,
    ) -> AppResult<ProjectSummary> {
        let conn = self.connect()?;
        let id = Uuid::new_v4().to_string();
        let now = Utc::now().timestamp();
        conn.execute(
            "INSERT INTO projects (id, title, media_path, duration_ms, language, model_name, device_label, created_at, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
            params![
                id,
                title,
                media_path,
                duration_ms,
                language,
                model_name,
                device_label,
                now,
                now
            ],
        )?;

        Ok(ProjectSummary {
            id,
            title: title.to_string(),
            media_path: media_path.to_string(),
            duration_ms,
            language: language.map(str::to_string),
            model_name: model_name.map(str::to_string),
            device_label: device_label.map(str::to_string),
            segment_count: 0,
            speaker_count: 0,
            extra_pass_count: 0,
            has_ai_summary: false,
            created_at: now,
            updated_at: now,
        })
    }

    /// Update metadata of an existing project (duration, language, model, device).
    ///
    /// # Errors
    /// Returns an error if the update query fails.
    pub fn update_project_meta(
        &self,
        project_id: &str,
        duration_ms: Option<i64>,
        language: Option<&str>,
        model_name: Option<&str>,
        device_label: Option<&str>,
    ) -> AppResult<()> {
        let conn = self.connect()?;
        let now = Utc::now().timestamp();
        conn.execute(
            "UPDATE projects
             SET duration_ms = COALESCE(?2, duration_ms),
                 language = COALESCE(?3, language),
                 model_name = COALESCE(?4, model_name),
                 device_label = COALESCE(?5, device_label),
                 updated_at = ?6
             WHERE id = ?1",
            params![
                project_id,
                duration_ms,
                language,
                model_name,
                device_label,
                now
            ],
        )?;
        Ok(())
    }

    /// Replace all transcript segments for a project and sync FTS5 + default speaker labels.
    ///
    /// # Errors
    /// Returns an error if the transaction fails.
    pub fn save_project_segments(
        &self,
        project_id: &str,
        segments: &[DialogueSegment],
    ) -> AppResult<()> {
        let mut conn = self.connect()?;
        let tx = conn.transaction()?;

        tx.execute(
            "DELETE FROM segments WHERE project_id = ?1",
            params![project_id],
        )?;
        tx.execute(
            "DELETE FROM segments_fts WHERE project_id = ?1",
            params![project_id],
        )?;

        let mut seen_speakers: Vec<i32> = Vec::new();
        {
            let mut insert_seg = tx.prepare(
                "INSERT INTO segments (id, project_id, seq_index, speaker_id, start_ms, end_ms, text, words_json)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            )?;
            let mut insert_fts = tx.prepare(
                "INSERT INTO segments_fts (project_id, segment_id, text) VALUES (?1, ?2, ?3)",
            )?;

            for (seq, seg) in (0_i64..).zip(segments) {
                let words_json = serde_json::to_string(&seg.words)?;
                insert_seg.execute(params![
                    seg.id,
                    project_id,
                    seq,
                    seg.speaker_id,
                    seg.start_ms,
                    seg.end_ms,
                    seg.text,
                    words_json,
                ])?;
                insert_fts.execute(params![project_id, seg.id, seg.text])?;
                if !seen_speakers.contains(&seg.speaker_id) {
                    seen_speakers.push(seg.speaker_id);
                }
            }
        }

        seen_speakers.sort_unstable();
        for (color, speaker_id) in (0_i32..6).cycle().zip(seen_speakers) {
            let label = format!("спикер {speaker_id}");
            tx.execute(
                "INSERT OR IGNORE INTO speakers (project_id, speaker_id, display_name, color_index)
                 VALUES (?1, ?2, ?3, ?4)",
                params![project_id, speaker_id, label, color],
            )?;
        }

        let now = Utc::now().timestamp();
        tx.execute(
            "UPDATE projects SET updated_at = ?2 WHERE id = ?1",
            params![project_id, now],
        )?;

        tx.commit()?;
        Ok(())
    }

    /// List recent meetup projects ordered by latest update.
    ///
    /// # Errors
    /// Returns an error if the query fails.
    pub fn list_projects(&self) -> AppResult<Vec<ProjectSummary>> {
        let conn = self.connect()?;
        let mut stmt = conn.prepare(
            "SELECT p.id, p.title, p.media_path, p.duration_ms, p.language, p.model_name,
                    p.device_label, p.created_at, p.updated_at,
                    (SELECT COUNT(*) FROM segments s WHERE s.project_id = p.id) AS seg_count,
                    (SELECT COUNT(*) FROM speakers sp WHERE sp.project_id = p.id) AS spk_count,
                    (SELECT COUNT(*) FROM transcript_passes tp WHERE tp.project_id = p.id) AS pass_count,
                    EXISTS(SELECT 1 FROM project_summaries ps WHERE ps.project_id = p.id) AS has_summary
             FROM projects p
             ORDER BY p.updated_at DESC",
        )?;

        let rows = stmt.query_map([], |row| {
            Ok(ProjectSummary {
                id: row.get(0)?,
                title: row.get(1)?,
                media_path: row.get(2)?,
                duration_ms: row.get(3)?,
                language: row.get(4)?,
                model_name: row.get(5)?,
                device_label: row.get(6)?,
                created_at: row.get(7)?,
                updated_at: row.get(8)?,
                segment_count: row.get(9)?,
                speaker_count: row.get(10)?,
                extra_pass_count: row.get(11)?,
                has_ai_summary: row.get::<_, i32>(12)? != 0,
            })
        })?;

        let mut projects = Vec::new();
        for row in rows {
            projects.push(row?);
        }
        Ok(projects)
    }

    /// Fetch a complete meetup project with speakers and time-synced segments.
    ///
    /// # Errors
    /// Returns an error if the database query or JSON parsing fails.
    pub fn get_project(&self, project_id: &str) -> AppResult<Option<ProjectDetail>> {
        self.read_snapshot(|conn| Self::read_project_detail(conn, project_id))
    }

    fn read_snapshot<T>(&self, read: impl FnOnce(&Connection) -> AppResult<T>) -> AppResult<T> {
        let mut connection = self.connect()?;
        // A deferred transaction retains the first read snapshot without taking a write lock.
        let transaction = connection.transaction()?;
        let result = read(&transaction)?;
        transaction.commit()?;
        Ok(result)
    }

    fn read_project_detail(
        conn: &Connection,
        project_id: &str,
    ) -> AppResult<Option<ProjectDetail>> {
        let summary = conn
            .query_row(
                "SELECT p.id, p.title, p.media_path, p.duration_ms, p.language, p.model_name,
                        p.device_label, p.created_at, p.updated_at,
                        (SELECT COUNT(*) FROM segments s WHERE s.project_id = p.id) AS seg_count,
                        (SELECT COUNT(*) FROM speakers sp WHERE sp.project_id = p.id) AS spk_count,
                        (SELECT COUNT(*) FROM transcript_passes tp WHERE tp.project_id = p.id) AS pass_count,
                        EXISTS(SELECT 1 FROM project_summaries ps WHERE ps.project_id = p.id) AS has_summary
                 FROM projects p
                 WHERE p.id = ?1",
                params![project_id],
                |row| {
                    Ok(ProjectSummary {
                        id: row.get(0)?,
                        title: row.get(1)?,
                        media_path: row.get(2)?,
                        duration_ms: row.get(3)?,
                        language: row.get(4)?,
                        model_name: row.get(5)?,
                        device_label: row.get(6)?,
                        created_at: row.get(7)?,
                        updated_at: row.get(8)?,
                        segment_count: row.get(9)?,
                        speaker_count: row.get(10)?,
                        extra_pass_count: row.get(11)?,
                        has_ai_summary: row.get::<_, i32>(12)? != 0,
                    })
                },
            )
            .optional()?;

        let Some(summary) = summary else {
            return Ok(None);
        };

        let mut spk_stmt = conn.prepare(
            "SELECT speaker_id, display_name, color_index
             FROM speakers
             WHERE project_id = ?1
             ORDER BY speaker_id ASC",
        )?;
        let speakers: Vec<SpeakerMeta> = spk_stmt
            .query_map(params![project_id], |row| {
                Ok(SpeakerMeta {
                    speaker_id: row.get(0)?,
                    display_name: row.get(1)?,
                    color_index: row.get(2)?,
                })
            })?
            .collect::<Result<_, _>>()?;

        let mut seg_stmt = conn.prepare(
            "SELECT id, speaker_id, start_ms, end_ms, text, words_json
             FROM segments
             WHERE project_id = ?1
             ORDER BY seq_index ASC",
        )?;
        let raw_segments = seg_stmt.query_map(params![project_id], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, i32>(1)?,
                row.get::<_, i64>(2)?,
                row.get::<_, i64>(3)?,
                row.get::<_, String>(4)?,
                row.get::<_, String>(5)?,
            ))
        })?;

        let mut segments =
            Vec::with_capacity(usize::try_from(summary.segment_count.max(0)).unwrap_or(0));
        for row in raw_segments {
            let (id, speaker_id, start_ms, end_ms, text, words_json) = row?;
            let words: Vec<TimedWord> = serde_json::from_str(&words_json)?;
            segments.push(DialogueSegment {
                id,
                speaker_id,
                start_ms,
                end_ms,
                text,
                words,
            });
        }

        let passes = Self::query_transcript_passes(conn, project_id)?;
        let ai_summary = Self::query_project_summary(conn, project_id)?;

        Ok(Some(ProjectDetail {
            summary,
            speakers,
            segments,
            passes,
            ai_summary,
        }))
    }

    /// Rename a speaker inside a meetup project (e.g. `спикер 1` -> `Алексей`).
    ///
    /// # Errors
    /// Returns an error if the SQLite update fails.
    pub fn rename_speaker(
        &self,
        project_id: &str,
        speaker_id: i32,
        display_name: &str,
    ) -> AppResult<()> {
        let conn = self.connect()?;
        let trimmed = display_name.trim();
        let final_name = if trimmed.is_empty() {
            format!("спикер {speaker_id}")
        } else {
            trimmed.to_string()
        };
        let color = (speaker_id - 1).rem_euclid(6);
        conn.execute(
            "INSERT INTO speakers (project_id, speaker_id, display_name, color_index)
             VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT(project_id, speaker_id) DO UPDATE SET display_name = excluded.display_name",
            params![project_id, speaker_id, final_name, color],
        )?;
        Ok(())
    }

    /// Reassign a single primary-transcript segment to a speaker in the same project.
    ///
    /// # Errors
    /// Returns an error if the segment or speaker is missing, the assignment is stale,
    /// or the existing word timing data cannot be read.
    pub fn reassign_segment_speaker(
        &self,
        project_id: &str,
        segment_id: &str,
        expected_speaker_id: i32,
        speaker_id: i32,
    ) -> AppResult<DialogueSegment> {
        let mut conn = self.connect()?;
        let transaction =
            conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;

        let belongs_to_project: bool = transaction.query_row(
            "SELECT EXISTS(SELECT 1 FROM speakers WHERE project_id = ?1 AND speaker_id = ?2)",
            params![project_id, speaker_id],
            |row| row.get(0),
        )?;
        if !belongs_to_project {
            return Err(MeetupError::InvalidInput(
                "спикер не найден в проекте".to_string(),
            ));
        }

        let (start_ms, end_ms, text, words_json): (i64, i64, String, String) = transaction
            .query_row(
                "SELECT start_ms, end_ms, text, words_json FROM segments
                 WHERE id = ?1 AND project_id = ?2 AND speaker_id = ?3",
                params![segment_id, project_id, expected_speaker_id],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
            )
            .optional()?
            .ok_or_else(|| {
                MeetupError::InvalidInput("реплика изменилась или недоступна".to_string())
            })?;

        let mut words: Vec<TimedWord> = serde_json::from_str(&words_json)?;
        for word in &mut words {
            word.speaker_id = speaker_id;
        }
        let updated_words = serde_json::to_string(&words)?;
        transaction.execute(
            "UPDATE segments SET speaker_id = ?3, words_json = ?4
             WHERE id = ?1 AND project_id = ?2",
            params![segment_id, project_id, speaker_id, updated_words],
        )?;
        transaction.commit()?;

        Ok(DialogueSegment {
            id: segment_id.to_string(),
            speaker_id,
            start_ms,
            end_ms,
            text,
            words,
        })
    }

    /// Correct one timed word without changing its time or speaker assignment.
    ///
    /// # Errors
    /// Returns an error if the requested word is stale, invalid, or has no timing data.
    pub fn correct_timed_word(
        &self,
        project_id: &str,
        correction: &TimedWordCorrection,
    ) -> AppResult<DialogueSegment> {
        let replacement = correction.replacement.trim();
        if replacement.is_empty()
            || replacement.chars().nth(80).is_some()
            || replacement
                .chars()
                .any(|character| character.is_whitespace() || character.is_control())
        {
            return Err(MeetupError::InvalidInput(
                "введите одно слово без пробелов, не длиннее 80 символов".to_string(),
            ));
        }

        let mut conn = self.connect()?;
        let transaction =
            conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        let (id, speaker_id, start_ms, end_ms, words_json): (String, i32, i64, i64, String) =
            transaction
                .query_row(
                    "SELECT id, speaker_id, start_ms, end_ms, words_json FROM segments
                 WHERE id = ?1 AND project_id = ?2 AND text = ?3",
                    params![correction.segment_id, project_id, correction.expected_text],
                    |row| {
                        Ok((
                            row.get(0)?,
                            row.get(1)?,
                            row.get(2)?,
                            row.get(3)?,
                            row.get(4)?,
                        ))
                    },
                )
                .optional()?
                .ok_or_else(|| {
                    MeetupError::InvalidInput("реплика изменилась или недоступна".to_string())
                })?;

        let mut words: Vec<TimedWord> = serde_json::from_str(&words_json)?;
        if join_words(&words) != correction.expected_text {
            return Err(MeetupError::InvalidInput(
                "текст и таймкоды этой реплики не совпадают".to_string(),
            ));
        }
        let word = words
            .get_mut(correction.word_index)
            .filter(|word| word.text == correction.expected_word)
            .ok_or_else(|| {
                MeetupError::InvalidInput("слово изменилось или недоступно".to_string())
            })?;
        replacement.clone_into(&mut word.text);
        let text = join_words(&words);
        let updated_words = serde_json::to_string(&words)?;

        transaction.execute(
            "UPDATE segments SET text = ?3, words_json = ?4 WHERE id = ?1 AND project_id = ?2",
            params![correction.segment_id, project_id, text, updated_words],
        )?;
        transaction.execute(
            "DELETE FROM segments_fts WHERE project_id = ?1 AND segment_id = ?2",
            params![project_id, correction.segment_id],
        )?;
        transaction.execute(
            "INSERT INTO segments_fts (project_id, segment_id, text) VALUES (?1, ?2, ?3)",
            params![project_id, correction.segment_id, text],
        )?;
        transaction.commit()?;
        Ok(DialogueSegment {
            id,
            speaker_id,
            start_ms,
            end_ms,
            text,
            words,
        })
    }

    /// Read only the stored source path for a project.
    ///
    /// # Errors
    /// Returns an error if SQLite cannot read the path.
    pub fn project_media_path(&self, project_id: &str) -> AppResult<Option<String>> {
        Ok(self
            .connect()?
            .query_row(
                "SELECT media_path FROM projects WHERE id = ?1",
                params![project_id],
                |row| row.get(0),
            )
            .optional()?)
    }

    /// Relink the original recording without changing its transcript or history.
    ///
    /// # Errors
    /// Returns an error if the project or its previous path has changed.
    pub fn relink_project_media(
        &self,
        project_id: &str,
        expected_path: &str,
        new_path: &str,
    ) -> AppResult<()> {
        let changed = self.connect()?.execute(
            "UPDATE projects SET media_path = ?3 WHERE id = ?1 AND media_path = ?2",
            params![project_id, expected_path, new_path],
        )?;
        if changed != 1 {
            return Err(MeetupError::InvalidInput(
                "путь к записи изменился или проект недоступен".to_string(),
            ));
        }
        Ok(())
    }

    /// Rename a meetup project title.
    ///
    /// # Errors
    /// Returns an error if the update fails.
    pub fn rename_project(&self, project_id: &str, title: &str) -> AppResult<()> {
        let conn = self.connect()?;
        let now = Utc::now().timestamp();
        conn.execute(
            "UPDATE projects SET title = ?2, updated_at = ?3 WHERE id = ?1",
            params![project_id, title.trim(), now],
        )?;
        Ok(())
    }

    /// Delete a meetup project and its cascaded segments, speakers, and FTS5 rows.
    ///
    /// # Errors
    /// Returns an error if the transaction fails.
    pub fn delete_project(&self, project_id: &str) -> AppResult<()> {
        let mut conn = self.connect()?;
        let tx = conn.transaction()?;
        tx.execute(
            "DELETE FROM segments_fts WHERE project_id = ?1",
            params![project_id],
        )?;
        tx.execute("DELETE FROM projects WHERE id = ?1", params![project_id])?;
        tx.commit()?;
        Ok(())
    }

    /// Read a recording's last saved playback position.
    ///
    /// # Errors
    /// Returns an error if the database cannot read the position.
    pub fn get_playback_position(&self, project_id: &str) -> AppResult<Option<i64>> {
        Ok(self
            .connect()?
            .query_row(
                "SELECT position_ms FROM project_playback_positions WHERE project_id = ?1",
                params![project_id],
                |row| row.get(0),
            )
            .optional()?)
    }

    /// Save a playback position, or remove it when playback has reached the end.
    ///
    /// # Errors
    /// Returns an error if the position is negative or the database write fails.
    pub fn save_playback_position(&self, project_id: &str, position_ms: i64) -> AppResult<()> {
        if position_ms < 0 {
            return Err(MeetupError::InvalidInput(
                "некорректная позиция воспроизведения".to_string(),
            ));
        }
        let conn = self.connect()?;
        if position_ms == 0 {
            conn.execute(
                "DELETE FROM project_playback_positions WHERE project_id = ?1",
                params![project_id],
            )?;
        } else {
            conn.execute(
                "INSERT INTO project_playback_positions (project_id, position_ms) VALUES (?1, ?2)
                 ON CONFLICT (project_id) DO UPDATE SET position_ms = excluded.position_ms",
                params![project_id, position_ms],
            )?;
        }
        Ok(())
    }

    /// List the IDs of projects pinned in the recent projects drawer.
    ///
    /// # Errors
    /// Returns an error if the database cannot read the pins.
    pub fn list_project_pins(&self) -> AppResult<Vec<String>> {
        let conn = self.connect()?;
        let mut statement =
            conn.prepare("SELECT project_id FROM project_pins ORDER BY project_id")?;
        let rows = statement.query_map([], |row| row.get(0))?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }

    /// Set a project's pin without updating its recency timestamp.
    ///
    /// # Errors
    /// Returns an error if writing the pin fails.
    pub fn set_project_pin(&self, project_id: &str, pinned: bool) -> AppResult<()> {
        let conn = self.connect()?;
        if pinned {
            conn.execute(
                "INSERT INTO project_pins (project_id) VALUES (?1)
                 ON CONFLICT (project_id) DO NOTHING",
                params![project_id],
            )?;
        } else {
            conn.execute(
                "DELETE FROM project_pins WHERE project_id = ?1",
                params![project_id],
            )?;
        }
        Ok(())
    }

    fn read_project_bookmarks(
        conn: &Connection,
        project_id: &str,
    ) -> AppResult<Vec<ProjectBookmark>> {
        let mut statement = conn.prepare(
            "SELECT b.position_ms, l.label FROM project_bookmarks b
             LEFT JOIN project_bookmark_labels l
                 ON l.project_id = b.project_id AND l.position_ms = b.position_ms
             WHERE b.project_id = ?1 ORDER BY b.position_ms",
        )?;
        let rows = statement.query_map(params![project_id], |row| {
            Ok(ProjectBookmark {
                position_ms: row.get(0)?,
                label: row.get(1)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }

    /// List saved positions in chronological order.
    ///
    /// # Errors
    /// Returns an error if the database cannot read the positions.
    pub fn list_project_bookmarks(&self, project_id: &str) -> AppResult<Vec<ProjectBookmark>> {
        Self::read_project_bookmarks(&self.connect()?, project_id)
    }

    /// Idempotently set whether a position is bookmarked and return the updated list.
    ///
    /// # Errors
    /// Returns an error if the position is negative or the database transaction fails.
    pub fn set_project_bookmark(
        &self,
        project_id: &str,
        position_ms: i64,
        bookmarked: bool,
    ) -> AppResult<Vec<ProjectBookmark>> {
        if position_ms < 0 {
            return Err(MeetupError::InvalidInput(
                "таймкод закладки не может быть отрицательным".to_string(),
            ));
        }

        let mut conn = self.connect()?;
        let transaction = conn.transaction()?;
        if bookmarked {
            transaction.execute(
                "INSERT INTO project_bookmarks (project_id, position_ms) VALUES (?1, ?2)
                 ON CONFLICT (project_id, position_ms) DO NOTHING",
                params![project_id, position_ms],
            )?;
        } else {
            transaction.execute(
                "DELETE FROM project_bookmarks WHERE project_id = ?1 AND position_ms = ?2",
                params![project_id, position_ms],
            )?;
        }
        let bookmarks = Self::read_project_bookmarks(&transaction, project_id)?;
        transaction.commit()?;
        Ok(bookmarks)
    }

    /// Set or clear the short label for an existing bookmark.
    ///
    /// # Errors
    /// Returns an error if the bookmark is missing, the label is too long, or SQLite fails.
    pub fn label_project_bookmark(
        &self,
        project_id: &str,
        position_ms: i64,
        label: &str,
    ) -> AppResult<Vec<ProjectBookmark>> {
        let label = label.trim();
        if label.chars().nth(80).is_some() {
            return Err(MeetupError::InvalidInput(
                "подпись должна быть не длиннее 80 символов".to_string(),
            ));
        }
        let mut conn = self.connect()?;
        let transaction = conn.transaction()?;
        let exists: bool = transaction.query_row(
            "SELECT EXISTS(SELECT 1 FROM project_bookmarks
             WHERE project_id = ?1 AND position_ms = ?2)",
            params![project_id, position_ms],
            |row| row.get(0),
        )?;
        if !exists {
            return Err(MeetupError::InvalidInput("закладка не найдена".to_string()));
        }
        if label.is_empty() {
            transaction.execute(
                "DELETE FROM project_bookmark_labels WHERE project_id = ?1 AND position_ms = ?2",
                params![project_id, position_ms],
            )?;
        } else {
            transaction.execute(
                "INSERT INTO project_bookmark_labels (project_id, position_ms, label)
                 VALUES (?1, ?2, ?3)
                 ON CONFLICT (project_id, position_ms) DO UPDATE SET label = excluded.label",
                params![project_id, position_ms, label],
            )?;
        }
        let bookmarks = Self::read_project_bookmarks(&transaction, project_id)?;
        transaction.commit()?;
        Ok(bookmarks)
    }

    /// Full-text search across all stored meetup transcripts using SQLite FTS5.
    ///
    /// # Errors
    /// Returns an error if the FTS5 query fails.
    pub fn search_transcripts(&self, query: &str, limit: u32) -> AppResult<Vec<SearchHit>> {
        let fts_query = sanitize_fts_query(query);
        if fts_query.is_empty() {
            return Ok(Vec::new());
        }

        let conn = self.connect()?;
        // The FTS5 rank cursor applies its built-in BM25 order before joining hit metadata.
        let mut stmt = conn.prepare(
            "SELECT f.project_id, p.title, f.segment_id, s.speaker_id, s.start_ms,
                    snippet(segments_fts, 2, '«', '»', '…', 18)
             FROM segments_fts f
             JOIN segments s ON s.id = f.segment_id
             JOIN projects p ON p.id = f.project_id
             WHERE segments_fts MATCH ?1
             ORDER BY f.rank
             LIMIT ?2",
        )?;

        let rows = stmt.query_map(params![fts_query, limit], |row| {
            Ok(SearchHit {
                project_id: row.get(0)?,
                project_title: row.get(1)?,
                segment_id: row.get(2)?,
                speaker_id: row.get(3)?,
                start_ms: row.get(4)?,
                snippet: row.get(5)?,
            })
        })?;

        let mut hits = Vec::new();
        for row in rows {
            hits.push(row?);
        }
        Ok(hits)
    }

    /// List all vocabulary profiles.
    ///
    /// # Errors
    /// Returns an error if the query or JSON parsing fails.
    pub fn list_vocab_profiles(&self) -> AppResult<Vec<VocabProfile>> {
        let conn = self.connect()?;
        let mut stmt = conn.prepare(
            "SELECT id, name, enabled, entries_json, updated_at
             FROM vocab_profiles
             ORDER BY updated_at DESC, name ASC",
        )?;
        let rows = stmt.query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, i32>(2)?,
                row.get::<_, String>(3)?,
                row.get::<_, i64>(4)?,
            ))
        })?;

        let mut profiles = Vec::new();
        for row in rows {
            let (id, name, enabled, entries_json, updated_at) = row?;
            let entries: Vec<VocabEntry> = serde_json::from_str(&entries_json)?;
            profiles.push(VocabProfile {
                id,
                name,
                enabled: enabled != 0,
                entries,
                updated_at,
            });
        }
        Ok(profiles)
    }

    /// Create or update a vocabulary profile.
    ///
    /// # Errors
    /// Returns an error if SQLite or JSON serialization fails.
    pub fn upsert_vocab_profile(&self, profile: &VocabProfile) -> AppResult<VocabProfile> {
        self.upsert_owned_vocab_profile(profile.clone())
    }

    /// Save a profile supplied by the IPC command, reusing its owned entry strings.
    ///
    /// # Errors
    /// Returns an error if serialization or persistence fails.
    pub fn upsert_owned_vocab_profile(&self, mut profile: VocabProfile) -> AppResult<VocabProfile> {
        let conn = self.connect()?;
        if profile.id.trim().is_empty() {
            profile.id = Uuid::new_v4().to_string();
        }
        profile.name.truncate(profile.name.trim_end().len());
        let leading_bytes = profile.name.len() - profile.name.trim_start().len();
        profile.name.replace_range(..leading_bytes, "");
        profile.updated_at = Utc::now().timestamp();
        let entries_json = serde_json::to_string(&profile.entries)?;

        conn.execute(
            "INSERT INTO vocab_profiles (id, name, enabled, entries_json, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5)
             ON CONFLICT(id) DO UPDATE SET
                name = excluded.name,
                enabled = excluded.enabled,
                entries_json = excluded.entries_json,
                updated_at = excluded.updated_at",
            params![
                profile.id,
                profile.name,
                i32::from(profile.enabled),
                entries_json,
                profile.updated_at
            ],
        )?;

        Ok(profile)
    }

    /// Delete a vocabulary profile by ID.
    ///
    /// # Errors
    /// Returns an error if deletion fails.
    pub fn delete_vocab_profile(&self, profile_id: &str) -> AppResult<()> {
        let conn = self.connect()?;
        conn.execute(
            "DELETE FROM vocab_profiles WHERE id = ?1",
            params![profile_id],
        )?;
        Ok(())
    }

    pub(crate) fn stage_transcript_passes(&self) -> AppResult<StagedTranscriptPasses> {
        let conn = self.connect()?;
        // Never hold a transaction on the main database during model loading or inference.
        conn.pragma_update(None, "temp_store", "FILE")?;
        conn.execute_batch(
            "CREATE TEMP TABLE staged_passes (
                id TEXT NOT NULL, pass_number INTEGER PRIMARY KEY, label TEXT NOT NULL,
                params_summary TEXT NOT NULL, segments_json TEXT NOT NULL, created_at INTEGER NOT NULL
            )",
        )?;
        Ok(StagedTranscriptPasses { conn, last_pass: 1 })
    }

    /// Save or replace a single additional transcription pass (`pass_number >= 2`) for a project.
    ///
    /// # Errors
    /// Returns an error if SQLite or JSON serialization fails.
    pub fn save_transcript_pass(
        &self,
        project_id: &str,
        pass_number: i32,
        label: &str,
        params_summary: &str,
        segments: &[DialogueSegment],
    ) -> AppResult<TranscriptPass> {
        if pass_number < 2 {
            return Err(MeetupError::InvalidInput(
                "номер дополнительного прогона должен быть не меньше двух".into(),
            ));
        }
        let mut conn = self.connect()?;
        let now = Utc::now().timestamp();
        let segments_json = serde_json::to_string(segments)?;

        let tx = conn.transaction()?;
        let id = tx.query_row(
            "INSERT INTO transcript_passes (id, project_id, pass_number, label, params_summary, segments_json, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
             ON CONFLICT(project_id, pass_number) DO UPDATE SET
                label = excluded.label,
                params_summary = excluded.params_summary,
                segments_json = excluded.segments_json,
                created_at = excluded.created_at RETURNING id",
            params![Uuid::new_v4().to_string(), project_id, pass_number, label, params_summary, segments_json, now],
            |row| row.get::<_, String>(0),
        )?;

        tx.execute(
            "UPDATE projects SET updated_at = ?2 WHERE id = ?1",
            params![project_id, now],
        )?;

        tx.commit()?;
        Ok(TranscriptPass {
            id,
            project_id: project_id.to_string(),
            pass_number,
            label: label.to_string(),
            params_summary: params_summary.to_string(),
            segments: segments.to_vec(),
            created_at: now,
        })
    }

    /// Delete stale extra passes above `max_pass_number` (e.g. when re-running with fewer passes).
    ///
    /// # Errors
    /// Returns an error if the delete query fails.
    pub fn clear_transcript_passes_above(
        &self,
        project_id: &str,
        max_pass_number: i32,
    ) -> AppResult<()> {
        let conn = self.connect()?;
        conn.execute(
            "DELETE FROM transcript_passes WHERE project_id = ?1 AND pass_number > ?2",
            params![project_id, max_pass_number],
        )?;
        Ok(())
    }

    /// List all extra transcription passes for a project ordered by `pass_number`.
    ///
    /// # Errors
    /// Returns an error if the SQLite query fails.
    pub fn list_transcript_passes(&self, project_id: &str) -> AppResult<Vec<TranscriptPass>> {
        let conn = self.connect()?;
        Self::query_transcript_passes(&conn, project_id)
    }

    fn query_transcript_passes(
        conn: &Connection,
        project_id: &str,
    ) -> AppResult<Vec<TranscriptPass>> {
        let mut stmt = conn.prepare(
            "SELECT id, project_id, pass_number, label, params_summary, segments_json, created_at
             FROM transcript_passes
             WHERE project_id = ?1
             ORDER BY pass_number ASC",
        )?;
        let rows = stmt.query_map(params![project_id], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, i32>(2)?,
                row.get::<_, String>(3)?,
                row.get::<_, String>(4)?,
                row.get::<_, String>(5)?,
                row.get::<_, i64>(6)?,
            ))
        })?;

        let mut passes = Vec::new();
        for row in rows {
            let (id, pid, pass_number, label, params_summary, segments_json, created_at) = row?;
            let segments: Vec<DialogueSegment> = serde_json::from_str(&segments_json)?;
            passes.push(TranscriptPass {
                id,
                project_id: pid,
                pass_number,
                label,
                params_summary,
                segments,
                created_at,
            });
        }
        Ok(passes)
    }

    /// Save or update the generated AI summary for a project.
    ///
    /// # Errors
    /// Returns an error if the SQLite write fails.
    pub fn save_project_summary(
        &self,
        record: &ProjectSummaryRecord,
    ) -> AppResult<ProjectSummaryRecord> {
        self.save_owned_project_summary(record.clone())
    }

    /// Read the title and saved Markdown in one SQLite snapshot, without decoding transcripts.
    ///
    /// # Errors
    /// Returns an error when the project or its saved summary is missing or the query fails.
    pub(crate) fn saved_summary_for_export(&self, project_id: &str) -> AppResult<(String, String)> {
        let conn = self.connect()?;
        let (title, content) = conn
            .query_row(
                "SELECT p.title, s.content_md FROM projects p
                 LEFT JOIN project_summaries s ON s.project_id = p.id WHERE p.id = ?1",
                [project_id],
                |row| Ok((row.get(0)?, row.get::<_, Option<String>>(1)?)),
            )
            .optional()?
            .ok_or_else(|| MeetupError::InvalidInput("проект не найден".into()))?;
        let content = content.ok_or_else(|| {
            MeetupError::InvalidInput("в проекте ещё нет сгенерированного AI-резюме".into())
        })?;
        Ok((title, content))
    }

    /// Save an owned generation result without duplicating its Markdown.
    ///
    /// # Errors
    /// Returns an error if the SQLite transaction fails.
    pub fn save_owned_project_summary(
        &self,
        mut record: ProjectSummaryRecord,
    ) -> AppResult<ProjectSummaryRecord> {
        let mut conn = self.connect()?;
        let tx = conn.transaction()?;
        let now = Utc::now().timestamp();
        record.created_at = tx.query_row(
            "INSERT INTO project_summaries (
                project_id, model_name, preset, include_extra_passes,
                custom_instructions, content_md, created_at, updated_at
             )
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
             ON CONFLICT(project_id) DO UPDATE SET
                model_name = excluded.model_name,
                preset = excluded.preset,
                include_extra_passes = excluded.include_extra_passes,
                custom_instructions = excluded.custom_instructions,
                content_md = excluded.content_md,
                updated_at = excluded.updated_at RETURNING created_at",
            params![
                record.project_id,
                record.model_name,
                record.preset,
                i32::from(record.include_extra_passes),
                record.custom_instructions,
                record.content_md,
                record.created_at,
                now,
            ],
            |row| row.get::<_, i64>(0),
        )?;
        tx.execute(
            "UPDATE projects SET updated_at = ?2 WHERE id = ?1",
            params![record.project_id, now],
        )?;

        tx.commit()?;
        record.updated_at = now;
        Ok(record)
    }

    /// Load persisted AI summary for a project if one exists.
    ///
    /// # Errors
    /// Returns an error if the SQLite query fails.
    pub fn get_project_summary(&self, project_id: &str) -> AppResult<Option<ProjectSummaryRecord>> {
        let conn = self.connect()?;
        Self::query_project_summary(&conn, project_id)
    }

    /// Save a local Markdown edit only if the saved text still matches the editor's source.
    ///
    /// # Errors
    /// Returns an error if the content is invalid, stale, or cannot be saved.
    pub fn edit_project_summary(
        &self,
        project_id: &str,
        expected: &str,
        replacement: &str,
    ) -> AppResult<ProjectSummaryRecord> {
        if replacement.trim().is_empty() || replacement.len() > 512 * 1024 {
            return Err(MeetupError::InvalidInput(
                "саммари должно быть непустым и не больше 512 КБ".to_string(),
            ));
        }
        let mut connection = self.connect()?;
        let transaction =
            connection.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        let updated_at = Utc::now().timestamp();
        let changed = transaction.execute(
            "UPDATE project_summaries SET content_md = ?3, updated_at = ?4
             WHERE project_id = ?1 AND content_md = ?2",
            params![project_id, expected, replacement, updated_at],
        )?;
        if changed != 1 {
            return Err(MeetupError::InvalidInput(
                "саммари изменилось или недоступно, откройте его снова".to_string(),
            ));
        }
        let record = Self::query_project_summary(&transaction, project_id)?
            .ok_or_else(|| MeetupError::InvalidInput("саммари не найдено".to_string()))?;
        transaction.commit()?;
        Ok(record)
    }

    fn query_project_summary(
        conn: &Connection,
        project_id: &str,
    ) -> AppResult<Option<ProjectSummaryRecord>> {
        conn.query_row(
            "SELECT project_id, model_name, preset, include_extra_passes,
                    custom_instructions, content_md, created_at, updated_at
             FROM project_summaries
             WHERE project_id = ?1",
            params![project_id],
            |row| {
                Ok(ProjectSummaryRecord {
                    project_id: row.get(0)?,
                    model_name: row.get(1)?,
                    preset: row.get(2)?,
                    include_extra_passes: row.get::<_, i32>(3)? != 0,
                    custom_instructions: row.get(4)?,
                    content_md: row.get(5)?,
                    created_at: row.get(6)?,
                    updated_at: row.get(7)?,
                })
            },
        )
        .optional()
        .map_err(Into::into)
    }

    /// Build a speaker ID -> display name lookup map for exporting a project.
    #[must_use]
    pub fn speaker_map(speakers: &[SpeakerMeta]) -> HashMap<i32, String> {
        let mut map = HashMap::with_capacity(speakers.len());
        for s in speakers {
            map.insert(s.speaker_id, s.display_name.clone());
        }
        map
    }
}

/// Convert arbitrary user search text into a safe FTS5 prefix query (`"word1"* "word2"*`).
fn sanitize_fts_query(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len().saturating_add(16));
    let mut in_token = false;
    for character in raw.chars() {
        if character.is_alphanumeric() {
            if !in_token {
                if !out.is_empty() {
                    out.push(' ');
                }
                out.push('"');
                in_token = true;
            }
            out.push(character);
        } else if in_token && !matches!(character, '\u{0300}'..='\u{036f}') {
            // Common decomposed diacritics must not break the base word.
            out.push_str("\"*");
            in_token = false;
        }
    }
    if in_token {
        out.push_str("\"*");
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn replacing_single_pass_returns_the_persisted_id() -> AppResult<()> {
        let dir = tempfile::tempdir()?;
        let storage = Storage::open(dir.path().join("test.db"), dir.path().join("models"))?;
        let project = storage.create_project("test", "test.mp4", 1000, None, None, None)?;
        let original = storage.save_transcript_pass(&project.id, 2, "first", "a.gguf", &[])?;
        let replacement = storage.save_transcript_pass(&project.id, 2, "second", "b.gguf", &[])?;
        assert_eq!(replacement.id, original.id);
        assert_eq!(storage.list_transcript_passes(&project.id)?, [replacement]);
        Ok(())
    }

    #[test]
    fn staged_passes_discarded_when_source_was_relinked_or_project_deleted() -> AppResult<()> {
        let dir = tempfile::tempdir()?;
        let storage = Storage::open(dir.path().join("test.db"), dir.path().join("models"))?;
        let project = storage.create_project("test", "old.mp4", 1000, None, None, None)?;
        let original = storage.save_transcript_pass(&project.id, 2, "old", "a.gguf", &[])?;
        let mut stale = storage.stage_transcript_passes()?;
        stale.push(2, "new", "b.gguf", &[])?;
        storage.relink_project_media(&project.id, "old.mp4", "new.mp4")?;
        assert!(stale.publish(&project.id, "old.mp4", 2).is_err());
        assert_eq!(storage.list_transcript_passes(&project.id)?, [original]);

        let mut deleted = storage.stage_transcript_passes()?;
        deleted.push(2, "new", "b.gguf", &[])?;
        storage.delete_project(&project.id)?;
        assert!(deleted.publish(&project.id, "new.mp4", 2).is_err());
        assert_eq!(
            storage.list_transcript_passes(&project.id)?,
            [] as [TranscriptPass; 0]
        );
        Ok(())
    }

    #[test]
    fn staged_passes_replace_and_trim_only_after_a_complete_successful_run() -> AppResult<()> {
        let dir = tempfile::tempdir()?;
        let storage = Storage::open(dir.path().join("test.db"), dir.path().join("models"))?;
        let project = storage.create_project("test", "test.mp4", 1000, None, None, None)?;
        let mut initial = storage.stage_transcript_passes()?;
        initial.push(2, "old", "first.gguf", &[])?;
        initial.push(3, "old", "second.gguf", &[])?;
        initial.publish(&project.id, "test.mp4", 3)?;
        let original = storage.list_transcript_passes(&project.id)?;
        let mut cancelled = storage.stage_transcript_passes()?;
        cancelled.push(2, "cancelled", "other.gguf", &[])?;
        assert_eq!(storage.list_transcript_passes(&project.id)?, original);
        drop(cancelled);
        let mut incomplete = storage.stage_transcript_passes()?;
        assert!(incomplete.push(3, "gap", "other.gguf", &[]).is_err());
        assert!(incomplete.publish(&project.id, "test.mp4", 3).is_err());

        let conn = storage.connect()?;
        conn.execute_batch(
            "CREATE TRIGGER reject_trim BEFORE DELETE ON transcript_passes
                            BEGIN SELECT RAISE(ABORT, 'fixture: trim failed'); END",
        )?;
        let mut failed = storage.stage_transcript_passes()?;
        failed.push(2, "replacement", "other.gguf", &[])?;
        assert!(failed.publish(&project.id, "test.mp4", 2).is_err());
        assert_eq!(storage.list_transcript_passes(&project.id)?, original);
        conn.execute_batch("DROP TRIGGER reject_trim")?;

        let mut successful = storage.stage_transcript_passes()?;
        successful.push(2, "replacement", "third.gguf", &[])?;
        successful.publish(&project.id, "test.mp4", 2)?;
        let current = storage.list_transcript_passes(&project.id)?;
        assert_eq!(current.len(), 1);
        assert_eq!(
            current.first().map(|pass| pass.id.as_str()),
            original.first().map(|pass| pass.id.as_str())
        );
        assert_eq!(
            current.first().map(|pass| pass.params_summary.as_str()),
            Some("third.gguf")
        );
        Ok(())
    }

    #[test]
    fn saved_summary_export_only_reads_the_requested_title_and_markdown() -> AppResult<()> {
        let dir = tempfile::tempdir()?;
        let storage = Storage::open(dir.path().join("test.db"), dir.path().join("models"))?;
        let first = storage.create_project("first", "a.mp4", 1000, None, None, None)?;
        let second = storage.create_project("second", "b.mp4", 1000, None, None, None)?;
        let saved = storage.save_owned_project_summary(ProjectSummaryRecord {
            project_id: first.id,
            model_name: "test".into(),
            preset: "technical".into(),
            include_extra_passes: false,
            custom_instructions: None,
            content_md: "# saved".into(),
            created_at: 1,
            updated_at: 1,
        })?;
        storage.save_transcript_pass(&saved.project_id, 2, "extra", "test", &[])?;
        // This unrelated history must not be read when exporting an already saved summary.
        storage.connect()?.execute(
            "UPDATE transcript_passes SET segments_json = 'invalid' WHERE project_id = ?1",
            [&saved.project_id],
        )?;
        storage.rename_project(&saved.project_id, "new title")?;
        assert_eq!(
            storage.saved_summary_for_export(&saved.project_id)?,
            ("new title".into(), saved.content_md)
        );
        assert!(matches!(
            storage.saved_summary_for_export(&second.id),
            Err(MeetupError::InvalidInput(message)) if message == "в проекте ещё нет сгенерированного AI-резюме"
        ));
        assert!(matches!(
            storage.saved_summary_for_export("no such project"),
            Err(MeetupError::InvalidInput(message)) if message == "проект не найден"
        ));
        Ok(())
    }

    #[test]
    fn summary_edit_is_scoped_and_preserves_generation_metadata() -> AppResult<()> {
        let dir = tempfile::tempdir()?;
        let db_path = dir.path().join("test.db");
        let models = dir.path().join("models");
        let storage = Storage::open(&db_path, &models)?;
        let project = storage.create_project("test", "test.mp4", 1000, None, None, None)?;
        let original = ProjectSummaryRecord {
            project_id: project.id.clone(),
            model_name: "test-model".to_string(),
            preset: "technical_deep_dive".to_string(),
            include_extra_passes: true,
            custom_instructions: Some("fixture".to_string()),
            content_md: "# old".to_string(),
            created_at: 20,
            updated_at: 30,
        };
        storage.save_project_summary(&original)?;
        assert!(storage
            .edit_project_summary("other", "# old", "# new")
            .is_err());
        assert!(storage
            .edit_project_summary(&project.id, "# old", "   ")
            .is_err());
        let oversized = "x".repeat(512 * 1024 + 1);
        assert!(storage
            .edit_project_summary(&project.id, "# old", &oversized)
            .is_err());
        let edited = storage.edit_project_summary(&project.id, "# old", "# new\n\n[00:02]")?;
        assert_eq!(edited.content_md, "# new\n\n[00:02]");
        assert_eq!(edited.created_at, original.created_at);
        assert!(edited.updated_at > original.updated_at);
        assert_eq!(edited.model_name, original.model_name);
        assert_eq!(edited.preset, original.preset);
        assert_eq!(edited.custom_instructions, original.custom_instructions);
        assert!(edited.include_extra_passes);
        assert!(storage
            .edit_project_summary(&project.id, "# old", "# stale")
            .is_err());
        let reopened = Storage::open(&db_path, &models)?;
        assert_eq!(reopened.get_project_summary(&project.id)?, Some(edited));
        Ok(())
    }

    #[test]
    fn project_reads_keep_one_snapshot_across_a_second_connection_commit() -> AppResult<()> {
        let dir = tempfile::tempdir()?;
        let storage = Storage::open(dir.path().join("test.db"), dir.path().join("models"))?;
        let project = storage.create_project("test", "test.mp4", 1000, None, None, None)?;
        let segment = DialogueSegment {
            id: "new".to_string(),
            speaker_id: 1,
            start_ms: 0,
            end_ms: 1000,
            text: "new transcript".to_string(),
            words: Vec::new(),
        };
        storage.read_snapshot(|reader| {
            let count: i64 = reader.query_row(
                "SELECT COUNT(*) FROM segments WHERE project_id = ?1",
                params![project.id],
                |row| row.get(0),
            )?;
            assert_eq!(count, 0);
            storage.save_project_segments(&project.id, std::slice::from_ref(&segment))?;
            storage.save_project_summary(&ProjectSummaryRecord {
                project_id: project.id.clone(),
                model_name: "fixture".to_string(),
                preset: "meetup_standard".to_string(),
                include_extra_passes: false,
                custom_instructions: None,
                content_md: "saved summary".to_string(),
                created_at: 1,
                updated_at: 1,
            })?;
            let snapshot = Storage::read_project_detail(reader, &project.id)?
                .ok_or_else(|| MeetupError::InvalidInput("project should exist".to_string()))?;
            assert_eq!(snapshot.summary.segment_count, 0);
            assert!(!snapshot.summary.has_ai_summary);
            assert!(snapshot.ai_summary.is_none());
            assert!(matches!(snapshot.segments.as_slice(), []));
            Ok(())
        })?;
        let fresh = storage
            .get_project(&project.id)?
            .ok_or_else(|| MeetupError::InvalidInput("project should exist".to_string()))?;
        assert_eq!(fresh.summary.segment_count, 1);
        assert_eq!(fresh.segments, [segment]);
        assert!(fresh.summary.has_ai_summary);
        assert!(fresh.ai_summary.is_some());
        Ok(())
    }

    #[test]
    fn relinking_media_keeps_project_data_and_checks_the_old_path() -> AppResult<()> {
        let dir = tempfile::tempdir()?;
        let storage = Storage::open(dir.path().join("test.db"), dir.path().join("models"))?;
        let project = storage.create_project("meeting", "old.mp4", 90_000, None, None, None)?;
        storage.set_project_bookmark(&project.id, 4050, true)?;
        assert!(storage
            .relink_project_media(&project.id, "different.mp4", "other.mp4")
            .is_err());
        storage.relink_project_media(&project.id, "old.mp4", "moved.mp4")?;
        let saved = storage
            .get_project(&project.id)?
            .ok_or_else(|| MeetupError::InvalidInput("project should exist".to_string()))?;
        assert_eq!(saved.summary.media_path, "moved.mp4");
        assert_eq!(saved.summary.updated_at, project.updated_at);
        assert_eq!(saved.summary.title, "meeting");
        assert_eq!(
            storage.list_project_bookmarks(&project.id)?,
            [bookmark(4050, None)]
        );
        assert!(storage
            .relink_project_media(&project.id, "old.mp4", "other.mp4")
            .is_err());
        Ok(())
    }

    #[test]
    fn playback_position_persists_without_affecting_other_projects_or_recency() -> AppResult<()> {
        let dir = tempfile::tempdir()?;
        let db_path = dir.path().join("test.db");
        let models = dir.path().join("models");
        let storage = Storage::open(&db_path, &models)?;
        let first = storage.create_project("first", "first.mp4", 90_000, None, None, None)?;
        let second = storage.create_project("second", "second.mp4", 90_000, None, None, None)?;
        storage.connect()?.execute(
            "UPDATE projects SET updated_at = 1 WHERE id = ?1",
            params![first.id],
        )?;
        assert_eq!(storage.get_playback_position(&first.id)?, None);
        storage.save_playback_position(&first.id, 12_345)?;
        storage.save_playback_position(&first.id, 35_678)?;
        assert!(storage.save_playback_position(&first.id, -1).is_err());
        assert!(storage.save_playback_position("missing", 12_345).is_err());

        let reopened = Storage::open(&db_path, &models)?;
        assert_eq!(reopened.get_playback_position(&first.id)?, Some(35_678));
        assert_eq!(reopened.get_playback_position(&second.id)?, None);
        let recency: i64 = reopened.connect()?.query_row(
            "SELECT updated_at FROM projects WHERE id = ?1",
            params![first.id],
            |row| row.get(0),
        )?;
        assert_eq!(recency, 1);
        reopened.save_playback_position(&first.id, 0)?;
        assert_eq!(reopened.get_playback_position(&first.id)?, None);
        reopened.save_playback_position(&first.id, 45_678)?;
        reopened.delete_project(&first.id)?;
        assert_eq!(reopened.get_playback_position(&first.id)?, None);
        Ok(())
    }

    #[test]
    fn project_pins_persist_without_affecting_recency() -> AppResult<()> {
        let dir = tempfile::tempdir()?;
        let db_path = dir.path().join("meetup.db");
        let models_dir = dir.path().join("models");
        let storage = Storage::open(&db_path, &models_dir)?;
        let first = storage.create_project("first", "first.mp4", 30_000, None, None, None)?;
        let second = storage.create_project("second", "second.mp4", 30_000, None, None, None)?;
        storage.connect()?.execute(
            "UPDATE projects SET updated_at = 1 WHERE id = ?1",
            params![first.id],
        )?;

        storage.set_project_pin(&first.id, true)?;
        storage.set_project_pin(&first.id, true)?;
        assert!(storage.set_project_pin("missing", true).is_err());

        let reopened = Storage::open(&db_path, &models_dir)?;
        assert_eq!(reopened.list_project_pins()?, [first.id.as_str()]);
        let detail = reopened
            .get_project(&first.id)?
            .ok_or_else(|| MeetupError::InvalidInput("project should exist".to_string()))?;
        assert_eq!(detail.summary.updated_at, 1);

        reopened.set_project_pin(&second.id, true)?;
        reopened.set_project_pin(&first.id, false)?;
        assert_eq!(reopened.list_project_pins()?, [second.id.as_str()]);
        reopened.delete_project(&second.id)?;
        assert_eq!(reopened.list_project_pins()?, [] as [String; 0]);
        Ok(())
    }

    fn bookmark(position_ms: i64, label: Option<&str>) -> ProjectBookmark {
        ProjectBookmark {
            position_ms,
            label: label.map(str::to_string),
        }
    }

    #[test]
    fn bookmark_labels_preserve_legacy_positions_and_follow_bookmarks() -> AppResult<()> {
        let dir = tempfile::tempdir()?;
        let db_path = dir.path().join("meetup.db");
        let models_dir = dir.path().join("models");
        let storage = Storage::open(&db_path, &models_dir)?;
        let first = storage.create_project("first", "first.mp4", 30_000, None, None, None)?;
        let second = storage.create_project("second", "second.mp4", 30_000, None, None, None)?;
        storage.set_project_bookmark(&first.id, 1500, true)?;
        storage.set_project_bookmark(&second.id, 1500, true)?;
        storage
            .connect()?
            .execute_batch("DROP TABLE project_bookmark_labels")?;

        let reopened = Storage::open(&db_path, &models_dir)?;
        assert_eq!(
            reopened.list_project_bookmarks(&first.id)?,
            [bookmark(1500, None)]
        );
        assert_eq!(
            reopened.label_project_bookmark(&first.id, 1500, "  решение  ")?,
            [bookmark(1500, Some("решение"))]
        );
        assert_eq!(
            reopened.list_project_bookmarks(&second.id)?,
            [bookmark(1500, None)]
        );
        assert!(reopened
            .label_project_bookmark(&first.id, 0, "missing")
            .is_err());
        assert!(reopened
            .label_project_bookmark(&first.id, 1500, &"а".repeat(81))
            .is_err());

        let reopened = Storage::open(&db_path, &models_dir)?;
        assert_eq!(
            reopened.list_project_bookmarks(&first.id)?,
            [bookmark(1500, Some("решение"))]
        );
        assert_eq!(
            reopened.label_project_bookmark(&first.id, 1500, "вопрос")?,
            [bookmark(1500, Some("вопрос"))]
        );
        assert_eq!(
            reopened.label_project_bookmark(&first.id, 1500, " ")?,
            [bookmark(1500, None)]
        );
        reopened.label_project_bookmark(&first.id, 1500, "сохранить")?;
        reopened.set_project_bookmark(&first.id, 1500, false)?;
        assert_eq!(
            reopened.set_project_bookmark(&first.id, 1500, true)?,
            [bookmark(1500, None)]
        );
        reopened.label_project_bookmark(&first.id, 1500, "удаляемая подпись")?;
        reopened.delete_project(&first.id)?;
        let remaining: i64 = reopened.connect()?.query_row(
            "SELECT count(*) FROM project_bookmark_labels WHERE project_id = ?1",
            params![first.id],
            |row| row.get(0),
        )?;
        assert_eq!(remaining, 0);
        Ok(())
    }

    #[test]
    fn project_bookmarks_persist_and_follow_project_lifecycle() -> AppResult<()> {
        let dir = tempfile::tempdir()?;
        let db_path = dir.path().join("meetup.db");
        let models_dir = dir.path().join("models");
        let storage = Storage::open(&db_path, &models_dir)?;
        let first = storage.create_project("first", "first.mp4", 30_000, None, None, None)?;
        let second = storage.create_project("second", "second.mp4", 30_000, None, None, None)?;

        assert_eq!(
            storage.list_project_bookmarks(&first.id)?,
            [] as [ProjectBookmark; 0]
        );
        assert_eq!(
            storage.set_project_bookmark(&first.id, 12_345, true)?,
            [bookmark(12_345, None)]
        );
        assert_eq!(
            storage.set_project_bookmark(&first.id, 1_000, true)?,
            [bookmark(1_000, None), bookmark(12_345, None)]
        );
        assert_eq!(
            storage.set_project_bookmark(&first.id, 12_345, true)?,
            [bookmark(1_000, None), bookmark(12_345, None)]
        );
        assert_eq!(
            storage.set_project_bookmark(&second.id, 12_345, true)?,
            [bookmark(12_345, None)]
        );
        assert!(matches!(
            storage.set_project_bookmark(&first.id, -1, true),
            Err(MeetupError::InvalidInput(_))
        ));
        assert!(storage.set_project_bookmark("missing", 0, true).is_err());

        let reopened = Storage::open(&db_path, &models_dir)?;
        assert_eq!(
            reopened.list_project_bookmarks(&first.id)?,
            [bookmark(1_000, None), bookmark(12_345, None)]
        );
        assert_eq!(
            reopened.set_project_bookmark(&first.id, 1_000, false)?,
            [bookmark(12_345, None)]
        );
        reopened.delete_project(&first.id)?;
        assert_eq!(
            reopened.list_project_bookmarks(&first.id)?,
            [] as [ProjectBookmark; 0]
        );
        assert_eq!(
            reopened.list_project_bookmarks(&second.id)?,
            [bookmark(12_345, None)]
        );
        Ok(())
    }

    #[test]
    fn timed_word_correction_updates_transcript_and_search_atomically(
    ) -> Result<(), Box<dyn std::error::Error>> {
        let dir = tempfile::tempdir()?;
        let storage = Storage::open(dir.path().join("test.db"), dir.path().join("models"))?;
        let project = storage.create_project("test", "test.mp4", 10_000, None, None, None)?;
        let words = [("Rust", 0, 100), ("Rust", 101, 200), ("!", 201, 202)]
            .into_iter()
            .map(|(text, start_ms, end_ms)| TimedWord {
                text: text.to_string(),
                start_ms,
                end_ms,
                speaker_id: 1,
            })
            .collect::<Vec<_>>();
        let segment = DialogueSegment {
            id: "segment".to_string(),
            speaker_id: 1,
            start_ms: 0,
            end_ms: 202,
            text: join_words(&words),
            words,
        };
        storage.save_project_segments(&project.id, std::slice::from_ref(&segment))?;
        let mut correction = TimedWordCorrection {
            segment_id: "segment".to_string(),
            expected_text: segment.text,
            word_index: 1,
            expected_word: "Rust".to_string(),
            replacement: "ClickHouse".to_string(),
        };
        assert!(storage.correct_timed_word("wrong", &correction).is_err());
        let updated = storage.correct_timed_word(&project.id, &correction)?;
        assert_eq!(updated.text, "Rust ClickHouse!");
        let first_word = updated
            .words
            .first()
            .ok_or("missing first corrected word")?;
        let second_word = updated
            .words
            .get(1)
            .ok_or("missing second corrected word")?;
        assert_eq!(first_word.text, "Rust");
        assert_eq!(second_word.start_ms, 101);
        assert_eq!(second_word.speaker_id, 1);
        assert!(storage
            .correct_timed_word(&project.id, &correction)
            .is_err());
        assert_eq!(storage.search_transcripts("ClickHouse", 10)?.len(), 1);
        assert_eq!(
            storage
                .get_project(&project.id)?
                .map(|detail| detail.segments),
            Some(vec![updated])
        );

        correction.expected_text = "Rust ClickHouse!".to_string();
        correction.expected_word = "ClickHouse".to_string();
        correction.replacement = "two words".to_string();
        assert!(storage
            .correct_timed_word(&project.id, &correction)
            .is_err());
        storage.connect()?.execute(
            "UPDATE segments SET words_json = '[]' WHERE id = 'segment'",
            [],
        )?;
        correction.replacement = "Tokio".to_string();
        assert!(storage
            .correct_timed_word(&project.id, &correction)
            .is_err());
        assert!(matches!(
            storage.search_transcripts("Tokio", 10)?.as_slice(),
            []
        ));
        assert_eq!(storage.search_transcripts("ClickHouse", 10)?.len(), 1);
        Ok(())
    }

    #[test]
    fn reassigns_one_segment_and_its_words_without_rewriting_history(
    ) -> Result<(), Box<dyn std::error::Error>> {
        let dir = tempfile::tempdir()?;
        let db_path = dir.path().join("test.db");
        let models = dir.path().join("models");
        let storage = Storage::open(&db_path, &models)?;
        let first = storage.create_project("first", "first.mp4", 9_000, None, None, None)?;
        let second = storage.create_project("second", "second.mp4", 9_000, None, None, None)?;
        storage.rename_speaker(&first.id, 2, "second speaker")?;
        storage.rename_speaker(&second.id, 3, "different project")?;
        let segments = [
            DialogueSegment {
                id: "target".to_string(),
                speaker_id: 1,
                start_ms: 100,
                end_ms: 900,
                text: "Tokio".to_string(),
                words: vec![TimedWord {
                    text: "Tokio".to_string(),
                    start_ms: 100,
                    end_ms: 900,
                    speaker_id: 1,
                }],
            },
            DialogueSegment {
                id: "keep".to_string(),
                speaker_id: 1,
                start_ms: 1_000,
                end_ms: 2_000,
                text: "Rust".to_string(),
                words: Vec::new(),
            },
        ];
        storage.save_project_segments(&first.id, &segments)?;
        storage.save_transcript_pass(&first.id, 2, "test", "test", &segments)?;

        assert!(storage
            .reassign_segment_speaker(&first.id, "target", 1, 3)
            .is_err());
        assert!(storage
            .reassign_segment_speaker(&second.id, "target", 1, 3)
            .is_err());
        let updated = storage.reassign_segment_speaker(&first.id, "target", 1, 2)?;
        assert_eq!(updated.speaker_id, 2);
        let word = updated.words.first().ok_or("missing reassigned word")?;
        assert_eq!(word.speaker_id, 2);
        assert_eq!(word.start_ms, 100);
        assert_eq!(updated.text, "Tokio");
        assert!(storage
            .reassign_segment_speaker(&first.id, "target", 1, 2)
            .is_err());

        let reopened = Storage::open(&db_path, &models)?;
        let current = reopened
            .get_project(&first.id)?
            .ok_or_else(|| MeetupError::InvalidInput("project should exist".to_string()))?;
        assert_eq!(current.segments.len(), 2);
        assert_eq!(current.segments.first(), Some(&updated));
        assert_eq!(
            current.segments.get(1),
            Some(segments.get(1).ok_or("missing untouched segment")?)
        );
        assert_eq!(
            current.passes.first().ok_or("missing saved pass")?.segments,
            segments
        );
        let hit = reopened.search_transcripts("Tokio", 1)?;
        assert_eq!(hit.first().map(|row| row.speaker_id), Some(2));

        reopened.connect()?.execute(
            "UPDATE segments SET words_json = 'broken' WHERE id = 'keep'",
            [],
        )?;
        assert!(matches!(
            reopened.reassign_segment_speaker(&first.id, "keep", 1, 2),
            Err(MeetupError::Json(_))
        ));
        assert_eq!(
            reopened
                .search_transcripts("Rust", 1)?
                .first()
                .map(|row| row.speaker_id),
            Some(1)
        );
        Ok(())
    }

    #[test]
    fn fts_rank_preserves_bm25_relevance_ties_and_limit() -> AppResult<()> {
        let dir = tempfile::tempdir()?;
        let storage = Storage::open(dir.path().join("test.db"), dir.path().join("models"))?;
        let first = storage.create_project("first", "a.mp4", 1000, None, None, None)?;
        let second = storage.create_project("second", "b.mp4", 1000, None, None, None)?;
        let segment = |id: &str, text: &str| DialogueSegment {
            id: id.into(),
            speaker_id: 1,
            start_ms: 0,
            end_ms: 1000,
            text: text.into(),
            words: Vec::new(),
        };
        storage.save_project_segments(
            &first.id,
            &[
                segment("z-tie", "testing"),
                segment("weak", "testing project meeting notes"),
            ],
        )?;
        storage.save_project_segments(
            &second.id,
            &[
                segment("a-tie", "testing"),
                segment("strong", "testing testing"),
            ],
        )?;

        let conn = storage.connect()?;
        let mut reference = conn.prepare(
            "SELECT f.segment_id FROM segments_fts f
             JOIN segments s ON s.id = f.segment_id JOIN projects p ON p.id = f.project_id
             WHERE segments_fts MATCH ?1 ORDER BY bm25(segments_fts) LIMIT ?2",
        )?;
        for limit in 0..=4 {
            let expected = reference
                .query_map(params![sanitize_fts_query("test"), limit], |row| {
                    row.get::<_, String>(0)
                })?
                .collect::<Result<Vec<_>, _>>()?;
            let actual = storage.search_transcripts("test", limit)?;
            assert!(actual.iter().map(|hit| &hit.segment_id).eq(&expected));
        }
        Ok(())
    }

    #[test]
    fn fts_search_matches_punctuated_queries_without_parsing_operators(
    ) -> Result<(), Box<dyn std::error::Error>> {
        let dir = tempfile::tempdir()?;
        let storage = Storage::open(dir.path().join("test.db"), dir.path().join("models"))?;
        let project = storage.create_project("test", "test.mp4", 9_000, None, None, None)?;
        let segments = [
            (
                "technical",
                "Tokio,ClickHouse C++ rust_async fast-path résumé",
            ),
            ("cyrillic", "решение/вопрос и тест"),
            ("operators", "OR NEAR labels"),
        ]
        .map(|(id, text)| DialogueSegment {
            id: id.to_string(),
            speaker_id: 0,
            start_ms: 0,
            end_ms: 1_000,
            text: text.to_string(),
            words: Vec::new(),
        });
        storage.save_project_segments(&project.id, &segments)?;

        for (query, expected) in [
            ("Tokio,Click", "technical"),
            ("C++  rust_async", "technical"),
            ("fast-path", "technical"),
            ("résumé", "technical"),
            ("re\u{0301}sume\u{0301}", "technical"),
            ("решение/вопр", "cyrillic"),
            ("\"OR\":NEAR*", "operators"),
        ] {
            let hits = storage.search_transcripts(query, 1)?;
            assert_eq!(hits.len(), 1);
            assert_eq!(
                hits.first().ok_or("missing search hit")?.segment_id,
                expected
            );
        }
        for query in ["  +_*:\\", "Tokio OR решение", "NEAR(Tokio, ClickHouse)"] {
            assert!(matches!(
                storage.search_transcripts(query, 50)?.as_slice(),
                []
            ));
        }
        assert!(matches!(
            storage.search_transcripts("Tokio", 0)?.as_slice(),
            []
        ));
        Ok(())
    }

    #[test]
    fn sqlite_storage_persists_projects_speakers_and_fts5_search(
    ) -> Result<(), Box<dyn std::error::Error>> {
        let dir = tempfile::tempdir()?;
        let db_path = dir.path().join("meetup.db");
        let models_dir = dir.path().join("models");
        let storage = Storage::open(&db_path, &models_dir)?;

        // Seeded default profiles exist
        let profiles = storage.list_vocab_profiles()?;
        assert!(profiles.len() >= 3);

        // Create project and save segments
        let proj = storage.create_project(
            "Rust Meetup Moscow",
            "C:\\videos\\rust.mp4",
            120_000,
            Some("ru"),
            Some("orukeet-Q8_0.gguf"),
            Some("CPU"),
        )?;

        let segments = vec![
            DialogueSegment {
                id: "seg-1".to_string(),
                speaker_id: 1,
                start_ms: 0,
                end_ms: 4_500,
                text: "Сегодня разберём Tokio и ClickHouse в продакшене.".to_string(),
                words: vec![],
            },
            DialogueSegment {
                id: "seg-2".to_string(),
                speaker_id: 2,
                start_ms: 4_700,
                end_ms: 8_200,
                text: "А как borrow checker помогает с памятью?".to_string(),
                words: vec![],
            },
        ];
        storage.save_project_segments(&proj.id, &segments)?;
        storage.rename_speaker(&proj.id, 1, "Анна")?;

        let detail = storage
            .get_project(&proj.id)?
            .ok_or("project should exist")?;
        assert_eq!(detail.segments.len(), 2);
        assert_eq!(
            detail
                .speakers
                .first()
                .ok_or("missing speaker")?
                .display_name,
            "Анна"
        );

        let hits = storage.search_transcripts("ClickHouse", 10)?;
        assert_eq!(hits.len(), 1);
        assert_eq!(
            hits.first().ok_or("missing search hit")?.segment_id,
            "seg-1"
        );

        // Settings persistence roundtrip
        let mut settings = storage.load_settings()?;
        settings.diarization_enabled = false;
        settings.vocab_boost_strength = 0.9;
        storage.save_settings(settings)?;
        let reloaded = storage.load_settings()?;
        assert!(!reloaded.diarization_enabled);
        assert!((reloaded.vocab_boost_strength - 0.9).abs() < 1e-5);

        // AI settings persistence with empty optional api_key
        let ai_cfg = AiSettings {
            base_url: "http://127.0.0.1:11434/v1".to_string(),
            api_key: String::new(),
            model_name: "qwen2.5:14b".to_string(),
            system_prompt_preset: "technical_deep_dive".to_string(),
            temperature: 0.2,
        };
        storage.save_ai_settings(&ai_cfg)?;
        let ai_reloaded = storage.load_ai_settings()?;
        assert_eq!(ai_reloaded.api_key, "");
        assert_eq!(ai_reloaded.model_name, "qwen2.5:14b");

        // Multi-pass & AI summary persistence
        storage.save_transcript_pass(&proj.id, 2, "beam + словарь", "BeamSearch", &segments)?;
        storage.save_project_summary(&ProjectSummaryRecord {
            project_id: proj.id.clone(),
            model_name: "qwen2.5:14b".to_string(),
            preset: "meetup_standard".to_string(),
            include_extra_passes: true,
            custom_instructions: None,
            content_md: "## краткое резюме\nГотово.".to_string(),
            created_at: 100,
            updated_at: 100,
        })?;
        let refreshed = storage
            .get_project(&proj.id)?
            .ok_or("project should exist")?;
        assert_eq!(refreshed.passes.len(), 1);
        assert_eq!(
            refreshed.passes.first().ok_or("missing pass")?.pass_number,
            2
        );
        assert!(refreshed.ai_summary.is_some());
        assert_eq!(refreshed.summary.extra_pass_count, 1);
        assert!(refreshed.summary.has_ai_summary);

        Ok(())
    }
}
