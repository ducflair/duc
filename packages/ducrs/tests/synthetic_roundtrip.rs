mod common;

use std::fs::{self, File};

use duc::external_file_chunks::MIN_EXTERNAL_FILE_CHUNK_SIZE;
use duc::session::{DucSession, DucSessionOptions};

fn finish_session_to_temp_path(session: DucSession, label: &str) -> std::path::PathBuf {
    let path = common::temp_path(label, "duc");
    session
        .finish_to_path(&path)
        .unwrap_or_else(|e| panic!("finish {label} export: {e}"));
    path
}

fn clear_streamed_payloads(state: &mut duc::types::ExportedDataState) {
    state.external_files_data = None;
    if let Some(version_graph) = &mut state.version_graph {
        for checkpoint in &mut version_graph.checkpoints {
            checkpoint.data.clear();
        }
        for delta in &mut version_graph.deltas {
            delta.payload.clear();
        }
    }
}

#[test]
fn synthetic_roundtrip_preserves_indexed_parser_fields() {
    let state = common::synthetic_roundtrip_state();
    let mut export_session = DucSession::create_export_session().expect("create export session");
    export_session
        .write_document_state(&state)
        .expect("write synthetic state");
    let path = finish_session_to_temp_path(export_session, "synthetic-roundtrip");
    let read_session = DucSession::open_path(&path).expect("open synthetic state");
    let parsed = read_session
        .read_document_state()
        .expect("read synthetic state");
    let mut expected = state.clone();
    clear_streamed_payloads(&mut expected);

    assert_eq!(
        common::canonicalize_roundtrip_state(expected.clone()),
        common::canonicalize_roundtrip_state(parsed),
    );

    let revision_path = common::temp_path("synthetic-revision", "bin");
    {
        let mut revision_file = File::create(&revision_path).expect("create revision output");
        let len = read_session
            .stream_external_file_revision_to_writer("file-image-rev-1", &mut revision_file)
            .expect("stream synthetic revision");
        assert_eq!(len, 4);
    }
    let streamed_revision = fs::read(&revision_path).expect("read streamed revision");
    assert_eq!(streamed_revision, vec![1, 2, 3, 4]);
    let _ = fs::remove_file(revision_path);
    let _ = fs::remove_file(path);
}

#[test]
fn session_export_streams_external_file_revision_chunks() {
    let mut state = common::synthetic_roundtrip_state();
    let revision_id = "file-image-rev-2";
    let file_bytes: Vec<u8> = (0..(MIN_EXTERNAL_FILE_CHUNK_SIZE + 7))
        .map(|i| (i % 251) as u8)
        .collect();

    state
        .external_files_data
        .as_mut()
        .expect("synthetic files data")
        .insert(
            revision_id.to_string(),
            serde_bytes::ByteBuf::from(file_bytes.clone()),
        );
    state
        .external_files
        .as_mut()
        .and_then(|files| files.get_mut("file-image"))
        .and_then(|file| file.revisions.get_mut(revision_id))
        .expect("synthetic revision")
        .size_bytes = file_bytes.len() as i64;

    let options =
        DucSessionOptions::with_chunk_size(MIN_EXTERNAL_FILE_CHUNK_SIZE).expect("valid chunk size");
    let mut export_session =
        DucSession::create_export_session_with_options(options).expect("create export session");
    export_session
        .write_document_state(&state)
        .expect("write document state");

    let path = finish_session_to_temp_path(export_session, "external-chunks");

    let read_session = DucSession::open_path(&path).expect("open read session");
    let mut chunk_sizes = Vec::new();
    read_session
        .for_each_external_file_revision_chunk(revision_id, |chunk| {
            chunk_sizes.push(chunk.data.len());
            Ok(())
        })
        .expect("iterate chunks");
    assert_eq!(chunk_sizes, vec![MIN_EXTERNAL_FILE_CHUNK_SIZE, 7]);

    let mut streamed = Vec::new();
    let streamed_len = read_session
        .stream_external_file_revision_to_writer(revision_id, &mut streamed)
        .expect("stream revision");
    assert_eq!(streamed_len, file_bytes.len() as u64);
    assert_eq!(streamed, file_bytes);

    let mut streamed_again = Vec::new();
    read_session
        .stream_external_file_revision_to_writer(revision_id, &mut streamed_again)
        .expect("stream chunked revision again");
    assert_eq!(streamed_again.as_slice(), file_bytes.as_slice());
    let _ = fs::remove_file(path);
}

