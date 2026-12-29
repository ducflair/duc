//! Reads DUC document state from an open SQLite connection.
//!
//! File and stream handling lives in [`crate::session`]; this module owns the
//! SQL-to-type mapping once a database connection already exists.

use rusqlite::{params, Connection};
use std::collections::HashMap;

use crate::db;
use crate::external_file_chunks::{self, ExternalFileChunkError};
use crate::types::*;

#[derive(Debug)]
pub enum ParseError {
    Db(db::DbError),
    Sqlite(rusqlite::Error),
    Io(String),
    InvalidData(String),
}

impl std::fmt::Display for ParseError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ParseError::Db(e) => write!(f, "db: {e}"),
            ParseError::Sqlite(e) => write!(f, "sqlite: {e}"),
            ParseError::Io(e) => write!(f, "io: {e}"),
            ParseError::InvalidData(e) => write!(f, "invalid data: {e}"),
        }
    }
}

impl std::error::Error for ParseError {}

impl From<db::DbError> for ParseError {
    fn from(e: db::DbError) -> Self {
        ParseError::Db(e)
    }
}
impl From<rusqlite::Error> for ParseError {
    fn from(e: rusqlite::Error) -> Self {
        ParseError::Sqlite(e)
    }
}
impl From<ExternalFileChunkError> for ParseError {
    fn from(e: ExternalFileChunkError) -> Self {
        match e {
            ExternalFileChunkError::Sqlite(e) => ParseError::Sqlite(e),
            ExternalFileChunkError::Io(e) => ParseError::Io(e.to_string()),
            ExternalFileChunkError::InvalidData(e) => ParseError::InvalidData(e),
        }
    }
}

pub type ParseResult<T> = Result<T, ParseError>;
pub(crate) fn read_document_state_from_connection(
    conn: &Connection,
) -> ParseResult<ExportedDataState> {
    with_read_transaction(conn, |conn| {
        let mut state = read_state_from_connection(conn, false)?;
        state.external_files = read_external_file_metadata(conn)?;
        crate::external_file_locators::read(conn, &mut state.external_files)?;
        Ok(state)
    })
}

/// Runs a multi-statement read inside one read transaction.
///
/// In autocommit mode every statement is its own transaction, so SQLite
/// re-acquires its lock and revalidates the page cache per element query. On the
/// browser OPFS VFS that overhead made a 3k-element read ~50x slower than the
/// same read inside a single transaction.
fn with_read_transaction<T>(
    conn: &Connection,
    read: impl FnOnce(&Connection) -> ParseResult<T>,
) -> ParseResult<T> {
    if !conn.is_autocommit() {
        return read(conn);
    }
    conn.execute_batch("BEGIN DEFERRED")?;
    let result = read(conn);
    let end = conn.execute_batch(if result.is_ok() { "COMMIT" } else { "ROLLBACK" });
    let state = result?;
    end?;
    Ok(state)
}

fn read_state_from_connection(
    conn: &Connection,
    include_external_files: bool,
) -> ParseResult<ExportedDataState> {
    let (id, version, source, data_type, thumbnail) = read_document(&conn)?;
    let charter = read_charter(&conn)?;
    let issues = read_issues(&conn)?;
    let duc_global_state = read_global_state(&conn)?;
    let duc_local_state = read_local_state(&conn)?;
    let dictionary = read_dictionary(&conn)?;
    let layers = read_layers(&conn)?;
    let groups = read_groups(&conn)?;
    let regions = read_regions(&conn)?;
    let (blocks, block_instances, block_collections) = read_blocks(&conn)?;
    let elements = read_elements(&conn)?;
    let version_graph = read_version_graph(&conn)?;
    let (mut external_files, external_files_data) = if include_external_files {
        read_external_files(&conn)?
    } else {
        (None, None)
    };

    crate::external_file_locators::read(conn, &mut external_files)?;
    Ok(ExportedDataState {
        id,
        version,
        source,
        data_type,
        dictionary,
        thumbnail,
        charter,
        issues,
        elements,
        blocks,
        block_instances,
        block_collections,
        groups,
        regions,
        layers,
        duc_local_state,
        duc_global_state,
        version_graph,
        external_files,
        external_files_data,
    })
}

pub(crate) fn list_external_files_from_connection(
    conn: &Connection,
) -> ParseResult<Vec<ExternalFileMeta>> {
    let has_revisions_table: bool = conn.prepare(
        "SELECT count(*) FROM sqlite_master WHERE type='table' AND name='external_file_revisions'"
    )?.query_row([], |row| row.get::<_, i32>(0)).unwrap_or(0) > 0;

    if has_revisions_table {
        let mut stmt = conn.prepare(
            "SELECT f.id, f.active_revision_id, r.mime_type, r.created, r.last_retrieved, f.version
             FROM external_files f
             JOIN external_file_revisions r ON r.id = f.active_revision_id",
        )?;
        let files: Vec<ExternalFileMeta> = stmt
            .query_map([], |row| {
                Ok(ExternalFileMeta {
                    id: row.get(0)?,
                    active_revision_id: Some(row.get(1)?),
                    mime_type: row.get(2)?,
                    created: row.get(3)?,
                    last_retrieved: row.get(4)?,
                    version: row.get(5)?,
                })
            })?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(files)
    } else {
        // Legacy schema flat table.
        let mut stmt = conn.prepare(
            "SELECT id, mime_type, created, last_retrieved, version FROM external_files",
        )?;
        let files: Vec<ExternalFileMeta> = stmt
            .query_map([], |row| {
                Ok(ExternalFileMeta {
                    id: row.get(0)?,
                    active_revision_id: None,
                    mime_type: row.get(1)?,
                    created: row.get(2)?,
                    last_retrieved: row.get(3)?,
                    version: row.get(4)?,
                })
            })?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(files)
    }
}

// ─── Enum helpers ────────────────────────────────────────────────────────────

fn int_to_vertical_align(v: i32) -> VERTICAL_ALIGN {
    match v {
        10 => VERTICAL_ALIGN::TOP,
        11 => VERTICAL_ALIGN::MIDDLE,
        12 => VERTICAL_ALIGN::BOTTOM,
        _ => VERTICAL_ALIGN::TOP,
    }
}
fn int_to_text_align(v: i32) -> TEXT_ALIGN {
    match v {
        10 => TEXT_ALIGN::LEFT,
        11 => TEXT_ALIGN::CENTER,
        12 => TEXT_ALIGN::RIGHT,
        _ => TEXT_ALIGN::LEFT,
    }
}
fn int_to_line_spacing_type(v: i32) -> LINE_SPACING_TYPE {
    match v {
        10 => LINE_SPACING_TYPE::AT_LEAST,
        11 => LINE_SPACING_TYPE::EXACTLY,
        12 => LINE_SPACING_TYPE::MULTIPLE,
        _ => LINE_SPACING_TYPE::AT_LEAST,
    }
}
fn int_to_stroke_placement(v: i32) -> STROKE_PLACEMENT {
    match v {
        10 => STROKE_PLACEMENT::INSIDE,
        11 => STROKE_PLACEMENT::CENTER,
        12 => STROKE_PLACEMENT::OUTSIDE,
        _ => STROKE_PLACEMENT::CENTER,
    }
}
fn int_to_stroke_preference(v: i32) -> STROKE_PREFERENCE {
    match v {
        10 => STROKE_PREFERENCE::SOLID,
        11 => STROKE_PREFERENCE::DASHED,
        12 => STROKE_PREFERENCE::DOTTED,
        13 => STROKE_PREFERENCE::CUSTOM,
        _ => STROKE_PREFERENCE::SOLID,
    }
}
fn int_to_stroke_side_preference(v: i32) -> STROKE_SIDE_PREFERENCE {
    match v {
        10 => STROKE_SIDE_PREFERENCE::TOP,
        11 => STROKE_SIDE_PREFERENCE::BOTTOM,
        12 => STROKE_SIDE_PREFERENCE::LEFT,
        13 => STROKE_SIDE_PREFERENCE::RIGHT,
        14 => STROKE_SIDE_PREFERENCE::CUSTOM,
        15 => STROKE_SIDE_PREFERENCE::ALL,
        _ => STROKE_SIDE_PREFERENCE::ALL,
    }
}
fn int_to_stroke_cap(v: i32) -> STROKE_CAP {
    match v {
        10 => STROKE_CAP::BUTT,
        11 => STROKE_CAP::ROUND,
        12 => STROKE_CAP::SQUARE,
        _ => STROKE_CAP::ROUND,
    }
}
fn int_to_stroke_join(v: i32) -> STROKE_JOIN {
    match v {
        10 => STROKE_JOIN::MITER,
        11 => STROKE_JOIN::ROUND,
        12 => STROKE_JOIN::BEVEL,
        _ => STROKE_JOIN::ROUND,
    }
}
fn int_to_line_head(v: i32) -> LINE_HEAD {
    match v {
        10 => LINE_HEAD::ARROW,
        11 => LINE_HEAD::BAR,
        12 => LINE_HEAD::CIRCLE,
        13 => LINE_HEAD::CIRCLE_OUTLINED,
        14 => LINE_HEAD::TRIANGLE,
        15 => LINE_HEAD::TRIANGLE_OUTLINED,
        16 => LINE_HEAD::DIAMOND,
        17 => LINE_HEAD::DIAMOND_OUTLINED,
        18 => LINE_HEAD::CROSS,
        19 => LINE_HEAD::OPEN_ARROW,
        20 => LINE_HEAD::REVERSED_ARROW,
        21 => LINE_HEAD::REVERSED_TRIANGLE,
        22 => LINE_HEAD::REVERSED_TRIANGLE_OUTLINED,
        23 => LINE_HEAD::CONE,
        24 => LINE_HEAD::HALF_CONE,
        _ => LINE_HEAD::ARROW,
    }
}
fn int_to_bezier_mirroring(v: i32) -> BEZIER_MIRRORING {
    match v {
        10 => BEZIER_MIRRORING::NONE,
        11 => BEZIER_MIRRORING::ANGLE,
        12 => BEZIER_MIRRORING::ANGLE_LENGTH,
        _ => BEZIER_MIRRORING::NONE,
    }
}
fn int_to_blending(v: i32) -> BLENDING {
    match v {
        11 => BLENDING::MULTIPLY,
        12 => BLENDING::SCREEN,
        13 => BLENDING::OVERLAY,
        14 => BLENDING::DARKEN,
        15 => BLENDING::LIGHTEN,
        16 => BLENDING::DIFFERENCE,
        17 => BLENDING::EXCLUSION,
        _ => BLENDING::MULTIPLY,
    }
}
fn int_to_content_preference(v: i32) -> ELEMENT_CONTENT_PREFERENCE {
    match v {
        12 => ELEMENT_CONTENT_PREFERENCE::SOLID,
        14 => ELEMENT_CONTENT_PREFERENCE::FILL,
        15 => ELEMENT_CONTENT_PREFERENCE::FIT,
        16 => ELEMENT_CONTENT_PREFERENCE::TILE,
        17 => ELEMENT_CONTENT_PREFERENCE::STRETCH,
        18 => ELEMENT_CONTENT_PREFERENCE::HATCH,
        _ => ELEMENT_CONTENT_PREFERENCE::SOLID,
    }
}
fn int_to_hatch_style(v: i32) -> HATCH_STYLE {
    match v {
        10 => HATCH_STYLE::NORMAL,
        11 => HATCH_STYLE::OUTER,
        12 => HATCH_STYLE::IGNORE,
        _ => HATCH_STYLE::NORMAL,
    }
}
fn int_to_image_status(v: i32) -> IMAGE_STATUS {
    match v {
        10 => IMAGE_STATUS::PENDING,
        11 => IMAGE_STATUS::SAVED,
        12 => IMAGE_STATUS::ERROR,
        _ => IMAGE_STATUS::PENDING,
    }
}
fn int_to_boolean_operation(v: i32) -> BOOLEAN_OPERATION {
    match v {
        10 => BOOLEAN_OPERATION::UNION,
        11 => BOOLEAN_OPERATION::SUBTRACT,
        12 => BOOLEAN_OPERATION::INTERSECT,
        13 => BOOLEAN_OPERATION::EXCLUDE,
        _ => BOOLEAN_OPERATION::UNION,
    }
}

/// Unpack a BLOB of little-endian f64 values.
fn blob_to_f64_vec(blob: &[u8]) -> Vec<f64> {
    blob.chunks_exact(8)
        .map(|c| f64::from_le_bytes(c.try_into().unwrap()))
        .collect()
}

/// Unpack a BLOB of little-endian f32 values.
fn blob_to_f32_vec(blob: &[u8]) -> Vec<f32> {
    blob.chunks_exact(4)
        .map(|c| f32::from_le_bytes(c.try_into().unwrap()))
        .collect()
}

