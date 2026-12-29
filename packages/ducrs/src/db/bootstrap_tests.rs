use super::*;
use rusqlite::{params, OptionalExtension};

const LEGACY_SCHEMA: &str = r#"
    PRAGMA application_id = 1146569567;
    PRAGMA user_version = 3000007;
    PRAGMA foreign_keys = ON;

    CREATE TABLE duc_global_state (
        id INTEGER PRIMARY KEY CHECK (id = 1),
        view_background_color TEXT NOT NULL,
        main_scope TEXT NOT NULL,
        scope_exponent_threshold INTEGER NOT NULL DEFAULT 3
    );
    CREATE TABLE duc_local_state (
        id INTEGER PRIMARY KEY CHECK (id = 1),
        scope TEXT NOT NULL DEFAULT 'mm'
    );
    CREATE TABLE duc_issues (
        id TEXT PRIMARY KEY
    );
    CREATE TABLE duc_issue_anchors (
        issue_id TEXT PRIMARY KEY REFERENCES duc_issues(id) ON DELETE CASCADE,
        anchor_type TEXT NOT NULL,
        canvas_scope TEXT
    );
    CREATE TABLE elements (
        id TEXT PRIMARY KEY,
        scope TEXT NOT NULL DEFAULT 'mm'
    );
    CREATE INDEX idx_elements_scope ON elements(scope);

    CREATE TABLE model_viewer_state (
        owner_type TEXT NOT NULL,
        owner_id TEXT NOT NULL,
        PRIMARY KEY (owner_type, owner_id)
    ) WITHOUT ROWID;

    CREATE TABLE external_files (
        id TEXT PRIMARY KEY,
        active_revision_id TEXT NOT NULL,
        updated INTEGER NOT NULL,
        version INTEGER
    ) WITHOUT ROWID;
    CREATE TABLE external_file_revisions (
        id TEXT PRIMARY KEY,
        file_id TEXT NOT NULL REFERENCES external_files(id) ON DELETE CASCADE,
        size_bytes INTEGER NOT NULL DEFAULT 0,
        checksum TEXT,
        source_name TEXT,
        mime_type TEXT NOT NULL,
        message TEXT,
        created INTEGER NOT NULL,
        last_retrieved INTEGER
    ) WITHOUT ROWID;
    CREATE TABLE external_file_revision_data (
        revision_id TEXT PRIMARY KEY REFERENCES external_file_revisions(id) ON DELETE CASCADE,
        data BLOB NOT NULL
    ) WITHOUT ROWID;

    CREATE TABLE schema_migrations (
        id INTEGER PRIMARY KEY AUTOINCREMENT,
        from_schema_version INTEGER NOT NULL,
        to_schema_version INTEGER NOT NULL,
        migration_name TEXT NOT NULL,
        migration_sql TEXT,
        migration_checksum TEXT,
        applied_at INTEGER NOT NULL,
        boundary_checkpoint_id TEXT,
        CHECK (to_schema_version > from_schema_version),
        UNIQUE (from_schema_version, to_schema_version)
    );
    CREATE TABLE version_graph (
        id INTEGER PRIMARY KEY CHECK (id = 1),
        current_version INTEGER NOT NULL DEFAULT 0,
        current_schema_version INTEGER NOT NULL DEFAULT 1,
        user_checkpoint_version_id TEXT,
        latest_version_id TEXT,
        chain_count INTEGER NOT NULL DEFAULT 1,
        total_size INTEGER
    );
    CREATE TABLE version_chains (
        id TEXT PRIMARY KEY,
        schema_version INTEGER NOT NULL,
        start_version INTEGER NOT NULL,
        end_version INTEGER,
        migration_id INTEGER REFERENCES schema_migrations(id),
        root_checkpoint_id TEXT,
        UNIQUE (schema_version, start_version)
    ) WITHOUT ROWID;
    CREATE TABLE checkpoints (
        id TEXT PRIMARY KEY,
        parent_id TEXT,
        chain_id TEXT NOT NULL REFERENCES version_chains(id),
        version_number INTEGER NOT NULL,
        schema_version INTEGER NOT NULL,
        timestamp INTEGER NOT NULL,
        description TEXT,
        is_manual_save INTEGER NOT NULL DEFAULT 0,
        is_schema_boundary INTEGER NOT NULL DEFAULT 0,
        user_id TEXT,
        data BLOB,
        data_checksum TEXT,
        storage_key TEXT,
        size_bytes INTEGER,
        UNIQUE (version_number)
    ) WITHOUT ROWID;
    CREATE TABLE deltas (
        id TEXT PRIMARY KEY,
        parent_id TEXT,
        base_checkpoint_id TEXT NOT NULL REFERENCES checkpoints(id),
        chain_id TEXT NOT NULL REFERENCES version_chains(id),
        delta_sequence INTEGER NOT NULL,
        version_number INTEGER NOT NULL,
        schema_version INTEGER NOT NULL,
        timestamp INTEGER NOT NULL,
        description TEXT,
        is_manual_save INTEGER NOT NULL DEFAULT 0,
        user_id TEXT,
        changeset BLOB NOT NULL,
        changeset_checksum TEXT,
        size_bytes INTEGER,
        UNIQUE (version_number)
    ) WITHOUT ROWID;