#[test]
fn session_export_streams_version_graph_payload_chunks() {
    let mut state = common::synthetic_roundtrip_state();
    let checkpoint_bytes: Vec<u8> = (0..(MIN_EXTERNAL_FILE_CHUNK_SIZE + 11))
        .map(|i| (i % 239) as u8)
        .collect();
    let delta_bytes: Vec<u8> = (0..(MIN_EXTERNAL_FILE_CHUNK_SIZE + 13))
        .map(|i| (i % 227) as u8)
        .collect();

    let version_graph = state.version_graph.as_mut().expect("version graph");
    let checkpoint = version_graph
        .checkpoints
        .iter_mut()
        .find(|checkpoint| checkpoint.base.id == "checkpoint-1")
        .expect("checkpoint");
    checkpoint.data = checkpoint_bytes.clone();
    checkpoint.size_bytes = checkpoint_bytes.len() as i64;

    let delta = version_graph
        .deltas
        .iter_mut()
        .find(|delta| delta.base.id == "delta-1")
        .expect("delta");
    delta.payload = delta_bytes.clone();
    delta.size_bytes = delta_bytes.len() as i64;
    version_graph.metadata.total_size = checkpoint_bytes.len() as i64 + delta_bytes.len() as i64;

    let options =
        DucSessionOptions::with_chunk_size(MIN_EXTERNAL_FILE_CHUNK_SIZE).expect("valid chunk size");
    let mut export_session =
        DucSession::create_export_session_with_options(options).expect("create export session");
    export_session
        .write_document_state(&state)
        .expect("write document state");

    let path = finish_session_to_temp_path(export_session, "version-graph-chunks");

    let read_session = DucSession::open_path(&path).expect("open read session");

    let mut streamed_checkpoint = Vec::new();
    let checkpoint_len = read_session
        .stream_checkpoint_data_to_writer("checkpoint-1", &mut streamed_checkpoint)
        .expect("stream checkpoint");
    assert_eq!(checkpoint_len, checkpoint_bytes.len() as u64);
    assert_eq!(streamed_checkpoint, checkpoint_bytes);

    let mut streamed_delta = Vec::new();
    let delta_len = read_session
        .stream_delta_changeset_to_writer("delta-1", &mut streamed_delta)
        .expect("stream delta");
    assert_eq!(delta_len, delta_bytes.len() as u64);
    assert_eq!(streamed_delta, delta_bytes);

    let parsed = read_session
        .read_document_state()
        .expect("read document state");
    let parsed_graph = parsed.version_graph.as_ref().expect("parsed version graph");
    assert!(parsed_graph.checkpoints[0].data.is_empty());
    assert!(parsed_graph.deltas[0].payload.is_empty());
    let _ = fs::remove_file(path);
}

#[test]
fn synthetic_roundtrip_numbers_deltas_per_base_checkpoint() {
    let mut state = common::synthetic_roundtrip_state();
    let graph = state.version_graph.as_mut().expect("version graph");

    let mut checkpoint = graph.checkpoints[0].clone();
    checkpoint.base.id = "checkpoint-3".to_string();
    checkpoint.base.parent_id = Some("checkpoint-1".to_string());
    checkpoint.version_number = 3;
    checkpoint.data = vec![21, 34, 55, 89, 144];
    checkpoint.size_bytes = checkpoint.data.len() as i64;
    graph.checkpoints.push(checkpoint);

    let mut delta = graph.deltas[0].clone();
    delta.base.id = "delta-4".to_string();
    delta.base.parent_id = Some("checkpoint-3".to_string());
    delta.version_number = 4;
    delta.base_checkpoint_id = "checkpoint-3".to_string();
    delta.payload = vec![2, 3, 5, 7, 11, 13];
    delta.size_bytes = delta.payload.len() as i64;
    graph.deltas.push(delta);

    graph.latest_version_id = "delta-4".to_string();
    graph.metadata.current_version = 4;
    graph.metadata.total_size = graph
        .checkpoints
        .iter()
        .map(|checkpoint| checkpoint.size_bytes)
        .chain(graph.deltas.iter().map(|delta| delta.size_bytes))
        .sum();
    graph.chains[0].end_version = Some(4);

    let mut export_session = DucSession::create_export_session().expect("create export session");
    export_session
        .write_document_state(&state)
        .expect("write multi-checkpoint state");
    let path = finish_session_to_temp_path(export_session, "multi-checkpoint-version-graph");
    let read_session = DucSession::open_path(&path).expect("open multi-checkpoint state");
    let parsed = read_session
        .read_document_state()
        .expect("read multi-checkpoint state");
    let parsed_graph = parsed.version_graph.expect("parsed version graph");
    assert_eq!(parsed_graph.checkpoints.len(), 2);
    assert_eq!(parsed_graph.deltas.len(), 2);
    assert_eq!(parsed_graph.metadata.current_version, 4);
    assert_eq!(parsed_graph.latest_version_id, "delta-4");
    let _ = fs::remove_file(path);
}