// ─── duc_document ────────────────────────────────────────────────────────────

fn read_document(
    conn: &Connection,
) -> ParseResult<(Option<String>, String, String, String, Option<Vec<u8>>)> {
    let mut stmt =
        conn.prepare("SELECT id, version, source, data_type, thumbnail FROM duc_document LIMIT 1")?;
    let result = stmt.query_row([], |row| {
        let id: String = row.get(0)?;
        let version: String = row.get(1)?;
        let source: String = row.get(2)?;
        let data_type: String = row.get(3)?;
        let thumbnail: Option<Vec<u8>> = row.get(4)?;
        let id_opt = if id.is_empty() { None } else { Some(id) };
        Ok((id_opt, version, source, data_type, thumbnail))
    });

    match result {
        Ok(v) => Ok(v),
        Err(rusqlite::Error::QueryReturnedNoRows) => {
            Ok((None, String::new(), String::new(), String::new(), None))
        }
        Err(e) => Err(e.into()),
    }
}

fn str_to_charter_phase(value: &str) -> DucCharterPhase {
    match value {
        "review" => DucCharterPhase::Review,
        "delivery" => DucCharterPhase::Delivery,
        "closed" => DucCharterPhase::Closed,
        _ => DucCharterPhase::Intent,
    }
}

fn str_to_issue_status(value: &str) -> DucIssueStatus {
    match value {
        "closed" => DucIssueStatus::Closed,
        "dismissed" => DucIssueStatus::Dismissed,
        _ => DucIssueStatus::Open,
    }
}

fn read_charter(conn: &Connection) -> ParseResult<Option<DucCharter>> {
    if !table_exists(conn, "duc_charter")? {
        return Ok(None);
    }

    let result = conn.query_row(
        "SELECT title, description, objective, phase, closed_reason, updated_at FROM duc_charter WHERE id = 1",
        [],
        |row| {
            let phase: String = row.get(3)?;
            Ok(DucCharter {
                title: row.get(0)?,
                description: row.get(1)?,
                objective: row.get(2)?,
                phase: str_to_charter_phase(&phase),
                phase_history: Vec::new(),
                closed_reason: row.get(4)?,
                requirements: Vec::new(),
                constraints: Vec::new(),
                decisions: Vec::new(),
                stakeholders: None,
                updated_at: row.get(5)?,
            })
        },
    );

    let mut charter = match result {
        Ok(charter) => charter,
        Err(rusqlite::Error::QueryReturnedNoRows) => return Ok(None),
        Err(e) => return Err(e.into()),
    };

    if table_exists(conn, "duc_charter_phase_history")? {
        let mut stmt = conn.prepare("SELECT id, previous_phase, phase, changed_at, closed_reason FROM duc_charter_phase_history ORDER BY sort_order")?;
        charter.phase_history = stmt.query_map([], |row| Ok(DucCharterPhaseChange {
            id: row.get(0)?,
            previous_phase: str_to_charter_phase(&row.get::<_, String>(1)?),
            phase: str_to_charter_phase(&row.get::<_, String>(2)?),
            changed_at: row.get(3)?,
            closed_reason: row.get(4)?,
        }))?.collect::<Result<_, _>>()?;
    }
    charter.requirements = read_charter_requirements(conn)?;
    charter.constraints = read_charter_constraints(conn)?;
    charter.decisions = read_charter_decisions(conn)?;
    let stakeholders = read_charter_stakeholders(conn)?;
    charter.stakeholders = if stakeholders.is_empty() {
        None
    } else {
        Some(stakeholders)
    };

    Ok(Some(charter))
}

fn read_charter_requirements(conn: &Connection) -> ParseResult<Vec<DucCharterRequirement>> {
    let mut stmt = conn
        .prepare("SELECT id, statement, must FROM duc_charter_requirements ORDER BY sort_order")?;
    let rows = stmt.query_map([], |row| {
        Ok(DucCharterRequirement {
            id: row.get(0)?,
            statement: row.get(1)?,
            must: row.get::<_, i32>(2)? != 0,
            acceptance_criteria: None,
        })
    })?;

    let mut requirements = Vec::new();
    for row in rows {
        let mut requirement = row?;
        let criteria = read_string_list(
            conn,
            "SELECT criterion FROM duc_charter_requirement_acceptance_criteria WHERE requirement_id = ?1 ORDER BY sort_order",
            &requirement.id,
        )?;
        requirement.acceptance_criteria = if criteria.is_empty() {
            None
        } else {
            Some(criteria)
        };
        requirements.push(requirement);
    }
    Ok(requirements)
}

fn read_charter_constraints(conn: &Connection) -> ParseResult<Vec<DucCharterConstraint>> {
    let mut stmt = conn
        .prepare("SELECT id, statement, hard FROM duc_charter_constraints ORDER BY sort_order")?;
    let constraints = stmt
        .query_map([], |row| {
            Ok(DucCharterConstraint {
                id: row.get(0)?,
                statement: row.get(1)?,
                hard: row.get::<_, i32>(2)? != 0,
            })
        })?
        .collect::<Result<Vec<_>, _>>()?;
    Ok(constraints)
}

fn read_charter_decisions(conn: &Connection) -> ParseResult<Vec<DucCharterDecision>> {
    let mut stmt = conn.prepare(
        "SELECT id, accepted, decision, rationale, decided_at FROM duc_charter_decisions ORDER BY sort_order"
    )?;
    let rows = stmt.query_map([], |row| {
        Ok(DucCharterDecision {
            id: row.get(0)?,
            accepted: row.get::<_, i32>(1)? != 0,
            decision: row.get(2)?,
            rationale: row.get(3)?,
            issue_ids: None,
            decided_at: row.get(4)?,
        })
    })?;

    let mut decisions = Vec::new();
    for row in rows {
        let mut decision = row?;
        let issue_ids = read_string_list(
            conn,
            "SELECT issue_id FROM duc_charter_decision_issue_ids WHERE decision_id = ?1 ORDER BY sort_order",
            &decision.id,
        )?;
        decision.issue_ids = if issue_ids.is_empty() {
            None
        } else {
            Some(issue_ids)
        };
        decisions.push(decision);
    }
    Ok(decisions)
}

fn read_charter_stakeholders(conn: &Connection) -> ParseResult<Vec<DucCharterStakeholder>> {
    let mut stmt = conn.prepare(
        "SELECT actor_identifier, actor_name, role FROM duc_charter_stakeholders ORDER BY sort_order"
    )?;
    let stakeholders = stmt
        .query_map([], |row| {
            Ok(DucCharterStakeholder {
                actor: Actor {
                    identifier: row.get(0)?,
                    name: row.get(1)?,
                },
                role: row.get(2)?,
            })
        })?
        .collect::<Result<Vec<_>, _>>()?;
    Ok(stakeholders)
}

fn read_issues(conn: &Connection) -> ParseResult<Vec<DucIssue>> {
    if !table_exists(conn, "duc_issues")? {
        return Ok(Vec::new());
    }

    let mut stmt = conn.prepare(
        "SELECT id, local_id, title, status, dismissed_reason, due_date, author_id,
                created_at, updated_at, deleted_at
         FROM duc_issues ORDER BY sort_order, local_id",
    )?;
    let rows = stmt.query_map([], |row| {
        let status: String = row.get(3)?;
        Ok(DucIssue {
            id: row.get(0)?,
            local_id: row.get(1)?,
            title: row.get(2)?,
            status: str_to_issue_status(&status),
            dismissed_reason: row.get(4)?,
            messages: Vec::new(),
            due_date: row.get(5)?,
            anchor: None,
            author_id: row.get(6)?,
            assignee_ids: None,
            follower_ids: None,
            created_at: row.get(7)?,
            updated_at: row.get(8)?,
            deleted_at: row.get(9)?,
        })
    })?;

    let mut issues = Vec::new();
    for row in rows {
        let mut issue = row?;
        issue.assignee_ids = optional_string_list(read_issue_actor_ids(
            conn,
            "duc_issue_assignees",
            &issue.id,
        )?);
        issue.follower_ids = optional_string_list(read_issue_actor_ids(
            conn,
            "duc_issue_followers",
            &issue.id,
        )?);
        issue.messages = read_issue_messages(conn, &issue.id)?;
        issue.anchor = read_issue_anchor(conn, &issue.id)?;
        issues.push(issue);
    }
    Ok(issues)
}

fn optional_string_list(list: Vec<String>) -> Option<Vec<String>> {
    if list.is_empty() {
        None
    } else {
        Some(list)
    }
}

fn read_issue_actor_ids(
    conn: &Connection,
    table: &str,
    issue_id: &str,
) -> ParseResult<Vec<String>> {
    let sql =
        format!("SELECT actor_identifier FROM {table} WHERE issue_id = ?1 ORDER BY sort_order");
    let mut stmt = conn.prepare_cached(&sql)?;
    let actor_ids = stmt
        .query_map(params![issue_id], |row| row.get(0))?
        .collect::<Result<Vec<_>, _>>()?;
    Ok(actor_ids)
}

fn read_issue_messages(conn: &Connection, issue_id: &str) -> ParseResult<Vec<DucIssueMessage>> {
    let mut stmt = conn.prepare_cached(
        "SELECT id, author_identifier, author_name, content, reply_to_id,
                created_at, edited_at, deleted_at
         FROM duc_issue_messages WHERE issue_id = ?1 ORDER BY sort_order",
    )?;
    let rows = stmt.query_map(params![issue_id], |row| {
        Ok(DucIssueMessage {
            id: row.get(0)?,
            author: Actor {
                identifier: row.get(1)?,
                name: row.get(2)?,
            },
            content: row.get(3)?,
            reply_to_id: row.get(4)?,
            reactions: None,
            created_at: row.get(5)?,
            edited_at: row.get(6)?,
            deleted_at: row.get(7)?,
        })
    })?;

    let mut messages = Vec::new();
    for row in rows {
        let mut message = row?;
        message.reactions = read_issue_message_reactions(conn, &message.id)?;
        messages.push(message);
    }
    Ok(messages)
}

fn read_issue_message_reactions(
    conn: &Connection,
    message_id: &str,
) -> ParseResult<Option<HashMap<String, Vec<String>>>> {
    let mut stmt = conn.prepare_cached(
        "SELECT emoji, actor_identifier
         FROM duc_issue_message_reactions WHERE message_id = ?1 ORDER BY emoji, sort_order",
    )?;
    let rows = stmt.query_map(params![message_id], |row| {
        Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
    })?;

    let mut reactions: HashMap<String, Vec<String>> = HashMap::new();
    for row in rows {
        let (emoji, actor_identifier) = row?;
        reactions.entry(emoji).or_default().push(actor_identifier);
    }
    Ok(if reactions.is_empty() {
        None
    } else {
        Some(reactions)
    })
}

fn read_issue_anchor(conn: &Connection, issue_id: &str) -> ParseResult<Option<DucIssueAnchor>> {
    let mut stmt = conn.prepare_cached(
        "SELECT anchor_type, canvas_x, canvas_y, element_id, anchor_x, anchor_y,
                model_point_x, model_point_y, model_point_z, model_normal_x, model_normal_y,
                model_normal_z, topology_id
         FROM duc_issue_anchors WHERE issue_id = ?1",
    )?;
    let result = stmt.query_row(params![issue_id], |row| {
        let anchor_type: String = row.get(0)?;
        match anchor_type.as_str() {
            "canvas" => Ok(DucIssueAnchor::Canvas {
                x: row.get::<_, Option<f64>>(1)?.unwrap_or(0.0),
                y: row.get::<_, Option<f64>>(2)?.unwrap_or(0.0),
            }),
            "element" => Ok(DucIssueAnchor::Element {
                element_id: row.get::<_, Option<String>>(3)?.unwrap_or_default(),
                anchor_x: row.get(4)?,
                anchor_y: row.get(5)?,
            }),
            "model" => {
                let normal_x: Option<f64> = row.get(9)?;
                Ok(DucIssueAnchor::Model {
                    element_id: row.get::<_, Option<String>>(3)?.unwrap_or_default(),
                    point: [
                        row.get::<_, Option<f64>>(6)?.unwrap_or(0.0),
                        row.get::<_, Option<f64>>(7)?.unwrap_or(0.0),
                        row.get::<_, Option<f64>>(8)?.unwrap_or(0.0),
                    ],
                    normal: normal_x.map(|x| {
                        [
                            x,
                            row.get::<_, Option<f64>>(10).ok().flatten().unwrap_or(0.0),
                            row.get::<_, Option<f64>>(11).ok().flatten().unwrap_or(0.0),
                        ]
                    }),
                    viewer_state: None,
                    topology_id: row.get(12)?,
                })
            }
            _ => Ok(DucIssueAnchor::Canvas {
                x: 0.0,
                y: 0.0,
            }),
        }
    });

    let mut anchor = match result {
        Ok(anchor) => anchor,
        Err(rusqlite::Error::QueryReturnedNoRows) => return Ok(None),
        Err(e) => return Err(e.into()),
    };

    if let DucIssueAnchor::Model {
        ref mut viewer_state,
        ..
    } = anchor
    {
        *viewer_state = read_model_viewer_state(conn, "issue_anchor", issue_id)?;
    }

    Ok(Some(anchor))
}

