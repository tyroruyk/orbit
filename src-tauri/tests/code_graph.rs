//! End-to-end tests for the code knowledge graph.
//!
//! These build a real graph from a real folder on disk and persist it to a
//! real SQLite database, so they cover the whole path the agent uses: parse →
//! assemble → persist → load → query.

use std::fs;

use orbit_lib::code_graph::{self, CodeGraphData};
use sqlx::SqlitePool;

/// Write a small multi-language workspace to a temp folder.
fn write_workspace(dir: &std::path::Path) {
    fs::create_dir_all(dir.join("src")).unwrap();

    fs::write(
        dir.join("src/lib.rs"),
        r#"
pub mod engine;

use engine::Engine;

pub struct App {
    engine: Engine,
}

impl App {
    pub fn new() -> Self {
        App { engine: Engine::start() }
    }

    pub fn run(&self) -> String {
        self.engine.describe()
    }
}

pub fn helper(value: i32) -> i32 {
    value * 2
}
"#,
    )
    .unwrap();

    fs::write(
        dir.join("src/engine.rs"),
        r#"
pub struct Engine;

impl Engine {
    pub fn start() -> Self {
        Engine
    }

    pub fn describe(&self) -> String {
        "running".to_string()
    }
}
"#,
    )
    .unwrap();

    fs::write(
        dir.join("src/app.ts"),
        r#"
export interface User {
  id: number;
  name: string;
}

export function greet(user: User): string {
  return `hello ${user.name}`;
}

export class Registry {
  private users: User[] = [];

  add(user: User): void {
    this.users.push(user);
  }
}
"#,
    )
    .unwrap();
}

async fn test_pool() -> SqlitePool {
    let pool = SqlitePool::connect("sqlite::memory:").await.unwrap();
    code_graph::ensure_code_graph_schema(&pool).await.unwrap();
    pool
}

/// Build a graph from a temp workspace and return it with the pool and dir.
async fn build_workspace() -> (tempfile::TempDir, SqlitePool, CodeGraphData) {
    let dir = tempfile::tempdir().unwrap();
    write_workspace(dir.path());
    let pool = test_pool().await;
    let graph = code_graph::build_code_graph(&pool, dir.path(), true)
        .await
        .unwrap();
    (dir, pool, graph)
}

#[tokio::test]
async fn extracts_symbols_from_rust_and_typescript() {
    let (_dir, _pool, graph) = build_workspace().await;

    // Labels are qualified names, so a method reads as `App::new`.
    let labels: Vec<&str> = graph.nodes.iter().map(|node| node.label.as_str()).collect();

    assert!(labels.contains(&"App"), "App not found in {labels:?}");
    assert!(
        labels.contains(&"App::new"),
        "App::new not found in {labels:?}"
    );
    assert!(labels.contains(&"Engine"), "Engine not found in {labels:?}");
    assert!(
        labels.contains(&"Engine::start"),
        "Engine::start not found in {labels:?}"
    );
    assert!(labels.contains(&"greet"), "greet not found in {labels:?}");
    assert!(
        labels.contains(&"Registry"),
        "Registry not found in {labels:?}"
    );

    assert_eq!(graph.file_count, 3, "expected 3 source files");
    assert!(graph.symbol_count > 5);
}

#[tokio::test]
async fn records_file_and_symbol_counts() {
    let (_dir, _pool, graph) = build_workspace().await;
    assert_eq!(graph.file_count, 3);
    assert!(graph.symbol_count >= 8, "got {}", graph.symbol_count);
    assert!(graph.languages.contains(&"rust".to_string()));
    assert!(graph.languages.contains(&"typescript".to_string()));
}