"#;

fn read_chunks(conn: &Connection, table: &str, owner_column: &str, owner_id: &str) -> Vec<u8> {
    let sql = format!("SELECT data FROM {table} WHERE {owner_column} = ?1 ORDER BY chunk_index");
    let mut statement = conn.prepare(&sql).expect("prepare chunk query");
    let chunks = statement
        .query_map([owner_id], |row| row.get::<_, Vec<u8>>(0))
        .expect("query chunks");
    let mut bytes = Vec::new();
    for chunk in chunks {
        bytes.extend(chunk.expect("read chunk"));
    }
    bytes
}

fn chunk_layout(
    conn: &Connection,
    table: &str,
    owner_column: &str,
    owner_id: &str,
) -> Vec<(i64, i64, i64)> {
    let sql = format!(
        "SELECT chunk_index, offset_bytes, size_bytes
         FROM {table}
         WHERE {owner_column} = ?1
         ORDER BY chunk_index"
    );
    let mut statement = conn.prepare(&sql).expect("prepare layout query");
    statement
        .query_map([owner_id], |row| {
            Ok((row.get(0)?, row.get(1)?, row.get(2)?))
        })
        .expect("query chunk layout")
        .collect::<rusqlite::Result<Vec<_>>>()
        .expect("read chunk layout")
}

fn declared_user_versions(sql: &str) -> Vec<i64> {
    sql.lines()
        .filter_map(|line| {
            line.trim()
                .strip_prefix("PRAGMA user_version")
                .and_then(|value| value.trim().strip_prefix('='))
                .map(|value| value.trim().trim_end_matches(';').trim())
                .and_then(|value| value.parse().ok())
        })
        .collect()
}

#[test]
fn migration_registry_is_contiguous_atomic_and_self_describing() {
    assert!(
        !MIGRATIONS.is_empty(),
        "migration registry must not be empty"
    );
    assert_eq!(MIGRATIONS[0].0, 3_000_000);
    assert_eq!(
        MIGRATIONS.last().map(|(_, to, _)| *to),
        Some(CURRENT_VERSION)
    );

    for (index, (from, to, sql)) in MIGRATIONS.iter().enumerate() {
        assert!(to > from, "migration {from}→{to} must move forward");
        assert_eq!(
            declared_user_versions(sql),
            vec![*to],
            "migration {from}→{to} must declare exactly its target version"
        );

        let begin = sql
            .find("BEGIN IMMEDIATE;")
            .unwrap_or_else(|| panic!("migration {from}→{to} must begin a transaction"));
        let version = sql
            .find("PRAGMA user_version")
            .expect("migration target pragma");
        let commit = sql
            .find("COMMIT;")
            .unwrap_or_else(|| panic!("migration {from}→{to} must commit its transaction"));
        assert!(
            begin < version && version < commit,
            "migration {from}→{to} must update user_version inside its transaction"
        );

        if let Some((next_from, _, _)) = MIGRATIONS.get(index + 1) {
            assert_eq!(
                *to, *next_from,
                "migration chain has a gap or branch after {from}→{to}"
            );
        }
    }
}

