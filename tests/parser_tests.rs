//! End-to-end parser tests over the fixtures in `tests/fixtures/`.

use std::path::PathBuf;

use throughline::model::EventKind;
use throughline::parsers::{ParserId, ParserRegistry, TraceSource};

fn fixture(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("fixtures")
        .join(name)
}

fn load(name: &str) -> (ParserId, throughline::model::Session) {
    let registry = ParserRegistry::new();
    let source = TraceSource::new(fixture(name));
    let id = registry.detect_id(&source).expect("format should be detected");
    let session = registry.parse(&source).expect("fixture should parse");
    (id, session)
}

#[test]
fn claude_code_fixture() {
    let (id, session) = load("claude_code.jsonl");
    assert_eq!(id, ParserId::ClaudeCode);
    assert_eq!(session.id, "claude-fixture-1");
    assert_eq!(session.title.as_deref(), Some("Add cache-aware parser"));
    assert_eq!(session.model.as_deref(), Some("claude-sonnet-4-20250514"));
    assert_eq!(session.cwd.as_deref(), Some(std::path::Path::new("/home/dev/project")));
    assert_eq!(session.usage.input, 170);
    assert_eq!(session.usage.output, 50);
    assert_eq!(session.usage.cache_read, 800);
    assert_eq!(session.usage.cache_write, 40);
    assert_eq!(session.step_count(), 6);
    assert_eq!(session.duration_ms(), Some(9_000));
    assert_eq!(session.file_changes.len(), 1);
    assert_eq!(session.file_changes[0].path, PathBuf::from("/home/dev/project/src/lib.rs"));
    assert_eq!(session.file_changes[0].additions, 1);
    assert_eq!(session.file_changes[0].deletions, 1);
}

#[test]
fn codex_fixture() {
    let (id, session) = load("codex.jsonl");
    assert_eq!(id, ParserId::Codex);
    assert_eq!(session.id, "codex-fixture-1");
    assert_eq!(session.model.as_deref(), Some("gpt-5-codex"));
    assert_eq!(session.cwd.as_deref(), Some(std::path::Path::new("/home/dev/project")));
    assert_eq!(session.usage.input, 800);
    assert_eq!(session.usage.cache_read, 1_200);
    assert_eq!(session.usage.output, 150);
    assert_eq!(session.usage.reasoning, 40);
    assert_eq!(session.step_count(), 4);
    let depths = session.depths();
    let result = session
        .events
        .iter()
        .position(|e| matches!(&e.kind, EventKind::ToolResult(r) if r.call_id == "call_1"))
        .unwrap();
    assert_eq!(depths[result], 1);
}

#[test]
fn opencode_export_fixture() {
    let (id, session) = load("opencode_export.json");
    assert_eq!(id, ParserId::OpenCode);
    assert_eq!(session.id, "ses_fixture");
    assert_eq!(session.title.as_deref(), Some("OpenCode fixture"));
    assert_eq!(session.model.as_deref(), Some("claude-sonnet-4"));
    assert_eq!(session.usage.input, 100);
    assert_eq!(session.usage.output, 40);
    assert_eq!(session.usage.cache_read, 500);
    assert_eq!(session.usage.cache_write, 10);
    assert!((session.cost_usd - 0.02).abs() < 1e-9);
    assert_eq!(session.step_count(), 5);
    assert_eq!(session.file_changes.len(), 0);
}

#[test]
fn every_fixture_is_detected_uniquely() {
    let registry = ParserRegistry::new();
    for (name, expected) in [
        ("claude_code.jsonl", ParserId::ClaudeCode),
        ("codex.jsonl", ParserId::Codex),
        ("opencode_export.json", ParserId::OpenCode),
    ] {
        let source = TraceSource::new(fixture(name));
        assert_eq!(
            registry.detect_id(&source).unwrap(),
            expected,
            "wrong parser for {name}"
        );
    }
}