// ─── duc_global_state ────────────────────────────────────────────────────────

fn read_global_state(conn: &Connection) -> ParseResult<Option<DucGlobalState>> {
    let mut stmt = conn.prepare(
        "SELECT view_background_color, lock_background_color
         FROM duc_global_state WHERE id = 1",
    )?;
    let result = stmt.query_row([], |row| {
        Ok(DucGlobalState {
            view_background_color: row.get(0)?,
            lock_background_color: row.get(1)?,
        })
    });

    match result {
        Ok(gs) => Ok(Some(gs)),
        Err(rusqlite::Error::QueryReturnedNoRows) => Ok(None),
        Err(e) => Err(e.into()),
    }
}

// ─── duc_local_state ─────────────────────────────────────────────────────────

fn read_local_state(conn: &Connection) -> ParseResult<Option<DucLocalState>> {
    let mut stmt = conn.prepare(
        "SELECT scroll_x, scroll_y, zoom, is_binding_enabled,
                current_item_opacity, current_item_font_family, current_item_font_size,
                current_item_text_align, current_item_roundness,
                start_head_type, start_head_block_id, start_head_size,
                end_head_type, end_head_block_id, end_head_size,
                pen_mode, view_mode_enabled, objects_snap_mode_enabled,
                grid_mode_enabled, outline_mode_enabled, manual_save_mode,
                decimal_places
         FROM duc_local_state WHERE id = 1",
    )?;
    let result = stmt.query_row([], |row| {
        let start_head_type: Option<i32> = row.get(9)?;
        let start_head = match start_head_type {
            Some(_) => Some(DucHead {
                head_type: row.get::<_, Option<i32>>(9)?.map(int_to_line_head),
                block_id: row.get(10)?,
                size: row.get::<_, Option<f64>>(11)?.unwrap_or(1.0),
            }),
            None => None,
        };

        let end_head_type: Option<i32> = row.get(12)?;
        let end_head = match end_head_type {
            Some(_) => Some(DucHead {
                head_type: row.get::<_, Option<i32>>(12)?.map(int_to_line_head),
                block_id: row.get(13)?,
                size: row.get::<_, Option<f64>>(14)?.unwrap_or(1.0),
            }),
            None => None,
        };

        Ok(DucLocalState {
            scroll_x: row.get(0)?,
            scroll_y: row.get(1)?,
            zoom: row.get(2)?,
            is_binding_enabled: row.get::<_, i32>(3)? != 0,
            current_item_stroke: None,     // loaded below
            current_item_background: None, // loaded below
            current_item_opacity: row.get(4)?,
            current_item_font_family: row.get(5)?,
            current_item_font_size: row.get(6)?,
            current_item_text_align: int_to_text_align(row.get(7)?),
            current_item_start_line_head: start_head,
            current_item_end_line_head: end_head,
            current_item_roundness: row.get(8)?,
            pen_mode: row.get::<_, i32>(15)? != 0,
            view_mode_enabled: row.get::<_, i32>(16)? != 0,
            objects_snap_mode_enabled: row.get::<_, i32>(17)? != 0,
            grid_mode_enabled: row.get::<_, i32>(18)? != 0,
            outline_mode_enabled: row.get::<_, i32>(19)? != 0,
            manual_save_mode: row.get::<_, i32>(20)? != 0,
            decimal_places: row.get(21)?,
        })
    });

    match result {
        Ok(mut ls) => {
            let strokes = read_strokes(conn, "local_state", "1")?;
            ls.current_item_stroke = strokes.into_iter().next();
            let bgs = read_backgrounds(conn, "local_state", "1")?;
            ls.current_item_background = bgs.into_iter().next();
            Ok(Some(ls))
        }
        Err(rusqlite::Error::QueryReturnedNoRows) => Ok(None),
        Err(e) => Err(e.into()),
    }
}

// ─── dictionary ──────────────────────────────────────────────────────────────

fn read_dictionary(conn: &Connection) -> ParseResult<Option<HashMap<String, String>>> {
    let mut stmt = conn.prepare("SELECT key, value FROM document_dictionary")?;
    let mut map = HashMap::new();
    let rows = stmt.query_map([], |row| {
        Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
    })?;
    for row in rows {
        let (k, v) = row?;
        map.insert(k, v);
    }

    if map.is_empty() {
        Ok(None)
    } else {
        Ok(Some(map))
    }
}

// ─── layers, groups, regions ─────────────────────────────────────────────────

fn read_stack_base(conn: &Connection, id: &str) -> ParseResult<DucStackBase> {
    let mut stmt = conn.prepare_cached(
        "SELECT label, description, is_collapsed, is_plot, is_visible, locked, opacity
         FROM stack_properties WHERE id = ?1",
    )?;
    Ok(stmt.query_row(params![id], |row| {
        Ok(DucStackBase {
            label: row.get(0)?,
            description: row.get(1)?,
            is_collapsed: row.get::<_, i32>(2)? != 0,
            is_plot: row.get::<_, i32>(3)? != 0,
            is_visible: row.get::<_, i32>(4)? != 0,
            locked: row.get::<_, i32>(5)? != 0,
            styles: DucStackLikeStyles {
                opacity: row.get(6)?,
            },
        })
    })?)
}

fn read_layers(conn: &Connection) -> ParseResult<Vec<DucLayer>> {
    let mut stmt = conn.prepare("SELECT id, readonly FROM layers")?;
    let rows: Vec<(String, i32)> = stmt
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?
        .collect::<Result<Vec<_>, _>>()?;

    let mut layers = Vec::with_capacity(rows.len());
    for (id, readonly) in rows {
        let stack_base = read_stack_base(conn, &id)?;

        let strokes = read_strokes(conn, "layer", &id)?;
        let bgs = read_backgrounds(conn, "layer", &id)?;
        let overrides = if !strokes.is_empty() || !bgs.is_empty() {
            Some(DucLayerOverrides {
                stroke: strokes.into_iter().next().unwrap_or_else(default_stroke),
                background: bgs.into_iter().next().unwrap_or_else(default_background),
            })
        } else {
            None
        };

        layers.push(DucLayer {
            id,
            stack_base,
            readonly: readonly != 0,
            overrides,
        });
    }
    Ok(layers)
}

fn read_groups(conn: &Connection) -> ParseResult<Vec<DucGroup>> {
    let mut stmt = conn.prepare("SELECT id FROM groups")?;
    let ids: Vec<String> = stmt
        .query_map([], |row| row.get(0))?
        .collect::<Result<Vec<_>, _>>()?;

    let mut groups = Vec::with_capacity(ids.len());
    for id in ids {
        let stack_base = read_stack_base(conn, &id)?;
        groups.push(DucGroup { id, stack_base });
    }
    Ok(groups)
}

fn read_regions(conn: &Connection) -> ParseResult<Vec<DucRegion>> {
    let mut stmt = conn.prepare("SELECT id, boolean_operation FROM regions")?;
    let rows: Vec<(String, i32)> = stmt
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?
        .collect::<Result<Vec<_>, _>>()?;

    let mut regions = Vec::with_capacity(rows.len());
    for (id, bool_op) in rows {
        let stack_base = read_stack_base(conn, &id)?;
        regions.push(DucRegion {
            id,
            stack_base,
            boolean_operation: int_to_boolean_operation(bool_op),
        });
    }
    Ok(regions)
}

// ─── blocks ──────────────────────────────────────────────────────────────────

fn read_blocks(
    conn: &Connection,
) -> ParseResult<(
    Vec<DucBlock>,
    Vec<DucBlockInstance>,
    Vec<DucBlockCollection>,
)> {
    // Blocks
    let mut b_stmt = conn.prepare("SELECT id, label, description, version FROM blocks")?;
    let blocks: Vec<DucBlock> = b_stmt
        .query_map([], |row| {
            let id: String = row.get(0)?;
            Ok((id, row.get(1)?, row.get(2)?, row.get(3)?))
        })?
        .collect::<Result<Vec<(String, String, Option<String>, i32)>, _>>()?
        .into_iter()
        .map(|(id, label, description, version)| {
            let (metadata, thumbnail) =
                read_block_metadata(conn, "block", &id).unwrap_or((None, None));
            DucBlock {
                id,
                label,
                description,
                version,
                metadata,
                thumbnail,
            }
        })
        .collect();

    // Block instances
    let mut i_stmt = conn.prepare(
        "SELECT id, block_id, version, dup_rows, dup_cols, dup_row_spacing, dup_col_spacing
         FROM block_instances",
    )?;
    let instances: Vec<DucBlockInstance> = i_stmt
        .query_map([], |row| {
            let id: String = row.get(0)?;
            let dup_rows: Option<i32> = row.get(3)?;
            let duplication_array = dup_rows.map(|rows| DucBlockDuplicationArray {
                rows,
                cols: row.get::<_, i32>(4).unwrap_or(1),
                row_spacing: row.get::<_, f64>(5).unwrap_or(0.0),
                col_spacing: row.get::<_, f64>(6).unwrap_or(0.0),
            });
            Ok(DucBlockInstance {
                id: id.clone(),
                block_id: row.get(1)?,
                version: row.get(2)?,
                element_overrides: None, // loaded below
                duplication_array,
            })
        })?
        .collect::<Result<Vec<_>, _>>()?;

    let instances: Vec<DucBlockInstance> = instances
        .into_iter()
        .map(|mut inst| {
            let mut ov_stmt = conn
                .prepare_cached(
                    "SELECT key, value FROM block_instance_overrides WHERE instance_id = ?1",
                )
                .unwrap();
            let overrides: Vec<StringValueEntry> = ov_stmt
                .query_map(params![inst.id], |row| {
                    Ok(StringValueEntry {
                        key: row.get(0)?,
                        value: row.get(1)?,
                    })
                })
                .unwrap()
                .collect::<Result<Vec<_>, _>>()
                .unwrap_or_default();
            inst.element_overrides = if overrides.is_empty() {
                None
            } else {
                Some(overrides)
            };
            inst
        })
        .collect();

    // Block collections
    let mut c_stmt = conn.prepare("SELECT id, label FROM block_collections")?;
    let collections: Vec<DucBlockCollection> = c_stmt
        .query_map([], |row| {
            let id: String = row.get(0)?;
            Ok((id, row.get(1)?))
        })?
        .collect::<Result<Vec<(String, String)>, _>>()?
        .into_iter()
        .map(|(id, label)| {
            let (metadata, thumbnail) =
                read_block_metadata(conn, "collection", &id).unwrap_or((None, None));
            let mut e_stmt = conn.prepare_cached(
            "SELECT child_id, is_collection FROM block_collection_entries WHERE collection_id = ?1"
        ).unwrap();
            let children: Vec<DucBlockCollectionEntry> = e_stmt
                .query_map(params![id], |row| {
                    Ok(DucBlockCollectionEntry {
                        id: row.get(0)?,
                        is_collection: row.get::<_, i32>(1)? != 0,
                    })
                })
                .unwrap()
                .collect::<Result<Vec<_>, _>>()
                .unwrap_or_default();
            DucBlockCollection {
                id,
                label,
                children,
                metadata,
                thumbnail,
            }
        })
        .collect();

    Ok((blocks, instances, collections))
}

fn read_block_metadata(
    conn: &Connection,
    owner_type: &str,
    owner_id: &str,
) -> ParseResult<(Option<DucBlockMetadata>, Option<Vec<u8>>)> {
    let mut stmt = conn.prepare_cached(
        "SELECT source, usage_count, created_at, updated_at, localization, thumbnail
         FROM block_metadata WHERE owner_type = ?1 AND owner_id = ?2",
    )?;
    let result = stmt.query_row(params![owner_type, owner_id], |row| {
        Ok((
            DucBlockMetadata {
                source: row.get(0)?,
                usage_count: row.get(1)?,
                created_at: row.get(2)?,
                updated_at: row.get(3)?,
                localization: row.get(4)?,
            },
            row.get::<_, Option<Vec<u8>>>(5)?,
        ))
    });

    match result {
        Ok((meta, thumb)) => Ok((Some(meta), thumb)),
        Err(rusqlite::Error::QueryReturnedNoRows) => Ok((None, None)),
        Err(e) => Err(e.into()),
    }
}