#[test]
fn fresh_bootstrap_is_complete_idempotent_and_enforces_core_constraints() {
    let conn = Connection::open_in_memory().expect("open database");
    bootstrap(&conn).expect("bootstrap fresh database");
    bootstrap(&conn).expect("bootstrap current database again");

    assert_eq!(
        conn.pragma_query_value::<i64, _>(None, "application_id", |row| row.get(0))
            .expect("read application id"),
        APP_ID
    );
    assert_eq!(
        conn.pragma_query_value::<i64, _>(None, "user_version", |row| row.get(0))
            .expect("read user version"),
        CURRENT_VERSION
    );
    assert_eq!(
        conn.pragma_query_value::<i64, _>(None, "foreign_keys", |row| row.get(0))
            .expect("read foreign key mode"),
        1
    );

    for table in [
        "schema_migrations",
        "version_graph",
        "version_chains",
        "checkpoints",
        "checkpoint_data_chunks",
        "deltas",
        "delta_changeset_chunks",
    ] {
        let exists: bool = conn
            .query_row(
                "SELECT EXISTS(
                    SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = ?1
                 )",
                [table],
                |row| row.get(0),
            )
            .expect("query version-control table");
        assert!(exists, "fresh bootstrap is missing {table}");
    }

    let graph_rows: i64 = conn
        .query_row("SELECT COUNT(*) FROM version_graph", [], |row| row.get(0))
        .expect("count version graph rows");
    assert_eq!(graph_rows, 1);
    assert!(conn
        .execute(
            "INSERT INTO schema_migrations
                (from_schema_version, to_schema_version, migration_name, applied_at)
             VALUES (2, 1, 'backwards', 1)",
            [],
        )
        .is_err());
    assert!(conn
        .execute(
            "INSERT INTO checkpoints
                (id, chain_id, version_number, schema_version, timestamp)
             VALUES ('orphan', 'missing-chain', 1, 1, 1)",
            [],
        )
        .is_err());

    let foreign_key_errors: i64 = conn
        .query_row("SELECT COUNT(*) FROM pragma_foreign_key_check", [], |row| {
            row.get(0)
        })
        .expect("check foreign keys");
    assert_eq!(foreign_key_errors, 0);
}

#[test]
fn failed_fresh_bootstrap_rolls_back_every_schema_object() {
    let conn = Connection::open_in_memory().expect("open database");
    let broken_search_schema = "
        CREATE TABLE bootstrap_probe (id INTEGER PRIMARY KEY);
        SELECT * FROM table_that_does_not_exist;
    ";

    let error = bootstrap_fresh_database_with_schemas(
        &conn,
        DUC_SCHEMA,
        VERSION_CONTROL_SCHEMA,
        broken_search_schema,
    )
    .expect_err("broken final schema must fail bootstrap");
    assert!(error.to_string().contains("search.sql apply failed"));

    assert_eq!(
        conn.pragma_query_value::<i64, _>(None, "user_version", |row| row.get(0))
            .expect("read rolled-back version"),
        0
    );
    let leaked_objects: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM sqlite_master
             WHERE name IN ('elements', 'version_graph', 'bootstrap_probe')",
            [],
            |row| row.get(0),
        )
        .expect("count leaked schema objects");
    assert_eq!(leaked_objects, 0);

    bootstrap(&conn).expect("retry canonical bootstrap after rollback");
    assert_eq!(
        conn.pragma_query_value::<i64, _>(None, "user_version", |row| row.get(0))
            .expect("read retried version"),
        CURRENT_VERSION
    );
}

#[test]
fn failed_migration_rolls_back_ddl_and_restores_connection_pragmas() {
    let conn = Connection::open_in_memory().expect("open database");
    conn.execute_batch(
        "PRAGMA user_version = 123;
         PRAGMA foreign_keys = ON;",
    )
    .expect("initialize legacy connection");
    let broken_migration = "
        PRAGMA foreign_keys = OFF;
        BEGIN IMMEDIATE;
        CREATE TABLE leaked_migration_table (id INTEGER PRIMARY KEY);
        SELECT * FROM table_that_does_not_exist;
        PRAGMA user_version = 124;
        COMMIT;
    ";

    let error =
        apply_migration(&conn, 123, 124, broken_migration).expect_err("broken migration must fail");
    assert!(error.to_string().contains("migration 123→124 failed"));
    assert_eq!(
        conn.pragma_query_value::<i64, _>(None, "user_version", |row| row.get(0))
            .expect("read preserved version"),
        123
    );
    assert_eq!(
        conn.pragma_query_value::<i64, _>(None, "foreign_keys", |row| row.get(0))
            .expect("read restored foreign key mode"),
        1
    );
    let leaked_table: bool = conn
        .query_row(
            "SELECT EXISTS(
                SELECT 1 FROM sqlite_master
                WHERE type = 'table' AND name = 'leaked_migration_table'
             )",
            [],
            |row| row.get(0),
        )
        .expect("query leaked migration table");
    assert!(!leaked_table);
}