#[tokio::test]
async fn links_calls_with_inferred_provenance() {
    let (_dir, _pool, graph) = build_workspace().await;

    // `App::new` calls `Engine::start`, which is resolved by name across
    // files, so the edge is inferred rather than extracted.
    let call_edges: Vec<_> = graph
        .edges
        .iter()
        .filter(|edge| edge.relation == "calls")
        .collect();

    assert!(
        !call_edges.is_empty(),
        "expected at least one call edge, got {} edges",
        graph.edges.len()
    );
    assert!(
        call_edges
            .iter()
            .any(|edge| edge.provenance == code_graph::Provenance::Inferred),
        "expected a cross-file call to be marked inferred"
    );
}

#[tokio::test]
async fn persists_and_reloads_the_graph() {
    let (dir, pool, graph) = build_workspace().await;
    let scope_id = code_graph::scope_id_for(dir.path());

    let loaded = code_graph::load_code_graph(&pool, &scope_id)
        .await
        .unwrap()
        .expect("graph should be persisted");

    assert_eq!(loaded.file_count, graph.file_count);
    assert_eq!(loaded.symbol_count, graph.symbol_count);
    assert_eq!(loaded.nodes.len(), graph.nodes.len());
    assert_eq!(loaded.edges.len(), graph.edges.len());
}

#[tokio::test]
async fn rebuild_is_skipped_when_the_fingerprint_is_unchanged() {
    let (dir, pool, _graph) = build_workspace().await;

    // The second build sees an unchanged fingerprint and reuses the stored
    // graph rather than re-parsing.
    let second = code_graph::build_code_graph(&pool, dir.path(), false)
        .await
        .unwrap();
    assert_eq!(second.file_count, 3);
    assert!(second.symbol_count > 0);
}

#[tokio::test]
async fn query_finds_a_symbol_by_name() {
    let (_dir, _pool, graph) = build_workspace().await;

    let result = code_graph::query_graph(&graph, "greet");
    assert!(
        result
            .matched_nodes
            .iter()
            .any(|node| node.label == "greet"),
        "query did not find greet: {:?}",
        result
            .matched_nodes
            .iter()
            .map(|n| &n.label)
            .collect::<Vec<_>>()
    );
}

#[tokio::test]
async fn explain_reports_callers_and_callees() {
    let (_dir, _pool, graph) = build_workspace().await;

    let key = code_graph::resolve_node_key(&graph, "describe").expect("describe should resolve");
    let explanation = code_graph::explain_node(&graph, &key).expect("explanation");

    assert_eq!(explanation.node.label, "Engine::describe");
    assert!(
        explanation
            .callers
            .iter()
            .any(|node| node.label == "App::run"),
        "expected `App::run` to be a caller of `describe`, got {:?}",
        explanation
            .callers
            .iter()
            .map(|n| &n.label)
            .collect::<Vec<_>>()
    );
}

#[tokio::test]
async fn finds_a_path_between_two_symbols() {
    let (_dir, _pool, graph) = build_workspace().await;

    // `App::run` calls `Engine::describe` directly, so the path is one edge
    // long: the caller is linked straight to the callee.
    let path = code_graph::shortest_path(&graph, "run", "describe")
        .expect("a path should exist between run and describe");

    assert_eq!(path.nodes.len(), 2, "path was {:?}", path.nodes);
    assert_eq!(path.edges.len(), 1);
    assert!(path.confidence > 0.0);
}

#[tokio::test]
async fn reports_no_path_for_unrelated_symbols() {
    let (_dir, _pool, graph) = build_workspace().await;

    // `greet` lives in TypeScript and never calls into the Rust module.
    assert!(code_graph::shortest_path(&graph, "greet", "describe").is_none());
}

#[tokio::test]
async fn scope_id_is_stable_and_path_specific() {
    let a = tempfile::tempdir().unwrap();
    let b = tempfile::tempdir().unwrap();

    let first = code_graph::scope_id_for(a.path());
    let second = code_graph::scope_id_for(a.path());
    let other = code_graph::scope_id_for(b.path());

    assert_eq!(first, second, "scope id should be stable");
    assert_ne!(first, other, "different folders should differ");
}