// ─── elements ────────────────────────────────────────────────────────────────

fn read_elements(conn: &Connection) -> ParseResult<Vec<ElementWrapper>> {
    let mut stmt = conn.prepare(
        "SELECT id, element_type,
                x, y, width, height, angle,
                label, description, is_visible,
                seed, version, version_nonce, updated, \"index\",
                is_plot, is_deleted,
                roundness, blending, opacity,
                instance_id, layer_id, frame_id,
                z_index, link, locked, custom_data
         FROM elements ORDER BY z_index ASC",
    )?;

    let rows: Vec<(String, String, DucElementBase)> = stmt
        .query_map([], |row| {
            let id: String = row.get(0)?;
            let element_type: String = row.get(1)?;

            let base = DucElementBase {
                id: id.clone(),
                x: row.get(2)?,
                y: row.get(3)?,
                width: row.get(4)?,
                height: row.get(5)?,
                angle: row.get(6)?,
                label: row.get(7)?,
                description: row.get(8)?,
                is_visible: row.get::<_, i32>(9)? != 0,
                seed: row.get(10)?,
                version: row.get(11)?,
                version_nonce: row.get(12)?,
                updated: row.get(13)?,
                index: row.get(14)?,
                is_plot: row.get::<_, i32>(15)? != 0,
                is_deleted: row.get::<_, i32>(16)? != 0,
                styles: DucElementStylesBase {
                    roundness: row.get(17)?,
                    blending: row.get::<_, Option<i32>>(18)?.map(int_to_blending),
                    opacity: row.get(19)?,
                    background: Vec::new(), // loaded below
                    stroke: Vec::new(),     // loaded below
                },
                instance_id: row.get(20)?,
                layer_id: row.get(21)?,
                frame_id: row.get(22)?,
                z_index: row.get(23)?,
                link: row.get(24)?,
                locked: row.get::<_, i32>(25)? != 0,
                custom_data: row.get(26)?,
                group_ids: Vec::new(),  // loaded below
                block_ids: Vec::new(),  // loaded below
                region_ids: Vec::new(), // loaded below
                bound_elements: None,   // loaded below
            };

            Ok((id, element_type, base))
        })?
        .collect::<Result<Vec<_>, _>>()?;

    let mut elements = Vec::with_capacity(rows.len());
    for (id, element_type, mut base) in rows {
        // Load backgrounds & strokes
        base.styles.background = read_backgrounds(conn, "element", &id)?;
        base.styles.stroke = read_strokes(conn, "element", &id)?;

        // Load memberships
        base.group_ids = read_string_list(conn,
            "SELECT group_id FROM element_group_memberships WHERE element_id = ?1 ORDER BY sort_order", &id)?;
        base.block_ids = read_string_list(conn,
            "SELECT block_id FROM element_block_memberships WHERE element_id = ?1 ORDER BY sort_order", &id)?;
        base.region_ids = read_string_list(conn,
            "SELECT region_id FROM element_region_memberships WHERE element_id = ?1 ORDER BY sort_order", &id)?;

        // Bound elements
        base.bound_elements = read_bound_elements(conn, &id)?;

        let element = match element_type.as_str() {
            "rectangle" => DucElementEnum::DucRectangleElement(DucRectangleElement { base }),
            "polygon" => read_polygon_element(conn, base)?,
            "ellipse" => read_ellipse_element(conn, base)?,
            "embeddable" => DucElementEnum::DucEmbeddableElement(DucEmbeddableElement { base }),
            "text" => read_text_element(conn, base)?,
            "image" => read_image_element(conn, base)?,
            "freedraw" => read_freedraw_element(conn, base)?,
            "line" => read_linear_element(conn, base, false)?,
            "arrow" => read_linear_element(conn, base, true)?,
            "frame" => read_frame_element(conn, base)?,
            "plot" => read_plot_element(conn, base)?,
            "pdf" => read_pdf_element(conn, base)?,
            "doc" => read_doc_element(conn, base)?,
            "table" => read_table_element(conn, base)?,
            "model" => read_model_element(conn, base)?,
            _ => {
                return Err(ParseError::InvalidData(format!(
                    "unknown element type: {element_type}"
                )))
            }
        };

        elements.push(ElementWrapper { element });
    }

    Ok(elements)
}

fn read_string_list(conn: &Connection, sql: &str, id: &str) -> ParseResult<Vec<String>> {
    let mut stmt = conn.prepare_cached(sql)?;
    let list: Vec<String> = stmt
        .query_map(params![id], |row| row.get(0))?
        .collect::<Result<Vec<_>, _>>()?;
    Ok(list)
}

fn read_bound_elements(
    conn: &Connection,
    element_id: &str,
) -> ParseResult<Option<Vec<BoundElement>>> {
    let mut stmt = conn.prepare_cached(
        "SELECT bound_element_id, bound_type FROM element_bound_elements
         WHERE element_id = ?1 ORDER BY sort_order",
    )?;
    let bound: Vec<BoundElement> = stmt
        .query_map(params![element_id], |row| {
            Ok(BoundElement {
                id: row.get(0)?,
                element_type: row.get(1)?,
            })
        })?
        .collect::<Result<Vec<_>, _>>()?;

    if bound.is_empty() {
        Ok(None)
    } else {
        Ok(Some(bound))
    }
}

// ─── element type readers ────────────────────────────────────────────────────

fn read_polygon_element(conn: &Connection, base: DucElementBase) -> ParseResult<DucElementEnum> {
    let mut stmt =
        conn.prepare_cached("SELECT sides FROM element_polygon WHERE element_id = ?1")?;
    let sides: i32 = stmt.query_row(params![base.id], |row| row.get(0))?;
    Ok(DucElementEnum::DucPolygonElement(DucPolygonElement {
        base,
        sides,
    }))
}

fn read_ellipse_element(conn: &Connection, base: DucElementBase) -> ParseResult<DucElementEnum> {
    let id = base.id.clone();
    let mut stmt = conn.prepare_cached(
        "SELECT ratio, start_angle, end_angle, show_aux_crosshair FROM element_ellipse WHERE element_id = ?1"
    )?;
    let e = stmt.query_row(params![id], |row| {
        Ok(DucEllipseElement {
            base,
            ratio: row.get(0)?,
            start_angle: row.get(1)?,
            end_angle: row.get(2)?,
            show_aux_crosshair: row.get::<_, i32>(3)? != 0,
        })
    })?;
    Ok(DucElementEnum::DucEllipseElement(e))
}

fn read_text_element(conn: &Connection, base: DucElementBase) -> ParseResult<DucElementEnum> {
    let id = base.id.clone();
    let mut stmt = conn.prepare_cached(
        "SELECT text, original_text, auto_resize, container_id,
                is_ltr, font_family, big_font_family, text_align, vertical_align,
                line_height, line_spacing_value, line_spacing_type,
                oblique_angle, font_size, width_factor,
                is_upside_down, is_backwards
         FROM element_text WHERE element_id = ?1",
    )?;
    let e = stmt.query_row(params![id], |row| {
        Ok(DucTextElement {
            base,
            text: row.get(0)?,
            original_text: row.get(1)?,
            auto_resize: row.get::<_, i32>(2)? != 0,
            container_id: row.get(3)?,
            style: DucTextStyle {
                is_ltr: row.get::<_, i32>(4)? != 0,
                font_family: row.get(5)?,
                big_font_family: row.get(6)?,
                text_align: int_to_text_align(row.get(7)?),
                vertical_align: int_to_vertical_align(row.get(8)?),
                line_height: row.get(9)?,
                line_spacing: LineSpacing {
                    value: row.get(10)?,
                    line_type: row.get::<_, Option<i32>>(11)?.map(int_to_line_spacing_type),
                },
                oblique_angle: row.get(12)?,
                font_size: row.get(13)?,
                width_factor: row.get(14)?,
                is_upside_down: row.get::<_, i32>(15)? != 0,
                is_backwards: row.get::<_, i32>(16)? != 0,
            },
        })
    })?;
    Ok(DucElementEnum::DucTextElement(e))
}

fn read_image_element(conn: &Connection, base: DucElementBase) -> ParseResult<DucElementEnum> {
    let id = base.id.clone();
    let mut stmt = conn.prepare_cached(
        "SELECT file_id, status, scale_x, scale_y,
                crop_x, crop_y, crop_width, crop_height, crop_natural_width, crop_natural_height,
                filter_brightness, filter_contrast
         FROM element_image WHERE element_id = ?1",
    )?;
    let e = stmt.query_row(params![id], |row| {
        let crop_x: Option<f64> = row.get(4)?;
        let crop = crop_x.map(|x| ImageCrop {
            x,
            y: row.get::<_, f64>(5).unwrap_or(0.0),
            width: row.get::<_, f64>(6).unwrap_or(0.0),
            height: row.get::<_, f64>(7).unwrap_or(0.0),
            natural_width: row.get::<_, f64>(8).unwrap_or(0.0),
            natural_height: row.get::<_, f64>(9).unwrap_or(0.0),
        });
        let brightness: Option<f32> = row.get(10)?;
        let filter = brightness.map(|b| DucImageFilter {
            brightness: b,
            contrast: row.get::<_, f32>(11).unwrap_or(1.0),
        });

        Ok(DucImageElement {
            base,
            file_id: row.get(0)?,
            status: int_to_image_status(row.get(1)?),
            scale: vec![row.get(2)?, row.get(3)?],
            crop,
            filter,
        })
    })?;
    Ok(DucElementEnum::DucImageElement(e))
}

fn read_freedraw_element(conn: &Connection, base: DucElementBase) -> ParseResult<DucElementEnum> {
    let id = base.id.clone();
    let mut stmt = conn.prepare_cached(
        "SELECT size, thinning, smoothing, streamline, easing,
                start_cap, start_taper, start_easing,
                end_cap, end_taper, end_easing,
                pressures, simulate_pressure,
                last_committed_point_x, last_committed_point_y, last_committed_point_mirror,
                svg_path
         FROM element_freedraw WHERE element_id = ?1",
    )?;
    let mut e = stmt.query_row(params![id], |row| {
        let start_cap: Option<i32> = row.get(5)?;
        let start = start_cap.map(|cap| DucFreeDrawEnds {
            cap: cap != 0,
            taper: row.get::<_, f32>(6).unwrap_or(0.0),
            easing: row.get::<_, String>(7).unwrap_or_default(),
        });
        let end_cap: Option<i32> = row.get(8)?;
        let end = end_cap.map(|cap| DucFreeDrawEnds {
            cap: cap != 0,
            taper: row.get::<_, f32>(9).unwrap_or(0.0),
            easing: row.get::<_, String>(10).unwrap_or_default(),
        });

        let pressures_blob: Option<Vec<u8>> = row.get(11)?;
        let pressures = pressures_blob
            .map(|b| blob_to_f32_vec(&b))
            .unwrap_or_default();

        let lcp_x: Option<f64> = row.get(13)?;
        let last_committed_point = lcp_x.map(|x| DucPoint {
            x,
            y: row.get::<_, f64>(14).unwrap_or(0.0),
            mirroring: row
                .get::<_, Option<i32>>(15)
                .ok()
                .flatten()
                .map(int_to_bezier_mirroring),
        });

        Ok(DucFreeDrawElement {
            base,
            points: Vec::new(), // loaded below
            size: row.get(0)?,
            thinning: row.get(1)?,
            smoothing: row.get(2)?,
            streamline: row.get(3)?,
            easing: row.get(4)?,
            start,
            end,
            pressures,
            simulate_pressure: row.get::<_, i32>(12)? != 0,
            last_committed_point,
            svg_path: row.get(16)?,
        })
    })?;

    e.points = read_duc_points(conn,
        "SELECT x, y, mirroring FROM freedraw_element_points WHERE element_id = ?1 ORDER BY sort_order",
        &id)?;

    Ok(DucElementEnum::DucFreeDrawElement(e))
}