#[test]
fn unsupported_schema_version_is_rejected_before_normalization() {
    let conn = Connection::open_in_memory().expect("open database");
    conn.execute_batch(
        "PRAGMA user_version = 2999999;
         CREATE TABLE legacy_marker (value TEXT);
         INSERT INTO legacy_marker (value) VALUES ('untouched');",
    )
    .expect("create unsupported database");

    let error = bootstrap(&conn).expect_err("unsupported version must fail");
    assert!(error
        .to_string()
        .contains("unsupported schema version 2999999"));
    assert_eq!(
        conn.pragma_query_value::<i64, _>(None, "user_version", |row| row.get(0))
            .expect("read unsupported version"),
        2_999_999
    );
    let marker: String = conn
        .query_row("SELECT value FROM legacy_marker", [], |row| row.get(0))
        .expect("read untouched marker");
    assert_eq!(marker, "untouched");
}

#[test]
fn current_version_requires_the_duc_identity_and_version_control_schema() {
    let missing_schema = Connection::open_in_memory().expect("open database");
    missing_schema
        .execute_batch(&format!(
            "PRAGMA application_id = {APP_ID};
             PRAGMA user_version = {CURRENT_VERSION};"
        ))
        .expect("mark partial database current");
    let missing_error = bootstrap(&missing_schema).expect_err("partial current schema must fail");
    assert!(missing_error
        .to_string()
        .contains("missing required table version_graph"));

    let wrong_identity = Connection::open_in_memory().expect("open database");
    bootstrap(&wrong_identity).expect("bootstrap valid database");
    wrong_identity
        .pragma_update(None, "application_id", 7)
        .expect("corrupt application id");
    let identity_error = bootstrap(&wrong_identity).expect_err("wrong application id must fail");
    assert!(identity_error
        .to_string()
        .contains("unexpected application_id: 7"));
}