#[test]
fn external_locators_survive_native_document_roundtrip_without_embedded_data() {
    use duc::types::{ExternalFileLocator, ExternalFileLocatorKind};
    let mut state = common::synthetic_roundtrip_state();
    for file in state.external_files.as_mut().unwrap().values_mut() {
        for revision in file.revisions.values_mut() {
            revision.locator = Some(ExternalFileLocator { kind: ExternalFileLocatorKind::Relative, path: "assets/part.ifc".into(), original_path: Some("/original/part.ifc".into()) });
        }
    }
    state.external_files_data = None;
    let mut writer = DucSession::create_export_session().unwrap();
    writer.write_document_state(&state).unwrap();
    let path = finish_session_to_temp_path(writer, "locator-roundtrip");
    let reader = DucSession::open_path(&path).unwrap();
    let parsed = reader.read_document_state().unwrap();
    assert_eq!(parsed.external_files, state.external_files);
    assert!(parsed.external_files_data.is_none());
    let _ = fs::remove_file(path);
}

#[test]
fn in_place_phase_changes_keep_history_and_reject_blank_closing_reasons() {
    use duc::api::DucDocument;
    use duc::types::DucCharterPhase::{Closed, Intent, Review};
    let mut doc = DucDocument::open_memory().unwrap();
    doc.set_charter_phase(Review, None, 100).unwrap();
    assert!(doc.set_charter_phase(Closed, Some("  "), 200).is_err());
    doc.set_charter_phase(Closed, Some("  Approved  "), 201).unwrap();
    doc.set_charter_phase(Closed, None, 202).unwrap();
    doc.set_charter_phase(Intent, None, 300).unwrap();
    let charter = doc.read_document_state().unwrap().charter.unwrap();
    assert_eq!(charter.phase, Intent);
    assert_eq!(charter.phase_history.len(), 3);
    assert_eq!(charter.phase_history[1].changed_at, 201);
    assert_eq!(charter.phase_history[1].closed_reason.as_deref(), Some("Approved"));
}

/// A caller that could not load some version bodies drops those versions (ducjs skips checkpoints
/// without data) but keeps the chains and pointers that named them. The written document must
/// still open, with its graph describing only the versions it stores.
#[test]
fn dropped_versions_never_leave_dangling_chains_or_pointers() {
    let mut state = common::synthetic_roundtrip_state();
    let graph = state.version_graph.as_mut().expect("version graph");
    assert!(graph.chains.iter().any(|chain| chain.root_checkpoint_id.is_some()));
    let kept = graph.checkpoints.iter().max_by_key(|checkpoint| checkpoint.version_number).cloned();
    graph.checkpoints.retain(|checkpoint| Some(&checkpoint.base.id) == kept.as_ref().map(|kept| &kept.base.id)
        && graph.chains.iter().all(|chain| chain.root_checkpoint_id.as_ref() != Some(&checkpoint.base.id)));
    graph.deltas.clear();

    let bytes = duc::serialize::serialize_duc_to_bytes(&state).expect("serialize without dropped versions");
    let parsed = duc::parse::parse_duc_bytes(&bytes).expect("a written document must open");
    let graph = parsed.version_graph.expect("version graph");
    let stored: Vec<&str> = graph.checkpoints.iter().map(|checkpoint| checkpoint.base.id.as_str()).collect();
    for chain in &graph.chains {
        if let Some(root) = &chain.root_checkpoint_id {
            assert!(stored.contains(&root.as_str()), "chain {} keeps a root it does not store", chain.id);
        }
    }
    assert!(graph.user_checkpoint_version_id.is_empty() || stored.contains(&graph.user_checkpoint_version_id.as_str()));
    let latest = graph.checkpoints.iter().map(|checkpoint| (checkpoint.version_number, checkpoint.base.id.as_str())).max();
    assert_eq!(graph.latest_version_id, latest.map(|(_, id)| id.to_owned()).unwrap_or_default());
    assert_eq!(graph.metadata.current_version, latest.map(|(version, _)| version).unwrap_or(0));
    assert_eq!(graph.metadata.total_size, graph.checkpoints.iter().map(|checkpoint| checkpoint.size_bytes).sum::<i64>());
}