fn read_linear_element(
    conn: &Connection,
    base: DucElementBase,
    is_arrow: bool,
) -> ParseResult<DucElementEnum> {
    let id = base.id.clone();
    let mut stmt = conn.prepare_cached(
        "SELECT last_committed_point_x, last_committed_point_y, last_committed_point_mirror,
                start_binding_element_id, start_binding_focus, start_binding_gap,
                start_binding_fixed_point_x, start_binding_fixed_point_y,
                start_binding_point_index, start_binding_point_offset,
                start_binding_head_type, start_binding_head_block_id, start_binding_head_size,
                end_binding_element_id, end_binding_focus, end_binding_gap,
                end_binding_fixed_point_x, end_binding_fixed_point_y,
                end_binding_point_index, end_binding_point_offset,
                end_binding_head_type, end_binding_head_block_id, end_binding_head_size,
                wipeout_below, elbowed
         FROM element_linear WHERE element_id = ?1",
    )?;

    let (mut linear_base, wipeout_below, elbowed) = stmt.query_row(params![id], |row| {
        let lcp_x: Option<f64> = row.get(0)?;
        let last_committed_point = lcp_x.map(|x| DucPoint {
            x,
            y: row.get::<_, f64>(1).unwrap_or(0.0),
            mirroring: row
                .get::<_, Option<i32>>(2)
                .ok()
                .flatten()
                .map(int_to_bezier_mirroring),
        });

        let start_binding = read_binding_from_row(row, 3)?;
        let end_binding = read_binding_from_row(row, 13)?;

        let wipeout: i32 = row.get(23)?;
        let elbowed_val: i32 = row.get(24)?;

        Ok((
            DucLinearElementBase {
                base,
                points: Vec::new(),
                lines: Vec::new(),
                path_overrides: Vec::new(),
                last_committed_point,
                start_binding,
                end_binding,
            },
            wipeout != 0,
            elbowed_val != 0,
        ))
    })?;

    // Points
    linear_base.points = read_duc_points(conn,
        "SELECT x, y, mirroring FROM linear_element_points WHERE element_id = ?1 ORDER BY sort_order",
        &id)?;

    // Lines
    {
        let mut l_stmt = conn.prepare_cached(
            "SELECT start_index, start_handle_x, start_handle_y, end_index, end_handle_x, end_handle_y
             FROM linear_element_lines WHERE element_id = ?1 ORDER BY sort_order"
        )?;
        linear_base.lines = l_stmt
            .query_map(params![id], |row| {
                Ok(DucLine {
                    start: DucLineReference {
                        index: row.get(0)?,
                        handle: match row.get::<_, Option<f64>>(1)? {
                            Some(x) => Some(GeometricPoint {
                                x,
                                y: row.get::<_, f64>(2).unwrap_or(0.0),
                            }),
                            None => None,
                        },
                    },
                    end: DucLineReference {
                        index: row.get(3)?,
                        handle: match row.get::<_, Option<f64>>(4)? {
                            Some(x) => Some(GeometricPoint {
                                x,
                                y: row.get::<_, f64>(5).unwrap_or(0.0),
                            }),
                            None => None,
                        },
                    },
                })
            })?
            .collect::<Result<Vec<_>, _>>()?;
    }

    // Path overrides
    {
        let mut po_stmt = conn.prepare_cached(
            "SELECT id, sort_order FROM linear_path_overrides WHERE element_id = ?1 ORDER BY sort_order"
        )?;
        let path_rows: Vec<(i64, i32)> = po_stmt
            .query_map(params![id], |row| Ok((row.get(0)?, row.get(1)?)))?
            .collect::<Result<Vec<_>, _>>()?;

        for (path_id, _sort) in path_rows {
            let mut idx_stmt = conn.prepare_cached(
                "SELECT line_index FROM linear_path_override_indices
                 WHERE path_override_id = ?1 ORDER BY sort_order",
            )?;
            let line_indices: Vec<i32> = idx_stmt
                .query_map(params![path_id], |row| row.get(0))?
                .collect::<Result<Vec<_>, _>>()?;

            let pid_str = path_id.to_string();
            let bgs = read_backgrounds(conn, "path_override", &pid_str)?;
            let sts = read_strokes(conn, "path_override", &pid_str)?;

            linear_base.path_overrides.push(DucPath {
                line_indices,
                background: bgs.into_iter().next(),
                stroke: sts.into_iter().next(),
            });
        }
    }

    if is_arrow {
        Ok(DucElementEnum::DucArrowElement(DucArrowElement {
            linear_base,
            elbowed,
        }))
    } else {
        Ok(DucElementEnum::DucLinearElement(DucLinearElement {
            linear_base,
            wipeout_below,
        }))
    }
}

fn read_binding_from_row(
    row: &rusqlite::Row,
    offset: usize,
) -> rusqlite::Result<Option<DucPointBinding>> {
    let elem_id: Option<String> = row.get(offset)?;
    let Some(element_id) = elem_id else {
        return Ok(None);
    };

    let fixed_x: Option<f64> = row.get(offset + 3)?;
    let fixed_point = fixed_x.map(|x| GeometricPoint {
        x,
        y: row.get::<_, f64>(offset + 4).unwrap_or(0.0),
    });

    let pt_idx: Option<i32> = row.get(offset + 5)?;
    let point = pt_idx.map(|index| PointBindingPoint {
        index,
        offset: row.get::<_, f64>(offset + 6).unwrap_or(0.0),
    });

    let head_type: Option<i32> = row.get(offset + 7)?;
    let head = head_type.map(|ht| DucHead {
        head_type: Some(int_to_line_head(ht)),
        block_id: row.get::<_, Option<String>>(offset + 8).unwrap_or(None),
        size: row.get::<_, f64>(offset + 9).unwrap_or(1.0),
    });

    Ok(Some(DucPointBinding {
        element_id,
        focus: row.get(offset + 1)?,
        gap: row.get(offset + 2)?,
        fixed_point,
        point,
        head,
    }))
}

fn read_frame_element(conn: &Connection, base: DucElementBase) -> ParseResult<DucElementEnum> {
    let stack_element_base = read_stack_element_base(conn, base)?;
    Ok(DucElementEnum::DucFrameElement(DucFrameElement {
        stack_element_base,
    }))
}

fn read_plot_element(conn: &Connection, base: DucElementBase) -> ParseResult<DucElementEnum> {
    let stack_element_base = read_stack_element_base(conn, base)?;
    let mut stmt = conn.prepare_cached(
        "SELECT margin_top, margin_right, margin_bottom, margin_left
         FROM element_plot WHERE element_id = ?1",
    )?;
    let margins = stmt.query_row(params![stack_element_base.base.id], |row| {
        Ok(Margins {
            top: row.get(0)?,
            right: row.get(1)?,
            bottom: row.get(2)?,
            left: row.get(3)?,
        })
    })?;

    Ok(DucElementEnum::DucPlotElement(DucPlotElement {
        stack_element_base,
        style: DucPlotStyle {},
        layout: PlotLayout { margins },
    }))
}

fn read_stack_element_base(
    conn: &Connection,
    base: DucElementBase,
) -> ParseResult<DucStackElementBase> {
    let id = base.id.clone();
    let mut stmt = conn.prepare_cached(
        "SELECT label, description, is_collapsed, is_plot, is_visible, locked, opacity, clip, label_visible
         FROM element_stack_properties WHERE element_id = ?1"
    )?;
    Ok(stmt.query_row(params![id], |row| {
        Ok(DucStackElementBase {
            base,
            stack_base: DucStackBase {
                label: row.get(0)?,
                description: row.get(1)?,
                is_collapsed: row.get::<_, i32>(2)? != 0,
                is_plot: row.get::<_, i32>(3)? != 0,
                is_visible: row.get::<_, i32>(4)? != 0,
                locked: row.get::<_, i32>(5)? != 0,
                styles: DucStackLikeStyles {
                    opacity: row.get(6)?,
                },
            },
            clip: row.get::<_, i32>(7)? != 0,
            label_visible: row.get::<_, i32>(8)? != 0,
        })
    })?)
}

fn read_pdf_element(conn: &Connection, base: DucElementBase) -> ParseResult<DucElementEnum> {
    let (file_id, grid_config) = read_document_grid_config(conn, &base.id)?;
    Ok(DucElementEnum::DucPdfElement(DucPdfElement {
        base,
        file_id,
        grid_config,
    }))
}

fn read_doc_element(conn: &Connection, base: DucElementBase) -> ParseResult<DucElementEnum> {
    let id = base.id.clone();
    let (file_id, grid_config) = read_document_grid_config(conn, &base.id)?;
    let mut stmt = conn.prepare_cached("SELECT text FROM element_doc WHERE element_id = ?1")?;
    let text: String = stmt.query_row(params![base.id], |row| row.get(0))?;
    let referenced_file_ids = read_doc_referenced_file_ids(conn, &id)?;
    Ok(DucElementEnum::DucDocElement(DucDocElement {
        base,
        style: DucDocStyle {},
        text,
        grid_config,
        file_id,
        referenced_file_ids,
    }))
}

fn read_document_grid_config(
    conn: &Connection,
    element_id: &str,
) -> ParseResult<(Option<String>, DocumentGridConfig)> {
    let mut stmt = conn.prepare_cached(
        "SELECT file_id, grid_columns, grid_gap_x, grid_gap_y, grid_first_page_alone, grid_scale
         FROM document_grid_config WHERE element_id = ?1",
    )?;
    Ok(stmt.query_row(params![element_id], |row| {
        Ok((
            row.get(0)?,
            DocumentGridConfig {
                columns: row.get(1)?,
                gap_x: row.get(2)?,
                gap_y: row.get(3)?,
                first_page_alone: row.get::<_, i32>(4)? != 0,
                scale: row.get(5)?,
            },
        ))
    })?)
}

fn read_table_element(conn: &Connection, base: DucElementBase) -> ParseResult<DucElementEnum> {
    let (file_id, grid_config) = match read_document_grid_config(conn, &base.id) {
        Ok(value) => value,
        Err(ParseError::Sqlite(rusqlite::Error::QueryReturnedNoRows)) => {
            let legacy_file_id = read_legacy_table_file_id(conn, &base.id)?;
            (legacy_file_id, default_document_grid_config())
        }
        Err(error) => return Err(error),
    };
    Ok(DucElementEnum::DucTableElement(DucTableElement {
        base,
        style: DucTableStyle {},
        file_id,
        grid_config,
    }))
}

fn default_document_grid_config() -> DocumentGridConfig {
    DocumentGridConfig {
        columns: 1,
        gap_x: 0.0,
        gap_y: 0.0,
        first_page_alone: false,
        scale: 1.0,
    }
}

fn read_legacy_table_file_id(conn: &Connection, element_id: &str) -> ParseResult<Option<String>> {
    let mut stmt =
        match conn.prepare_cached("SELECT file_id FROM element_table WHERE element_id = ?1") {
            Ok(stmt) => stmt,
            Err(rusqlite::Error::SqliteFailure(_, Some(message)))
                if message.contains("no such column") =>
            {
                return Ok(None);
            }
            Err(error) => return Err(error.into()),
        };

    match stmt.query_row(params![element_id], |row| row.get(0)) {
        Ok(file_id) => Ok(file_id),
        Err(rusqlite::Error::QueryReturnedNoRows) => Ok(None),
        Err(error) => Err(error.into()),
    }
}

fn read_model_element(conn: &Connection, base: DucElementBase) -> ParseResult<DucElementEnum> {
    let id = base.id.clone();
    let mut stmt = conn.prepare_cached(
        "SELECT model_type, code, thumbnail FROM element_model WHERE element_id = ?1",
    )?;
    let (model_type, code, thumbnail) = stmt.query_row(params![id], |row| {
        Ok((
            row.get::<_, Option<String>>(0)?,
            row.get::<_, Option<String>>(1)?,
            row.get::<_, Option<Vec<u8>>>(2)?,
        ))
    })?;

    let file_ids = read_element_file_ids(conn, &id)?;

    let viewer_state = read_model_viewer_state(conn, "element", &id)?;

    Ok(DucElementEnum::DucModelElement(DucModelElement {
        base,
        model_type,
        code,
        thumbnail,
        file_ids,
        viewer_state,
    }))
}

fn read_element_file_ids(conn: &Connection, element_id: &str) -> ParseResult<Vec<String>> {
    let mut stmt = conn.prepare_cached(
        "SELECT file_id FROM model_element_files WHERE element_id = ?1 ORDER BY sort_order",
    )?;
    let file_ids = stmt
        .query_map(params![element_id], |row| row.get(0))?
        .collect::<Result<Vec<_>, _>>()?;
    Ok(file_ids)
}

fn read_doc_referenced_file_ids(conn: &Connection, element_id: &str) -> ParseResult<Vec<String>> {
    if !table_exists(conn, "doc_element_referenced_files")? {
        return Ok(Vec::new());
    }

    let mut stmt = conn.prepare_cached(
        "SELECT file_id FROM doc_element_referenced_files WHERE element_id = ?1 ORDER BY sort_order"
    )?;
    let file_ids = stmt
        .query_map(params![element_id], |row| row.get(0))?
        .collect::<Result<Vec<_>, _>>()?;
    Ok(file_ids)
}

fn table_exists(conn: &Connection, table_name: &str) -> ParseResult<bool> {
    Ok(conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = ?1)",
        params![table_name],
        |row| row.get::<_, i64>(0),
    )? != 0)
}