#[test]
fn legacy_version_graph_normalization_repairs_missing_checkpoint_chain() {
    let conn = Connection::open_in_memory().expect("open database");
    conn.execute_batch(VERSION_CONTROL_SCHEMA)
        .expect("apply version-control schema");
    conn.execute_batch(
        "PRAGMA foreign_keys = OFF;
         UPDATE version_graph
         SET current_version = 1,
             current_schema_version = 3000000,
             user_checkpoint_version_id = 'checkpoint-1',
             latest_version_id = 'checkpoint-1',
             total_size = 4
         WHERE id = 1;
         INSERT INTO checkpoints
             (id, chain_id, version_number, schema_version, timestamp, size_bytes)
         VALUES ('checkpoint-1', '', 1, 3000000, 1, 4);",
    )
    .expect("create legacy graph without chain metadata");

    let errors_before: i64 = conn
        .query_row("SELECT COUNT(*) FROM pragma_foreign_key_check", [], |row| {
            row.get(0)
        })
        .expect("count legacy foreign key errors");
    assert_eq!(errors_before, 1);

    normalize_legacy_version_graph(&conn).expect("normalize legacy version graph");

    let repaired: (String, i32, i64, Option<i64>, Option<String>) = conn
        .query_row(
            "SELECT version_chains.id, version_chains.schema_version,
                    version_chains.start_version, version_chains.end_version,
                    version_chains.root_checkpoint_id
             FROM checkpoints
             INNER JOIN version_chains ON version_chains.id = checkpoints.chain_id
             WHERE checkpoints.id = 'checkpoint-1'",
            [],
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
        .expect("read repaired chain");
    assert_eq!(repaired.0, "legacy-chain-3000000");
    assert_eq!(repaired.1, 3_000_000);
    assert_eq!(repaired.2, 1);
    assert_eq!(repaired.3, None);
    assert_eq!(repaired.4.as_deref(), Some("checkpoint-1"));
    let errors_after: i64 = conn
        .query_row("SELECT COUNT(*) FROM pragma_foreign_key_check", [], |row| {
            row.get(0)
        })
        .expect("count repaired foreign key errors");
    assert_eq!(errors_after, 0);
}

#[test]
fn current_schema_reopen_repairs_missing_checkpoint_chain() {
    let conn = Connection::open_in_memory().expect("open database");
    bootstrap(&conn).expect("bootstrap current database");
    conn.execute_batch(
        "PRAGMA foreign_keys = OFF;
         UPDATE version_graph
         SET current_version = 1,
             current_schema_version = 4000000,
             user_checkpoint_version_id = 'checkpoint-1',
             latest_version_id = 'checkpoint-1',
             total_size = 4
         WHERE id = 1;
         INSERT INTO checkpoints
             (id, chain_id, version_number, schema_version, timestamp, size_bytes)
         VALUES ('checkpoint-1', '', 1, 4000000, 1, 4);",
    )
    .expect("create current graph without chain metadata");

    bootstrap(&conn).expect("reopen and normalize current database");

    let repaired_chain: String = conn
        .query_row(
            "SELECT chain_id FROM checkpoints WHERE id = 'checkpoint-1'",
            [],
            |row| row.get(0),
        )
        .expect("read repaired checkpoint chain");
    assert_eq!(repaired_chain, "legacy-chain-4000000");
    let foreign_key_errors: i64 = conn
        .query_row("SELECT COUNT(*) FROM pragma_foreign_key_check", [], |row| {
            row.get(0)
        })
        .expect("check repaired foreign keys");
    assert_eq!(foreign_key_errors, 0);
}

#[test]
fn migration_chain_preserves_the_prerelease_schema_step() {
    let next_version = |from_version| {
        MIGRATIONS
            .iter()
            .find(|(from, _, _)| *from == from_version)
            .map(|(_, to, _)| *to)
    };

    assert_eq!(next_version(3_000_007), Some(3_000_008));
    assert_eq!(next_version(3_000_008), Some(3_000_009));
    assert_eq!(next_version(3_000_009), Some(4_000_000));
}

#[test]
fn migrates_prerelease_3000001_split_revision_storage_without_data_loss() {
    let conn = Connection::open_in_memory().expect("open database");
    conn.execute_batch(
        r#"
        PRAGMA application_id = 1146569567;
        PRAGMA user_version = 3000001;
        PRAGMA foreign_keys = ON;

        CREATE TABLE external_files (
            id TEXT PRIMARY KEY,
            active_revision_id TEXT NOT NULL,
            updated INTEGER NOT NULL,
            version INTEGER
        ) WITHOUT ROWID;
        CREATE TABLE external_file_revisions (
            id TEXT PRIMARY KEY,
            file_id TEXT NOT NULL REFERENCES external_files(id) ON DELETE CASCADE,
            size_bytes INTEGER NOT NULL DEFAULT 0,
            checksum TEXT,
            source_name TEXT,
            mime_type TEXT NOT NULL,
            message TEXT,
            created INTEGER NOT NULL,
            last_retrieved INTEGER
        ) WITHOUT ROWID;
        CREATE TABLE external_file_revision_data (
            revision_id TEXT PRIMARY KEY REFERENCES external_file_revisions(id) ON DELETE CASCADE,
            data BLOB NOT NULL
        ) WITHOUT ROWID;
        CREATE TABLE _external_file_revision_data_v3000001 (
            revision_id TEXT PRIMARY KEY,
            data BLOB NOT NULL
        ) WITHOUT ROWID;
        CREATE TABLE external_file_revision_chunks (
            revision_id TEXT NOT NULL REFERENCES external_file_revisions(id) ON DELETE CASCADE,
            chunk_index INTEGER NOT NULL,
            offset_bytes INTEGER NOT NULL,
            size_bytes INTEGER NOT NULL,
            data BLOB NOT NULL,
            PRIMARY KEY (revision_id, chunk_index)
        ) WITHOUT ROWID;

        INSERT INTO external_files (id, active_revision_id, updated)
        VALUES ('file-1', 'revision-1', 1),
               ('file-2', 'revision-2', 1);
        INSERT INTO external_file_revisions (
            id, file_id, size_bytes, mime_type, created
        ) VALUES ('revision-1', 'file-1', 4, 'application/octet-stream', 1),
                 ('revision-2', 'file-2', 4, 'application/octet-stream', 1);
        INSERT INTO external_file_revision_data (revision_id, data)
        VALUES ('revision-1', X'01020304');
        INSERT INTO external_file_revision_chunks (
            revision_id, chunk_index, offset_bytes, size_bytes, data
        ) VALUES ('revision-2', 0, 0, 2, X'0506'),
                 ('revision-2', 1, 2, 2, X'0708');
        "#,
    )
    .expect("create split prerelease schema");

    normalize_external_revision_storage(&conn).expect("normalize split storage");
    normalize_external_revision_storage(&conn).expect("retry normalized split storage");
    let (_, _, migration) = MIGRATIONS
        .iter()
        .find(|(from, to, _)| *from == 3_000_001 && *to == 3_000_002)
        .expect("find revision split migration");
    conn.execute_batch(migration)
        .expect("run canonical migration");

    let data: Vec<u8> = conn
        .query_row(
            "SELECT data FROM external_file_revision_data WHERE revision_id = 'revision-1'",
            [],
            |row| row.get(0),
        )
        .expect("read migrated revision data");
    assert_eq!(data, vec![1, 2, 3, 4]);
    let chunked_data: Vec<u8> = conn
        .query_row(
            "SELECT data FROM external_file_revision_data WHERE revision_id = 'revision-2'",
            [],
            |row| row.get(0),
        )
        .expect("read migrated chunked revision data");
    assert_eq!(chunked_data, vec![5, 6, 7, 8]);
    assert_eq!(
        conn.pragma_query_value::<i64, _>(None, "user_version", |row| row.get(0))
            .expect("read user version"),
        3_000_002
    );
    assert_eq!(
        conn.query_row("SELECT count(*) FROM pragma_foreign_key_check", [], |row| {
            row.get::<_, i64>(0)
        },)
            .expect("check foreign keys"),
        0
    );
}

#[test]
fn table_grid_migration_preserves_tables_without_files() {
    let conn = Connection::open_in_memory().expect("open database");
    conn.execute_batch(
        r#"
        PRAGMA foreign_keys = ON;
        PRAGMA user_version = 3000005;

        CREATE TABLE elements (
            id TEXT PRIMARY KEY
        ) WITHOUT ROWID;
        CREATE TABLE document_grid_config (
            element_id            TEXT PRIMARY KEY REFERENCES elements(id) ON DELETE CASCADE,
            file_id               TEXT,
            grid_columns          INTEGER NOT NULL DEFAULT 1,
            grid_gap_x            REAL NOT NULL DEFAULT 0.0,
            grid_gap_y            REAL NOT NULL DEFAULT 0.0,
            grid_first_page_alone INTEGER NOT NULL DEFAULT 0,
            grid_scale            REAL NOT NULL DEFAULT 1.0
        ) WITHOUT ROWID;
        CREATE TABLE element_table (
            element_id TEXT PRIMARY KEY REFERENCES elements(id) ON DELETE CASCADE,
            file_id    TEXT
        ) WITHOUT ROWID;

        INSERT INTO elements (id) VALUES ('table-without-file'), ('table-with-config');
        INSERT INTO element_table (element_id, file_id)
        VALUES ('table-without-file', NULL), ('table-with-config', 'legacy-file');
        INSERT INTO document_grid_config (
            element_id, file_id, grid_columns, grid_gap_x, grid_gap_y,
            grid_first_page_alone, grid_scale
        ) VALUES ('table-with-config', 'current-file', 2, 3.0, 4.0, 1, 0.5);

        CREATE TABLE element_table_new (
            element_id TEXT PRIMARY KEY REFERENCES document_grid_config(element_id) ON DELETE CASCADE
        ) WITHOUT ROWID;
        INSERT INTO element_table_new (element_id) VALUES ('table-with-config');
        "#,
    )
    .expect("create legacy table schema");

    let (_, _, migration) = MIGRATIONS
        .iter()
        .find(|(from, to, _)| *from == 3_000_005 && *to == 3_000_006)
        .expect("find table grid migration");
    conn.execute_batch(migration)
        .expect("migrate table grid config");

    let migrated_without_file: (Option<String>, i64, f64) = conn
        .query_row(
            "SELECT file_id, grid_columns, grid_scale
             FROM document_grid_config
             WHERE element_id = 'table-without-file'",
            [],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .expect("read migrated table config");
    assert_eq!(migrated_without_file, (None, 1, 1.0));

    let preserved_config: (Option<String>, i64, f64) = conn
        .query_row(
            "SELECT file_id, grid_columns, grid_scale
             FROM document_grid_config
             WHERE element_id = 'table-with-config'",
            [],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .expect("read existing table config");
    assert_eq!(preserved_config, (Some("current-file".to_string()), 2, 0.5));

    let migrated_table_count: i64 = conn
        .query_row("SELECT count(*) FROM element_table", [], |row| row.get(0))
        .expect("count migrated tables");
    assert_eq!(migrated_table_count, 2);
    assert_eq!(
        conn.pragma_query_value::<i64, _>(None, "user_version", |row| row.get(0))
            .expect("read user version"),
        3_000_006
    );
    let foreign_key_errors: i64 = conn
        .query_row("SELECT count(*) FROM pragma_foreign_key_check", [], |row| {
            row.get(0)
        })
        .expect("check foreign keys");
    assert_eq!(foreign_key_errors, 0);
}

#[test]
fn migrates_legacy_payloads_losslessly_into_bounded_chunks() {
    let conn = Connection::open_in_memory().expect("open database");
    conn.execute_batch(LEGACY_SCHEMA)
        .expect("apply legacy schema");
    conn.execute(
        "INSERT INTO duc_global_state (id, view_background_color, main_scope) VALUES (1, '#f8e9b9', 'mm')",
        [],
    )
    .expect("insert legacy background color");

    let payload: Vec<u8> = (0..(8 * 1024 * 1024 + 17))
        .map(|index| (index % 251) as u8)
        .collect();
    conn.execute(
        "INSERT INTO external_files (id, active_revision_id, updated)
         VALUES ('file-1', 'revision-1', 1)",
        [],
    )
    .expect("insert external file");
    conn.execute(
        "INSERT INTO external_file_revisions
         (id, file_id, size_bytes, mime_type, created)
         VALUES ('revision-1', 'file-1', 1, 'application/octet-stream', 1)",
        [],
    )
    .expect("insert external revision");
    conn.execute(
        "INSERT INTO external_file_revision_data (revision_id, data) VALUES (?1, ?2)",
        params!["revision-1", &payload],
    )
    .expect("insert external data");

    conn.execute(
        "INSERT INTO version_graph (id, current_version, current_schema_version)
         VALUES (1, 3, 3000007)",
        [],
    )
    .expect("insert version graph");
    conn.execute(
        "INSERT INTO version_chains (id, schema_version, start_version)
         VALUES ('chain-1', 3000007, 1)",
        [],
    )
    .expect("insert version chain");
    conn.execute(
        "INSERT INTO checkpoints
         (id, chain_id, version_number, schema_version, timestamp, data, size_bytes)
         VALUES ('checkpoint-1', 'chain-1', 1, 3000007, 1, ?1, 2)",
        [&payload],
    )
    .expect("insert checkpoint");
    conn.execute(
        "INSERT INTO checkpoints
         (id, parent_id, chain_id, version_number, schema_version, timestamp,
          data, storage_key, size_bytes)
         VALUES ('checkpoint-external', 'checkpoint-1', 'chain-1', 2, 3000007, 2,
                 NULL, 'remote-key', 99)",
        [],
    )
    .expect("insert external checkpoint");
    conn.execute(
        "INSERT INTO deltas
         (id, base_checkpoint_id, chain_id, delta_sequence, version_number,
          schema_version, timestamp, changeset, size_bytes)
         VALUES ('delta-1', 'checkpoint-1', 'chain-1', 1, 3, 3000007, 3, ?1, 3)",
        [&payload],
    )
    .expect("insert delta");

    bootstrap(&conn).expect("migrate legacy database");

    assert_eq!(
        conn.pragma_query_value::<i64, _>(None, "user_version", |row| row.get(0))
            .expect("read user_version"),
        CURRENT_VERSION
    );
    let (color, locked): (String, bool) = conn
        .query_row(
            "SELECT view_background_color, lock_background_color FROM duc_global_state",
            [],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .expect("read migrated background settings");
    assert_eq!(color, "#f8e9b9");
    assert!(!locked);

    let expected_layout = vec![(0, 0, 8_388_608), (1, 8_388_608, 17)];
    assert_eq!(
        chunk_layout(
            &conn,
            "external_file_revision_chunks",
            "revision_id",
            "revision-1"
        ),
        expected_layout
    );
    assert_eq!(
        chunk_layout(
            &conn,
            "checkpoint_data_chunks",
            "checkpoint_id",
            "checkpoint-1"
        ),
        expected_layout
    );
    assert_eq!(
        chunk_layout(&conn, "delta_changeset_chunks", "delta_id", "delta-1"),
        expected_layout
    );
    assert_eq!(
        read_chunks(
            &conn,
            "external_file_revision_chunks",
            "revision_id",
            "revision-1"
        ),
        payload
    );
    assert_eq!(
        read_chunks(
            &conn,
            "checkpoint_data_chunks",
            "checkpoint_id",
            "checkpoint-1"
        ),
        payload
    );
    assert_eq!(
        read_chunks(&conn, "delta_changeset_chunks", "delta_id", "delta-1"),
        payload
    );

    let migrated_size: i64 = conn
        .query_row(
            "SELECT size_bytes FROM checkpoints WHERE id = 'checkpoint-1'",
            [],
            |row| row.get(0),
        )
        .expect("read checkpoint size");
    assert_eq!(migrated_size, payload.len() as i64);
    let external_size: i64 = conn
        .query_row(
            "SELECT size_bytes FROM checkpoints WHERE id = 'checkpoint-external'",
            [],
            |row| row.get(0),
        )
        .expect("read external checkpoint size");
    assert_eq!(external_size, 99);
    let external_chunk: Option<i64> = conn
        .query_row(
            "SELECT 1 FROM checkpoint_data_chunks
             WHERE checkpoint_id = 'checkpoint-external'",
            [],
            |row| row.get(0),
        )
        .optional()
        .expect("query external checkpoint chunks");
    assert!(external_chunk.is_none());

    let foreign_key_errors: i64 = conn
        .query_row("SELECT count(*) FROM pragma_foreign_key_check", [], |row| {
            row.get(0)
        })
        .expect("check foreign keys");
    assert_eq!(foreign_key_errors, 0);

    bootstrap(&conn).expect("reopen migrated database");
    assert_eq!(
        read_chunks(
            &conn,
            "checkpoint_data_chunks",
            "checkpoint_id",
            "checkpoint-1"
        ),
        payload
    );
}

#[test]
fn studio_migration_matches_a_fresh_schema_and_keeps_viewer_states() {
    let viewer_state_columns = |conn: &Connection| -> Vec<(String, String, bool, Option<String>)> {
        conn.prepare("SELECT name, type, \"notnull\", dflt_value FROM pragma_table_info('model_viewer_state')")
            .expect("prepare column list")
            .query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)))
            .expect("read columns")
            .collect::<Result<_, _>>()
            .expect("collect columns")
    };

    let fresh = Connection::open_in_memory().expect("open fresh database");
    bootstrap(&fresh).expect("create current schema");

    let conn = Connection::open_in_memory().expect("open previous database");
    bootstrap(&conn).expect("create schema");
    let added: Vec<String> = viewer_state_columns(&conn)
        .into_iter()
        .map(|column| column.0)
        .filter(|name| name.starts_with("studio_"))
        .collect();
    assert_eq!(added.len(), 14);
    for name in &added {
        conn.execute_batch(&format!("ALTER TABLE model_viewer_state DROP COLUMN {name}"))
            .expect("return to the previous schema");
    }
    conn.execute_batch(
        "PRAGMA user_version = 4000003;
         INSERT INTO model_viewer_state (owner_type, owner_id, zebra_active, zebra_stripe_count)
         VALUES ('issue_anchor', 'issue-1', 1, 7);",
    )
    .expect("insert previous viewer state");

    bootstrap(&conn).expect("migrate previous database");

    assert_eq!(viewer_state_columns(&conn), viewer_state_columns(&fresh));
    let kept: (bool, i64, bool, String, f64) = conn
        .query_row(
            "SELECT zebra_active, zebra_stripe_count, studio_active, studio_background, studio_roughness
             FROM model_viewer_state WHERE owner_id = 'issue-1'",
            [],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?, row.get(4)?)),
        )
        .expect("read migrated viewer state");
    assert_eq!(kept, (true, 7, false, "transparent".to_string(), 0.4));
    assert_eq!(
        conn.pragma_query_value::<i64, _>(None, "user_version", |row| row.get(0))
            .expect("read user_version"),
        CURRENT_VERSION
    );
    let foreign_key_errors: i64 = conn
        .query_row("SELECT count(*) FROM pragma_foreign_key_check", [], |row| row.get(0))
        .expect("check foreign keys");
    assert_eq!(foreign_key_errors, 0);
}