fn column_exists(conn: &Connection, table_name: &str, column_name: &str) -> ParseResult<bool> {
    Ok(conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM pragma_table_info(?1) WHERE name = ?2)",
        params![table_name, column_name],
        |row| row.get::<_, i64>(0),
    )? != 0)
}

fn read_model_viewer_state(
    conn: &Connection,
    owner_type: &str,
    owner_id: &str,
) -> ParseResult<Option<Viewer3DState>> {
    // Drawings read before their migration lack the Studio columns (4000004) or its finish (4000005).
    let studio_columns = if column_exists(conn, "model_viewer_state", "studio_metalness")? {
        ",
            studio_active, studio_environment, studio_env_intensity, studio_env_rotation,
            studio_high_res_environment, studio_background, studio_tone_mapping, studio_exposure,
            studio_texture_mapping, studio_shadow_intensity, studio_shadow_softness, studio_ao_intensity,
            studio_metalness, studio_roughness"
    } else if column_exists(conn, "model_viewer_state", "studio_active")? {
        ",
            studio_active, studio_environment, studio_env_intensity, studio_env_rotation,
            studio_high_res_environment, studio_background, studio_tone_mapping, studio_exposure,
            studio_texture_mapping, studio_shadow_intensity, studio_shadow_softness, studio_ao_intensity"
    } else {
        ""
    };
    let select_columns = format!("
            camera_control, camera_ortho, camera_up,
            camera_position_x, camera_position_y, camera_position_z,
            camera_quaternion_x, camera_quaternion_y, camera_quaternion_z, camera_quaternion_w,
            camera_target_x, camera_target_y, camera_target_z,
            camera_zoom, camera_pan_speed, camera_rotate_speed, camera_zoom_speed, camera_holroyd,
            display_wireframe, display_transparent, display_black_edges,
            display_grid_uniform, display_grid_xy, display_grid_xz, display_grid_yz,
            display_axes_visible, display_axes_at_origin,
            material_metalness, material_roughness, material_default_opacity,
            material_edge_color, material_ambient_intensity, material_direct_intensity,
            clip_x_enabled, clip_x_value, clip_x_normal_x, clip_x_normal_y, clip_x_normal_z,
            clip_y_enabled, clip_y_value, clip_y_normal_x, clip_y_normal_y, clip_y_normal_z,
            clip_z_enabled, clip_z_value, clip_z_normal_x, clip_z_normal_y, clip_z_normal_z,
            clip_intersection, clip_show_planes, clip_object_color_caps,
            explode_active, explode_value,
            zebra_active, zebra_stripe_count, zebra_stripe_direction,
            zebra_color_scheme, zebra_opacity, zebra_mapping_mode{studio_columns}");

    let result = if column_exists(conn, "model_viewer_state", "owner_type")? {
        let sql = format!(
            "SELECT {select_columns} FROM model_viewer_state WHERE owner_type = ?1 AND owner_id = ?2"
        );
        let mut stmt = conn.prepare_cached(&sql)?;
        stmt.query_row(params![owner_type, owner_id], read_viewer3d_state_row)
    } else if owner_type == "element" {
        let sql = format!("SELECT {select_columns} FROM model_viewer_state WHERE element_id = ?1");
        let mut stmt = conn.prepare_cached(&sql)?;
        stmt.query_row(params![owner_id], read_viewer3d_state_row)
    } else {
        return Ok(None);
    };

    match result {
        Ok(vs) => Ok(Some(vs)),
        Err(rusqlite::Error::QueryReturnedNoRows) => Ok(None),
        Err(e) => Err(e.into()),
    }
}

fn read_viewer3d_state_row(row: &rusqlite::Row) -> rusqlite::Result<Viewer3DState> {
    let grid_uniform: Option<i32> = row.get(21)?;
    let grid = match grid_uniform {
        Some(v) => Viewer3DGrid::Uniform(v != 0),
        None => Viewer3DGrid::PerPlane(Viewer3DGridPlanes {
            xy: row.get::<_, i32>(22)? != 0,
            xz: row.get::<_, i32>(23)? != 0,
            yz: row.get::<_, i32>(24)? != 0,
        }),
    };

    fn read_clip(row: &rusqlite::Row, offset: usize) -> rusqlite::Result<Viewer3DClipPlane> {
        let nx: Option<f64> = row.get(offset + 2)?;
        let normal = nx.map(|x| {
            [
                x,
                row.get::<_, f64>(offset + 3).unwrap_or(0.0),
                row.get::<_, f64>(offset + 4).unwrap_or(0.0),
            ]
        });
        Ok(Viewer3DClipPlane {
            enabled: row.get::<_, i32>(offset)? != 0,
            value: row.get(offset + 1)?,
            normal,
        })
    }

    Ok(Viewer3DState {
        camera: Viewer3DCamera {
            control: row.get(0)?,
            ortho: row.get::<_, i32>(1)? != 0,
            up: row.get(2)?,
            position: [row.get(3)?, row.get(4)?, row.get(5)?],
            quaternion: [row.get(6)?, row.get(7)?, row.get(8)?, row.get(9)?],
            target: [row.get(10)?, row.get(11)?, row.get(12)?],
            zoom: row.get(13)?,
            pan_speed: row.get(14)?,
            rotate_speed: row.get(15)?,
            zoom_speed: row.get(16)?,
            holroyd: row.get::<_, i32>(17)? != 0,
        },
        display: Viewer3DDisplay {
            wireframe: row.get::<_, i32>(18)? != 0,
            transparent: row.get::<_, i32>(19)? != 0,
            black_edges: row.get::<_, i32>(20)? != 0,
            grid,
            axes_visible: row.get::<_, i32>(25)? != 0,
            axes_at_origin: row.get::<_, i32>(26)? != 0,
        },
        material: Viewer3DMaterial {
            metalness: row.get(27)?,
            roughness: row.get(28)?,
            default_opacity: row.get(29)?,
            edge_color: row.get(30)?,
            ambient_intensity: row.get(31)?,
            direct_intensity: row.get(32)?,
        },
        clipping: Viewer3DClipping {
            x: read_clip(row, 33)?,
            y: read_clip(row, 38)?,
            z: read_clip(row, 43)?,
            intersection: row.get::<_, i32>(48)? != 0,
            show_planes: row.get::<_, i32>(49)? != 0,
            object_color_caps: row.get::<_, i32>(50)? != 0,
        },
        explode: Viewer3DExplode {
            active: row.get::<_, i32>(51)? != 0,
            value: row.get(52)?,
        },
        zebra: Viewer3DZebra {
            active: row.get::<_, i32>(53)? != 0,
            stripe_count: row.get(54)?,
            stripe_direction: row.get(55)?,
            color_scheme: row.get(56)?,
            opacity: row.get(57)?,
            mapping_mode: row.get(58)?,
        },
        studio: if row.as_ref().column_count() > 59 {
            let has_finish = row.as_ref().column_count() > 71;
            let defaults = Viewer3DStudio::default();
            Viewer3DStudio {
                active: row.get::<_, i32>(59)? != 0,
                environment: row.get(60)?,
                env_intensity: row.get(61)?,
                env_rotation: row.get(62)?,
                high_res_environment: row.get::<_, i32>(63)? != 0,
                background: row.get(64)?,
                tone_mapping: row.get(65)?,
                exposure: row.get(66)?,
                texture_mapping: row.get(67)?,
                shadow_intensity: row.get(68)?,
                shadow_softness: row.get(69)?,
                ao_intensity: row.get(70)?,
                metalness: if has_finish { row.get(71)? } else { defaults.metalness },
                roughness: if has_finish { row.get(72)? } else { defaults.roughness },
            }
        } else {
            Viewer3DStudio::default()
        },
    })
}

// ─── shared point reader ─────────────────────────────────────────────────────

fn read_duc_points(conn: &Connection, sql: &str, id: &str) -> ParseResult<Vec<DucPoint>> {
    let mut stmt = conn.prepare_cached(sql)?;
    let points: Vec<DucPoint> = stmt
        .query_map(params![id], |row| {
            Ok(DucPoint {
                x: row.get(0)?,
                y: row.get(1)?,
                mirroring: row.get::<_, Option<i32>>(2)?.map(int_to_bezier_mirroring),
            })
        })?
        .collect::<Result<Vec<_>, _>>()?;
    Ok(points)
}

// ─── backgrounds & strokes ───────────────────────────────────────────────────

fn read_backgrounds(
    conn: &Connection,
    owner_type: &str,
    owner_id: &str,
) -> ParseResult<Vec<ElementBackground>> {
    let mut stmt = conn.prepare_cached(
        "SELECT id, preference, src, visible, opacity,
                tiling_size_in_percent, tiling_angle, tiling_spacing, tiling_offset_x, tiling_offset_y,
                hatch_style, hatch_pattern_name, hatch_pattern_scale, hatch_pattern_angle,
                hatch_pattern_origin_x, hatch_pattern_origin_y, hatch_pattern_origin_mirror,
                hatch_pattern_double,
                hatch_custom_pattern_name, hatch_custom_pattern_desc,
                image_filter_brightness, image_filter_contrast
         FROM backgrounds WHERE owner_type = ?1 AND owner_id = ?2 ORDER BY sort_order"
    )?;

    let rows: Vec<(i64, ElementBackground)> = stmt
        .query_map(params![owner_type, owner_id], |row| {
            let bg_id: i64 = row.get(0)?;
            let content = read_element_content_base(row, 1)?;
            Ok((bg_id, ElementBackground { content }))
        })?
        .collect::<Result<Vec<_>, _>>()?;

    let mut bgs = Vec::with_capacity(rows.len());
    for (bg_id, mut bg) in rows {
        if let Some(ref mut hatch) = bg.content.hatch {
            if let Some(ref mut cp) = hatch.custom_pattern {
                cp.lines = read_hatch_pattern_lines(conn, "background", bg_id)?;
            }
        }
        bgs.push(bg);
    }
    Ok(bgs)
}

fn read_strokes(
    conn: &Connection,
    owner_type: &str,
    owner_id: &str,
) -> ParseResult<Vec<ElementStroke>> {
    let mut stmt = conn.prepare_cached(
        "SELECT id, preference, src, visible, opacity,
                tiling_size_in_percent, tiling_angle, tiling_spacing, tiling_offset_x, tiling_offset_y,
                hatch_style, hatch_pattern_name, hatch_pattern_scale, hatch_pattern_angle,
                hatch_pattern_origin_x, hatch_pattern_origin_y, hatch_pattern_origin_mirror,
                hatch_pattern_double,
                hatch_custom_pattern_name, hatch_custom_pattern_desc,
                image_filter_brightness, image_filter_contrast,
                width,
                style_preference, style_cap, style_join, style_dash, style_dash_line_override, style_dash_cap, style_miter_limit,
                placement,
                sides_preference, sides_values
         FROM strokes WHERE owner_type = ?1 AND owner_id = ?2 ORDER BY sort_order"
    )?;

    let rows: Vec<(i64, ElementStroke)> = stmt
        .query_map(params![owner_type, owner_id], |row| {
            let st_id: i64 = row.get(0)?;
            let content = read_element_content_base(row, 1)?;

            let dash_blob: Option<Vec<u8>> = row.get(26)?;
            let dash = dash_blob.map(|b| blob_to_f64_vec(&b));

            let sides_blob: Option<Vec<u8>> = row.get(32)?;
            let sides_pref: Option<i32> = row.get(31)?;
            let stroke_sides = if sides_pref.is_some() || sides_blob.is_some() {
                Some(StrokeSides {
                    preference: sides_pref.map(int_to_stroke_side_preference),
                    values: sides_blob.map(|b| blob_to_f64_vec(&b)),
                })
            } else {
                None
            };

            Ok((
                st_id,
                ElementStroke {
                    content,
                    width: row.get(22)?,
                    style: StrokeStyle {
                        preference: row.get::<_, Option<i32>>(23)?.map(int_to_stroke_preference),
                        cap: row.get::<_, Option<i32>>(24)?.map(int_to_stroke_cap),
                        join: row.get::<_, Option<i32>>(25)?.map(int_to_stroke_join),
                        dash,
                        dash_line_override: row.get(27)?,
                        dash_cap: row.get::<_, Option<i32>>(28)?.map(int_to_stroke_cap),
                        miter_limit: row.get(29)?,
                    },
                    placement: row.get::<_, Option<i32>>(30)?.map(int_to_stroke_placement),
                    stroke_sides,
                },
            ))
        })?
        .collect::<Result<Vec<_>, _>>()?;

    let mut strokes = Vec::with_capacity(rows.len());
    for (st_id, mut st) in rows {
        if let Some(ref mut hatch) = st.content.hatch {
            if let Some(ref mut cp) = hatch.custom_pattern {
                cp.lines = read_hatch_pattern_lines(conn, "stroke", st_id)?;
            }
        }
        strokes.push(st);
    }
    Ok(strokes)
}

fn read_element_content_base(
    row: &rusqlite::Row,
    offset: usize,
) -> rusqlite::Result<ElementContentBase> {
    let tiling_size: Option<f32> = row.get(offset + 4)?;
    let tiling = tiling_size.map(|size_in_percent| TilingProperties {
        size_in_percent,
        angle: row.get::<_, f64>(offset + 5).unwrap_or(0.0),
        spacing: row.get(offset + 6).ok().flatten(),
        offset_x: row.get(offset + 7).ok().flatten(),
        offset_y: row.get(offset + 8).ok().flatten(),
    });

    let hatch_style_val: Option<i32> = row.get(offset + 9)?;
    let hatch = hatch_style_val.map(|hs| {
        let custom_name: Option<String> = row.get(offset + 17).ok().flatten();
        let custom_pattern = custom_name.map(|name| CustomHatchPattern {
            name,
            description: row.get(offset + 18).ok().flatten(),
            lines: Vec::new(), // loaded separately
        });

        DucHatchStyle {
            hatch_style: int_to_hatch_style(hs),
            pattern_name: row.get::<_, String>(offset + 10).unwrap_or_default(),
            pattern_scale: row.get::<_, f32>(offset + 11).unwrap_or(1.0),
            pattern_angle: row.get::<_, f64>(offset + 12).unwrap_or(0.0),
            pattern_origin: DucPoint {
                x: row.get::<_, f64>(offset + 13).unwrap_or(0.0),
                y: row.get::<_, f64>(offset + 14).unwrap_or(0.0),
                mirroring: row
                    .get::<_, Option<i32>>(offset + 15)
                    .ok()
                    .flatten()
                    .map(int_to_bezier_mirroring),
            },
            pattern_double: row
                .get::<_, Option<i32>>(offset + 16)
                .ok()
                .flatten()
                .unwrap_or(0)
                != 0,
            custom_pattern,
        }
    });

    let brightness: Option<f32> = row.get(offset + 19)?;
    let image_filter = brightness.map(|b| DucImageFilter {
        brightness: b,
        contrast: row.get::<_, f32>(offset + 20).unwrap_or(1.0),
    });

    Ok(ElementContentBase {
        preference: row
            .get::<_, Option<i32>>(offset)?
            .map(int_to_content_preference),
        src: row.get(offset + 1)?,
        visible: row.get::<_, i32>(offset + 2)? != 0,
        opacity: row.get(offset + 3)?,
        tiling,
        hatch,
        image_filter,
    })
}

fn read_hatch_pattern_lines(
    conn: &Connection,
    owner_type: &str,
    owner_id: i64,
) -> ParseResult<Vec<HatchPatternLine>> {
    let mut stmt = conn.prepare_cached(
        "SELECT angle, origin_x, origin_y, origin_mirroring, offset_x, offset_y, dash_pattern
         FROM hatch_pattern_lines WHERE owner_type = ?1 AND owner_id = ?2 ORDER BY sort_order",
    )?;
    let lines: Vec<HatchPatternLine> = stmt
        .query_map(params![owner_type, owner_id], |row| {
            let dash_blob: Option<Vec<u8>> = row.get(6)?;
            let dash_pattern = dash_blob.map(|b| blob_to_f64_vec(&b)).unwrap_or_default();
            Ok(HatchPatternLine {
                angle: row.get(0)?,
                origin: DucPoint {
                    x: row.get(1)?,
                    y: row.get(2)?,
                    mirroring: row.get::<_, Option<i32>>(3)?.map(int_to_bezier_mirroring),
                },
                offset: vec![row.get(4)?, row.get(5)?],
                dash_pattern,
            })
        })?
        .collect::<Result<Vec<_>, _>>()?;
    Ok(lines)
}

// ─── external_files ──────────────────────────────────────────────────────────

type ExternalFilesResult = (
    Option<HashMap<String, DucExternalFile>>,
    Option<HashMap<String, serde_bytes::ByteBuf>>,
);

fn read_external_files(conn: &Connection) -> ParseResult<ExternalFilesResult> {
    // Check if the new schema (with external_file_revisions) is present.
    let has_revisions_table: bool = conn.prepare(
        "SELECT count(*) FROM sqlite_master WHERE type='table' AND name='external_file_revisions'"
    )?.query_row([], |row| row.get::<_, i32>(0)).unwrap_or(0) > 0;

    if has_revisions_table {
        let has_chunks_table =
            external_file_chunks::table_exists(conn, "external_file_revision_chunks")?;
        let has_data_table =
            external_file_chunks::table_exists(conn, "external_file_revision_data")?;

        if has_chunks_table {
            read_external_files_v4(conn)
        } else if has_data_table {
            read_external_files_v3(conn)
        } else {
            read_external_files_v2(conn)
        }
    } else {
        read_external_files_v1_legacy(conn)
    }
}

fn read_external_file_metadata(
    conn: &Connection,
) -> ParseResult<Option<HashMap<String, DucExternalFile>>> {
    let has_revisions_table: bool = conn.prepare(
        "SELECT count(*) FROM sqlite_master WHERE type='table' AND name='external_file_revisions'"
    )?.query_row([], |row| row.get::<_, i32>(0)).unwrap_or(0) > 0;

    if has_revisions_table {
        let mut rev_stmt = conn.prepare(
            "SELECT id, file_id, size_bytes, checksum, source_name, mime_type, message,
                    created, last_retrieved
             FROM external_file_revisions",
        )?;
        let mut revisions_by_file: HashMap<String, HashMap<String, ExternalFileRevisionMeta>> =
            HashMap::new();
        let rev_rows = rev_stmt.query_map([], |row| {
            let rev_id: String = row.get(0)?;
            let file_id: String = row.get(1)?;
            Ok((
                file_id,
                rev_id.clone(),
                ExternalFileRevisionMeta {
                    id: rev_id,
                    size_bytes: row.get(2)?,
                    checksum: row.get(3)?,
                    source_name: row.get(4)?,
                    mime_type: row.get(5)?,
                    message: row.get(6)?,
                    created: row.get(7)?,
                    last_retrieved: row.get(8)?,
                    locator: None,
                },
            ))
        })?;
        for row in rev_rows {
            let (file_id, rev_id, meta) = row?;
            revisions_by_file
                .entry(file_id)
                .or_default()
                .insert(rev_id, meta);
        }

        let mut file_stmt =
            conn.prepare("SELECT id, active_revision_id, updated, version FROM external_files")?;
        let mut files: HashMap<String, DucExternalFile> = HashMap::new();
        let file_rows = file_stmt.query_map([], |row| {
            let id: String = row.get(0)?;
            Ok((
                id.clone(),
                DucExternalFile {
                    id,
                    active_revision_id: row.get(1)?,
                    updated: row.get(2)?,
                    revisions: HashMap::new(),
                    version: row.get(3)?,
                },
            ))
        })?;
        for row in file_rows {
            let (file_id, mut file) = row?;
            file.revisions = revisions_by_file.remove(&file_id).unwrap_or_default();
            files.insert(file_id, file);
        }

        return Ok(if files.is_empty() { None } else { Some(files) });
    }

    let mut stmt = conn.prepare(
        "SELECT id, mime_type, length(data), created, last_retrieved, version FROM external_files",
    )?;
    let mut files = HashMap::new();
    let rows = stmt.query_map([], |row| {
        let id: String = row.get(0)?;
        let rev_id = format!("{}_rev1", id);
        let size_bytes: Option<i64> = row.get(2)?;
        let meta = ExternalFileRevisionMeta {
            id: rev_id.clone(),
            size_bytes: size_bytes.unwrap_or(0),
            checksum: None,
            source_name: None,
            mime_type: row.get(1)?,
            message: None,
            created: row.get(3)?,
            last_retrieved: row.get(4)?,
            locator: None,
        };
        let mut revisions = HashMap::new();
        revisions.insert(rev_id.clone(), meta);
        Ok((
            id.clone(),
            DucExternalFile {
                id,
                active_revision_id: rev_id,
                updated: row.get(3)?,
                version: row.get(5)?,
                revisions,
            },
        ))
    })?;
    for row in rows {
        let (file_id, file) = row?;
        files.insert(file_id, file);
    }

    Ok(if files.is_empty() { None } else { Some(files) })
}

/// Read from the chunked schema (external_file_revisions metadata + ordered data chunks).
fn read_external_files_v4(conn: &Connection) -> ParseResult<ExternalFilesResult> {
    let mut rev_stmt = conn.prepare(
        "SELECT id, file_id, size_bytes, checksum, source_name, mime_type, message,
                created, last_retrieved
         FROM external_file_revisions",
    )?;
    let mut revisions_by_file: HashMap<String, HashMap<String, ExternalFileRevisionMeta>> =
        HashMap::new();
    let mut data_buffers: HashMap<String, Vec<u8>> = HashMap::new();
    let rev_rows = rev_stmt.query_map([], |row| {
        let rev_id: String = row.get(0)?;
        let file_id: String = row.get(1)?;
        Ok((
            file_id,
            rev_id.clone(),
            ExternalFileRevisionMeta {
                id: rev_id,
                size_bytes: row.get(2)?,
                checksum: row.get(3)?,
                source_name: row.get(4)?,
                mime_type: row.get(5)?,
                message: row.get(6)?,
                created: row.get(7)?,
                last_retrieved: row.get(8)?,
                locator: None,
            },
        ))
    })?;
    for row in rev_rows {
        let (file_id, rev_id, meta) = row?;
        revisions_by_file
            .entry(file_id)
            .or_default()
            .insert(rev_id.clone(), meta);
        data_buffers.insert(rev_id, Vec::new());
    }

    let mut data_stmt = conn.prepare(
        "SELECT revision_id, data
         FROM external_file_revision_chunks
         ORDER BY revision_id, chunk_index",
    )?;
    let data_rows = data_stmt.query_map([], |row| {
        let rev_id: String = row.get(0)?;
        let blob: Vec<u8> = row.get(1)?;
        Ok((rev_id, blob))
    })?;
    for row in data_rows {
        let (rev_id, blob) = row?;
        data_buffers
            .entry(rev_id)
            .or_default()
            .extend_from_slice(&blob);
    }

    let mut file_stmt =
        conn.prepare("SELECT id, active_revision_id, updated, version FROM external_files")?;
    let mut map: HashMap<String, DucExternalFile> = HashMap::new();
    let file_rows = file_stmt.query_map([], |row| {
        let id: String = row.get(0)?;
        Ok((
            id.clone(),
            DucExternalFile {
                id,
                active_revision_id: row.get(1)?,
                updated: row.get(2)?,
                revisions: HashMap::new(),
                version: row.get(3)?,
            },
        ))
    })?;
    for row in file_rows {
        let (k, mut v) = row?;
        v.revisions = revisions_by_file.remove(&k).unwrap_or_default();
        map.insert(k, v);
    }

    let files = if map.is_empty() { None } else { Some(map) };
    let data_map: HashMap<String, serde_bytes::ByteBuf> = data_buffers
        .into_iter()
        .map(|(rev_id, blob)| (rev_id, serde_bytes::ByteBuf::from(blob)))
        .collect();
    let data = if data_map.is_empty() {
        None
    } else {
        Some(data_map)
    };
    Ok((files, data))
}

/// Read from the split schema (external_file_revisions metadata + external_file_revision_data).
fn read_external_files_v3(conn: &Connection) -> ParseResult<ExternalFilesResult> {
    // Load revision metadata
    let mut rev_stmt = conn.prepare(
        "SELECT id, file_id, size_bytes, checksum, source_name, mime_type, message,
                created, last_retrieved
         FROM external_file_revisions",
    )?;
    let mut revisions_by_file: HashMap<String, HashMap<String, ExternalFileRevisionMeta>> =
        HashMap::new();
    let rev_rows = rev_stmt.query_map([], |row| {
        let rev_id: String = row.get(0)?;
        let file_id: String = row.get(1)?;
        Ok((
            file_id,
            rev_id.clone(),
            ExternalFileRevisionMeta {
                id: rev_id,
                size_bytes: row.get(2)?,
                checksum: row.get(3)?,
                source_name: row.get(4)?,
                mime_type: row.get(5)?,
                message: row.get(6)?,
                created: row.get(7)?,
                last_retrieved: row.get(8)?,
                locator: None,
            },
        ))
    })?;
    for row in rev_rows {
        let (file_id, rev_id, meta) = row?;
        revisions_by_file
            .entry(file_id)
            .or_default()
            .insert(rev_id, meta);
    }

    // Load data blobs
    let mut data_stmt =
        conn.prepare("SELECT revision_id, data FROM external_file_revision_data")?;
    let mut data_map: HashMap<String, serde_bytes::ByteBuf> = HashMap::new();
    let data_rows = data_stmt.query_map([], |row| {
        let rev_id: String = row.get(0)?;
        let blob: Vec<u8> = row.get(1)?;
        Ok((rev_id, blob))
    })?;
    for row in data_rows {
        let (rev_id, blob) = row?;
        data_map.insert(rev_id, serde_bytes::ByteBuf::from(blob));
    }

    // Load file headers
    let mut file_stmt =
        conn.prepare("SELECT id, active_revision_id, updated, version FROM external_files")?;
    let mut map: HashMap<String, DucExternalFile> = HashMap::new();
    let file_rows = file_stmt.query_map([], |row| {
        let id: String = row.get(0)?;
        Ok((
            id.clone(),
            DucExternalFile {
                id,
                active_revision_id: row.get(1)?,
                updated: row.get(2)?,
                revisions: HashMap::new(),
                version: row.get(3)?,
            },
        ))
    })?;
    for row in file_rows {
        let (k, mut v) = row?;
        v.revisions = revisions_by_file.remove(&k).unwrap_or_default();
        map.insert(k, v);
    }

    let files = if map.is_empty() { None } else { Some(map) };
    let data = if data_map.is_empty() {
        None
    } else {
        Some(data_map)
    };
    Ok((files, data))
}

/// Read from the pre-split schema (external_files + external_file_revisions with data column).
fn read_external_files_v2(conn: &Connection) -> ParseResult<ExternalFilesResult> {
    let mut rev_stmt = conn.prepare(
        "SELECT id, file_id, size_bytes, checksum, source_name, mime_type, message,
                created, last_retrieved, data
         FROM external_file_revisions",
    )?;
    let mut revisions_by_file: HashMap<String, HashMap<String, ExternalFileRevisionMeta>> =
        HashMap::new();
    let mut data_map: HashMap<String, serde_bytes::ByteBuf> = HashMap::new();

    let rev_rows = rev_stmt.query_map([], |row| {
        let rev_id: String = row.get(0)?;
        let file_id: String = row.get(1)?;
        let blob: Vec<u8> = row.get(9)?;
        Ok((
            file_id,
            rev_id.clone(),
            ExternalFileRevisionMeta {
                id: rev_id,
                size_bytes: row.get(2)?,
                checksum: row.get(3)?,
                source_name: row.get(4)?,
                mime_type: row.get(5)?,
                message: row.get(6)?,
                created: row.get(7)?,
                last_retrieved: row.get(8)?,
                locator: None,
            },
            blob,
        ))
    })?;
    for row in rev_rows {
        let (file_id, rev_id, meta, blob) = row?;
        revisions_by_file
            .entry(file_id)
            .or_default()
            .insert(rev_id.clone(), meta);
        data_map.insert(rev_id, serde_bytes::ByteBuf::from(blob));
    }

    // Load the file headers.
    let mut file_stmt =
        conn.prepare("SELECT id, active_revision_id, updated, version FROM external_files")?;
    let mut map: HashMap<String, DucExternalFile> = HashMap::new();
    let file_rows = file_stmt.query_map([], |row| {
        let id: String = row.get(0)?;
        Ok((
            id.clone(),
            DucExternalFile {
                id,
                active_revision_id: row.get(1)?,
                updated: row.get(2)?,
                revisions: HashMap::new(),
                version: row.get(3)?,
            },
        ))
    })?;
    for row in file_rows {
        let (k, mut v) = row?;
        v.revisions = revisions_by_file.remove(&k).unwrap_or_default();
        map.insert(k, v);
    }

    let files = if map.is_empty() { None } else { Some(map) };
    let data = if data_map.is_empty() {
        None
    } else {
        Some(data_map)
    };
    Ok((files, data))
}

/// Fallback for old schema files that only have the flat `external_files` table.
/// Wraps each row in a single-revision DucExternalFile.
fn read_external_files_v1_legacy(conn: &Connection) -> ParseResult<ExternalFilesResult> {
    let mut stmt = conn.prepare(
        "SELECT id, mime_type, data, created, last_retrieved, version FROM external_files",
    )?;
    let mut map = HashMap::new();
    let mut data_map: HashMap<String, serde_bytes::ByteBuf> = HashMap::new();
    let rows = stmt.query_map([], |row| {
        let id: String = row.get(0)?;
        let rev_id = format!("{}_rev1", id);
        let blob: Vec<u8> = row.get(2)?;
        let meta = ExternalFileRevisionMeta {
            id: rev_id.clone(),
            size_bytes: blob.len() as i64,
            checksum: None,
            source_name: None,
            mime_type: row.get(1)?,
            message: None,
            created: row.get(3)?,
            last_retrieved: row.get(4)?,
            locator: None,
        };
        Ok((
            id.clone(),
            rev_id.clone(),
            DucExternalFile {
                id,
                active_revision_id: rev_id.clone(),
                updated: row.get(3)?,
                version: row.get(5)?,
                revisions: {
                    let mut revs = HashMap::new();
                    revs.insert(rev_id.clone(), meta);
                    revs
                },
            },
            blob,
        ))
    })?;
    for row in rows {
        let (k, rev_id, v, blob) = row?;
        data_map.insert(rev_id, serde_bytes::ByteBuf::from(blob));
        map.insert(k, v);
    }
    let files = if map.is_empty() { None } else { Some(map) };
    let data = if data_map.is_empty() {
        None
    } else {
        Some(data_map)
    };
    Ok((files, data))
}

// ─── version_graph ───────────────────────────────────────────────────────────

fn read_version_graph(conn: &Connection) -> ParseResult<Option<VersionGraph>> {
    crate::api::version_control::read_version_graph_for_document_open(conn)
        .map_err(ParseError::from)
}

// ─── defaults ────────────────────────────────────────────────────────────────

fn default_stroke() -> ElementStroke {
    ElementStroke {
        content: ElementContentBase {
            preference: None,
            src: String::new(),
            visible: true,
            opacity: 1.0,
            tiling: None,
            hatch: None,
            image_filter: None,
        },
        width: 1.0,
        style: StrokeStyle {
            preference: None,
            cap: None,
            join: None,
            dash: None,
            dash_line_override: None,
            dash_cap: None,
            miter_limit: None,
        },
        placement: None,
        stroke_sides: None,
    }
}

fn default_background() -> ElementBackground {
    ElementBackground {
        content: ElementContentBase {
            preference: None,
            src: String::new(),
            visible: true,
            opacity: 1.0,
            tiling: None,
            hatch: None,
            image_filter: None,
        },
    }
}

// ── Byte-buffer convenience functions ──────────────────────────────────────
//
// These functions provide a backward-compatible API for parsing .duc files
// from byte buffers. They decompress gzip, create a temp SQLite file (or
// in-memory database on WASM), and read the document state.

/// Parse a `.duc` file (gzip-compressed SQLite bytes) into an [`ExportedDataState`].
///
/// This is the byte-buffer equivalent of [`crate::session::DucSession::open_path`].
/// On non-WASM targets it writes the decompressed SQLite to a temp file.
/// On WASM targets it uses an in-memory database.
pub fn parse_duc_bytes(buf: &[u8]) -> ParseResult<ExportedDataState> {
    let conn = open_duc_bytes_connection(buf)?;
    let state = read_document_state_from_connection(&conn)?;
    Ok(state)
}

/// Parse a `.duc` file lazily — returns everything EXCEPT external file data blobs.
///
/// External file metadata is included; use [`get_external_file_from_bytes`]
/// or [`list_external_files_from_bytes`] for on-demand file access.
pub fn parse_duc_bytes_lazy(buf: &[u8]) -> ParseResult<ExportedDataState> {
    let conn = open_duc_bytes_connection(buf)?;
    let state = read_state_from_connection(&conn, false)?;
    Ok(state)
}

/// List metadata for all external files in a `.duc` byte buffer (without loading blobs).
pub fn list_external_files_from_bytes(buf: &[u8]) -> ParseResult<Vec<ExternalFileMeta>> {
    let conn = open_duc_bytes_connection(buf)?;
    let meta = list_external_files_from_connection(&conn)?;
    Ok(meta)
}

/// Get a single external file revision's chunk data from a `.duc` byte buffer.
///
/// Returns `None` if the file ID is not found.
pub fn get_external_file_from_bytes(buf: &[u8], file_id: &str) -> ParseResult<Option<Vec<u8>>> {
    let conn = open_duc_bytes_connection(buf)?;

    // Find the active revision for this file ID.
    let revision_id: Option<String> = conn
        .query_row(
            "SELECT active_revision_id FROM external_files WHERE id = ?1",
            params![file_id],
            |row| row.get(0),
        )
        .or_else(|e| match e {
            rusqlite::Error::QueryReturnedNoRows => Ok(None),
            e => Err(e),
        })
        .map_err(ParseError::Sqlite)?;

    match revision_id {
        Some(rev_id) => {
            let mut chunks = Vec::new();
            external_file_chunks::stream_revision_chunks_to_writer(&conn, &rev_id, &mut chunks)?;
            Ok(Some(chunks))
        }
        None => Ok(None),
    }
}

/// Open a `.duc` byte buffer as a [`rusqlite::Connection`].
///
/// Decompresses gzip to raw SQLite bytes, then opens an in-memory database
/// (on WASM) or a temp file (on native targets).
pub fn open_duc_bytes_connection(buf: &[u8]) -> ParseResult<Connection> {
    use flate2::read::GzDecoder;
    use std::io::Read;

    // Check for gzip magic header. Legacy `.duc` fixtures used raw DEFLATE,
    // while current exports use gzip and some callers provide raw SQLite.
    let is_gzip = buf.len() >= 2 && buf[0] == 0x1f && buf[1] == 0x8b;

    let mut raw_sqlite: Vec<u8> = if is_gzip {
        let mut decoder = GzDecoder::new(buf);
        let mut out = Vec::new();
        decoder
            .read_to_end(&mut out)
            .map_err(|e| ParseError::Io(format!("gzip decompress: {e}")))?;
        out
    } else if buf.starts_with(b"SQLite format 3\0") {
        buf.to_vec()
    } else {
        let mut decoder = flate2::read::DeflateDecoder::new(buf);
        let mut out = Vec::new();
        decoder
            .read_to_end(&mut out)
            .map_err(|e| ParseError::Io(format!("deflate decompress: {e}")))?;
        out
    };

    if raw_sqlite.len() < 100 || !raw_sqlite.starts_with(b"SQLite format 3\0") {
        return Err(ParseError::Io(format!(
            "decompressed buffer is not a valid SQLite .duc file ({} bytes)",
            raw_sqlite.len()
        )));
    }

    // A standalone database cannot use WAL mode because a `.duc` carries only
    // the main SQLite file, never its `-wal` sidecar. OPFS/raw exports can retain
    // WAL read/write version bytes even after checkpointing, which makes the
    // in-memory WASM connection fail with "unable to open database file".
    if raw_sqlite.starts_with(b"SQLite format 3\0") && (raw_sqlite[18] == 2 || raw_sqlite[19] == 2)
    {
        raw_sqlite[18] = 1;
        raw_sqlite[19] = 1;
    }

    // On WASM, use in-memory database with deserialize. On native, use a temp file.
    #[cfg(all(target_family = "wasm", target_os = "unknown"))]
    {
        use rusqlite::MAIN_DB;
        let mut conn = Connection::open_in_memory().map_err(ParseError::Sqlite)?;
        conn.deserialize_read_exact(MAIN_DB, &raw_sqlite[..], raw_sqlite.len(), false)
            .map_err(|e| ParseError::Io(format!("deserialize: {e}")))?;
        crate::db::bootstrap::bootstrap(&conn)?;
        Ok(conn)
    }

    #[cfg(not(all(target_family = "wasm", target_os = "unknown")))]
    {
        let (path, mut file) = create_temp_sqlite_file_for_parse()
            .map_err(|e| ParseError::Io(format!("temp file: {e}")))?;
        use std::io::Write;
        file.write_all(&raw_sqlite)
            .map_err(|e| ParseError::Io(format!("write temp: {e}")))?;
        drop(file);

        let conn = Connection::open(&path).map_err(ParseError::Sqlite)?;
        crate::db::bootstrap::bootstrap(&conn)?;
        Ok(conn)
    }
}

#[cfg(not(all(target_family = "wasm", target_os = "unknown")))]
fn create_temp_sqlite_file_for_parse() -> std::io::Result<(std::path::PathBuf, std::fs::File)> {
    use std::fs::File;
    use std::path::PathBuf;

    let dir = std::env::temp_dir();
    let id = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let path: PathBuf = dir.join(format!("duc-parse-{id}.sqlite"));
    let file = File::create(&path)?;
    Ok((path, file))
}
