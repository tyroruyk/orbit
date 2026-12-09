import Database from "@tauri-apps/plugin-sql";
import { invoke } from "@tauri-apps/api/core";
import { buildMatchQuery } from "./searchQuery";

type SqlStatement = {
  query: string;
  values: Array<string | number | boolean | null>;
};

/** A file as stored in the local index. */
export type IndexedFile = {
  name: string;
  path: string;
  extension: string;
  size: number;
};

export type IndexedContent = {
  path: string;
  content: string;
};

/** A search hit, ranked by SQLite's bm25 relevance score (lower is better). */
export type FileSearchHit = IndexedFile & {
  score: number;
  excerpt: string;
};

/** A folder the user chose to index, with its current file count. */
export type IndexedFolder = {
  path: string;
  fileCount: number;
};

export type KnowledgeBase = {
  id: string;
  name: string;
  fileCount: number;
};

export type KnowledgeBaseContextSource = {
  name: string;
  path: string;
  excerpt: string;
  heading?: string;
  score?: number;
  matchType?: string;
};

export type StorageStats = {
  dbPath: string;
  dbFileBytes: number;
  folderCount: number;
  fileCount: number;
  extractedTextBytes: number;
  knowledgeBaseCount: number;
  chunkCount: number;
  chunkBytes: number;
  embeddingCount: number;
  embeddingBytes: number;
  graphNodeCount: number;
  graphEdgeCount: number;
};

/** Shape returned by Rust's full `refresh_folders` result. */
export type ScanResult = {
  folders: string[];
  files: IndexedFile[];
  contents: IndexedContent[];
  skipped: string[];
  truncated: boolean;
  extraction_failures: number;
  extraction_failure_samples: string[];
  extraction_warnings: number;
  extraction_warning_samples: string[];
  content_truncated: number;
  content_limit_reached: boolean;
};

export type ScanBatch = {
  files: IndexedFile[];
  contents: IndexedContent[];
  processed_files: number;
};

/** Final counters and diagnostics returned after streamed scan batches. */
export type ScanSummary = Omit<ScanResult, "files" | "contents"> & {
  file_count: number;
};

/**
 * The Tauri SQL plugin and the transaction command share one local database in
 * the app's config directory; indexed data never leaves the machine.
 *
 * ## Concurrency model
 *
 * The plugin wraps sqlx's connection pool and exposes no transaction API; each
 * `execute()` may use a different connection. Transactional writes therefore go
 * through the Tauri `execute_index_transaction` command, which acquires one
 * SQLite connection and keeps it for the whole transaction. WAL is persistent,
 * while a busy timeout is set on that connection before writes begin.
 */
const DATABASE_URL = "sqlite:orbit.db";

/** Rows per multi-row INSERT, well under SQLite's bound-variable limit. */
const INSERT_CHUNK_SIZE = 180;
const INSERT_CONTENT_BYTE_LIMIT = 2 * 1024 * 1024;

let databasePromise: Promise<Database> | null = null;
let schemaPromise: Promise<Database> | null = null;
let migrationPromise: Promise<void> | null = null;

/**
 * Tail of the write queue. Every write chains onto this promise so writes run
 * one at a time, in call order.
 */
let writeQueue: Promise<unknown> = Promise.resolve();

/**
 * Serialises `work` behind all previously queued writes.
 *
 * Rejections are absorbed on the queue's own chain so one failed write cannot
 * poison every later one, while still propagating to the caller.
 */
async function withWriteLock<T>(work: () => Promise<T>): Promise<T> {
  const run = writeQueue.then(work, work);

  // Keep the chain alive regardless of this task's outcome.
  writeQueue = run.catch(() => undefined);

  return run;
}

/**
 * Loads the database, caching the promise so concurrent callers share a single
 * `Database.load` and therefore a single connection pool.
 */
export function getDatabase(): Promise<Database> {
  if (!databasePromise) {
    databasePromise = Database.load(DATABASE_URL).catch((error: unknown) => {
      // Never cache a rejected promise: one transient failure would otherwise
      // break every later attempt for the rest of the session.
      databasePromise = null;
      throw error;
    });
  }

  return databasePromise;
}

/**
 * Creates the schema once per session. Safe to call from anywhere; concurrent
 * callers await the same initialization.
 */
export function initializeDatabase(): Promise<Database> {
  if (!schemaPromise) {
    schemaPromise = (async () => {
      const db = await getDatabase();
      await executeTransaction(
        [
          {
            query: `
              CREATE TABLE IF NOT EXISTS folders (
                path TEXT PRIMARY KEY,
                added_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP
              )
            `,
            values: [],
          },
          {
            query: `
              CREATE TABLE IF NOT EXISTS pending_folder_scans (
                path TEXT PRIMARY KEY
              )
            `,
            values: [],
          },
          {
            query: `
              CREATE TABLE IF NOT EXISTS files (
                path TEXT PRIMARY KEY,
                name TEXT NOT NULL,
                extension TEXT NOT NULL,
                size INTEGER NOT NULL,
                content TEXT NOT NULL DEFAULT ''
              )
            `,
            values: [],
          },
          {
            query: "CREATE INDEX IF NOT EXISTS idx_files_name ON files (name)",
            values: [],
          },
          {
            query:
              "CREATE INDEX IF NOT EXISTS idx_files_extension ON files (extension)",
            values: [],
          },
          {
            query: `
              CREATE VIRTUAL TABLE IF NOT EXISTS files_fts USING fts5(
                name,
                path,
                content,
                content='files',
                content_rowid='rowid',
                tokenize="unicode61 remove_diacritics 2"
              )
            `,
            values: [],
          },
          {
            query: `
              CREATE TABLE IF NOT EXISTS index_meta (
                key TEXT PRIMARY KEY,
                value TEXT NOT NULL
              )
            `,
            values: [],
          },
          {
            query: `
              CREATE TABLE IF NOT EXISTS knowledge_bases (
                id TEXT PRIMARY KEY,
                name TEXT NOT NULL COLLATE NOCASE UNIQUE,
                created_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP
              )
            `,
            values: [],
          },
          {
            query: `
              CREATE TABLE IF NOT EXISTS knowledge_base_files (
                knowledge_base_id TEXT NOT NULL,
                file_path TEXT NOT NULL,
                PRIMARY KEY (knowledge_base_id, file_path)
              )
            `,
            values: [],
          },
          {
            query:
              "CREATE INDEX IF NOT EXISTS idx_knowledge_base_files_path ON knowledge_base_files (file_path)",
            values: [],
          },
          {
            query: `
              CREATE TABLE IF NOT EXISTS file_chunks (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                file_path TEXT NOT NULL,
                chunk_index INTEGER NOT NULL,
                heading TEXT NOT NULL DEFAULT '',
                content TEXT NOT NULL,
                char_count INTEGER NOT NULL DEFAULT 0,
                UNIQUE(file_path, chunk_index)
              )
            `,
            values: [],
          },
          {
            query:
              "CREATE INDEX IF NOT EXISTS idx_file_chunks_path ON file_chunks (file_path)",
            values: [],
          },
          {
            query: `
              CREATE VIRTUAL TABLE IF NOT EXISTS file_chunks_fts USING fts5(
                file_path,
                heading,
                content,
                content='file_chunks',
                content_rowid='id',
                tokenize="unicode61 remove_diacritics 2"
              )
            `,
            values: [],
          },
          {
            query: `
              CREATE TABLE IF NOT EXISTS file_chunk_state (
                file_path TEXT PRIMARY KEY,
                content_hash TEXT NOT NULL
              )
            `,
            values: [],
          },
          {
            query: `
              CREATE TABLE IF NOT EXISTS chunk_embeddings (
                chunk_id INTEGER NOT NULL,
                model TEXT NOT NULL,
                dims INTEGER NOT NULL,
                vector BLOB NOT NULL,
                PRIMARY KEY (chunk_id, model)
              )
            `,
            values: [],
          },
          {
            query:
              "CREATE INDEX IF NOT EXISTS idx_chunk_embeddings_model ON chunk_embeddings (model)",
            values: [],
          },
          {
            query: `
              CREATE TABLE IF NOT EXISTS agent_sessions (
                id TEXT PRIMARY KEY,
                title TEXT NOT NULL DEFAULT 'New session',
                workspace TEXT NOT NULL,
                model TEXT NOT NULL DEFAULT '',
                created_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP,
                updated_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP
              )
            `,
            values: [],
          },
          {
            query: `
              CREATE TABLE IF NOT EXISTS agent_messages (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                session_id TEXT NOT NULL,
                role TEXT NOT NULL,
                content TEXT NOT NULL DEFAULT '',
                tool_calls TEXT NOT NULL DEFAULT '',
                created_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP
              )
            `,
            values: [],
          },
          {
            query:
              "CREATE INDEX IF NOT EXISTS idx_agent_messages_session ON agent_messages (session_id, id)",
            values: [],
          },
          {
            query: `
              CREATE TABLE IF NOT EXISTS agent_project_memory (
                workspace TEXT PRIMARY KEY,
                content TEXT NOT NULL DEFAULT '',
                updated_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP
              )
            `,
            values: [],
          },
          {
            query: `
              CREATE TABLE IF NOT EXISTS agent_permissions (
                workspace TEXT PRIMARY KEY,
                allow TEXT NOT NULL DEFAULT '',
                ask TEXT NOT NULL DEFAULT '',
                deny TEXT NOT NULL DEFAULT '',
                updated_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP
              )
            `,
            values: [],
          },
          {
            query: `
              CREATE TABLE IF NOT EXISTS agent_external_provider (
                id INTEGER PRIMARY KEY CHECK (id = 1),
                base_url TEXT NOT NULL DEFAULT '',
                api_key TEXT NOT NULL DEFAULT '',
                model TEXT NOT NULL DEFAULT '',
                updated_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP
              )
            `,
            values: [],
          },
        ],
        true
      );

      return db;
    })().catch((error: unknown) => {
      schemaPromise = null;
      throw error;
    });
  }

  return schemaPromise;
}

/** Bump when the search index needs rebuilding for existing databases. */
const SCHEMA_VERSION = "3";

/**
 * Brings an existing database up to date with the current schema.
 *
 * The schema version tracks both the extracted-content column and FTS5 shape.
 * Existing installs are upgraded and rebuilt once so their saved metadata stays
 * searchable and newly scanned documents can add content to the index.
 */
export function migrateIndex(): Promise<void> {
  if (!migrationPromise) {
    migrationPromise = migrateIndexOnce().catch((error: unknown) => {
      migrationPromise = null;
      throw error;
    });
  }

  return migrationPromise;
}

async function migrateIndexOnce(): Promise<void> {
  const db = await initializeDatabase();

  const rows = await db.select<{ value: string }[]>(
    "SELECT value FROM index_meta WHERE key = 'schema_version'"
  );

  if (rows[0]?.value === SCHEMA_VERSION) {
    return;
  }

  const columns = await db.select<{ name: string }[]>("PRAGMA table_info(files)");
  const statements: SqlStatement[] = [];
  if (!columns.some((column) => column.name === "content")) {
    statements.push({
      query: "ALTER TABLE files ADD COLUMN content TEXT NOT NULL DEFAULT ''",
      values: [],
    });
  }

  statements.push(
    { query: "DROP TABLE IF EXISTS files_fts", values: [] },
    {
      query: `
        CREATE VIRTUAL TABLE files_fts USING fts5(
          name,
          path,
          content,
          content='files',
          content_rowid='rowid',
          tokenize="unicode61 remove_diacritics 2"
        )
      `,
      values: [],
    },
    { query: "INSERT INTO files_fts (files_fts) VALUES ('rebuild')", values: [] },
    {
      query: `
        CREATE TABLE IF NOT EXISTS file_chunks (
          id INTEGER PRIMARY KEY AUTOINCREMENT,
          file_path TEXT NOT NULL,
          chunk_index INTEGER NOT NULL,
          heading TEXT NOT NULL DEFAULT '',
          content TEXT NOT NULL,
          char_count INTEGER NOT NULL DEFAULT 0,
          UNIQUE(file_path, chunk_index)
        )
      `,
      values: [],
    },
    {
      query: "CREATE INDEX IF NOT EXISTS idx_file_chunks_path ON file_chunks (file_path)",
      values: [],
    },
    {
      query: `
        CREATE VIRTUAL TABLE IF NOT EXISTS file_chunks_fts USING fts5(
          file_path,
          heading,
          content,
          content='file_chunks',
          content_rowid='id',
          tokenize="unicode61 remove_diacritics 2"
        )
      `,
      values: [],
    },
    {
      query: `
        CREATE TABLE IF NOT EXISTS file_chunk_state (
          file_path TEXT PRIMARY KEY,
          content_hash TEXT NOT NULL
        )
      `,
      values: [],
    },
    {
      query: `
        CREATE TABLE IF NOT EXISTS chunk_embeddings (
          chunk_id INTEGER NOT NULL,
          model TEXT NOT NULL,
          dims INTEGER NOT NULL,
          vector BLOB NOT NULL,
          PRIMARY KEY (chunk_id, model)
        )
      `,
      values: [],
    },
    {
      query: "CREATE INDEX IF NOT EXISTS idx_chunk_embeddings_model ON chunk_embeddings (model)",
      values: [],
    },
    {
      query: `INSERT INTO index_meta (key, value) VALUES ('schema_version', $1)
              ON CONFLICT(key) DO UPDATE SET value = excluded.value`,
      values: [SCHEMA_VERSION],
    }
  );
  await runWrite(statements);
}

/*
 * Internal write helpers.
 *
 * These produce statements for `runWrite`; callers combine their results when
 * multiple index tables must change atomically.
 */

function writeFolders(folders: string[]): SqlStatement[] {
  const statements: SqlStatement[] = [
    { query: "DELETE FROM folders", values: [] },
    ...writeFolderInserts(folders),
  ];

  statements.push({
    query:
      "DELETE FROM pending_folder_scans WHERE path NOT IN (SELECT path FROM folders)",
    values: [],
  });
  return statements;
}

function writeFolderInserts(folders: string[]): SqlStatement[] {
  const statements: SqlStatement[] = [];

  for (let start = 0; start < folders.length; start += INSERT_CHUNK_SIZE) {
    const chunk = folders.slice(start, start + INSERT_CHUNK_SIZE);
    const placeholders = chunk
      .map((_, index) => `($${index + 1})`)
      .join(", ");
    statements.push({
      query: `INSERT OR IGNORE INTO folders (path) VALUES ${placeholders}`,
      values: chunk,
    });
  }

  return statements;
}

function writePendingFolderScans(folders: string[]): SqlStatement[] {
  const statements: SqlStatement[] = [];

  for (let start = 0; start < folders.length; start += INSERT_CHUNK_SIZE) {
    const chunk = folders.slice(start, start + INSERT_CHUNK_SIZE);
    const placeholders = chunk
      .map((_, index) => `($${index + 1})`)
      .join(", ");
    statements.push({
      query: `INSERT OR IGNORE INTO pending_folder_scans (path) VALUES ${placeholders}`,
      values: chunk,
    });
  }

  return statements;
}

function writeFileInserts(
  files: IndexedFile[],
  contents: IndexedContent[] = [],
  rebuildSearchIndex = true
): SqlStatement[] {
  const statements: SqlStatement[] = [];

  const contentByPath = new Map(
    contents.map(({ path, content }) => [path, content] as const)
  );
  const contentByteLength = new Map(
    contents.map(({ path, content }) => [
      path,
      new TextEncoder().encode(content).byteLength,
    ] as const)
  );

  for (let start = 0; start < files.length;) {
    let end = start;
    let chunkContentBytes = 0;

    while (end < files.length && end - start < INSERT_CHUNK_SIZE) {
      const nextBytes = contentByteLength.get(files[end].path) ?? 0;
      if (end > start && chunkContentBytes + nextBytes > INSERT_CONTENT_BYTE_LIMIT) {
        break;
      }
      chunkContentBytes += nextBytes;
      end += 1;
    }

    const chunk = files.slice(start, end);
    const placeholders = chunk
      .map((_, row) => {
        const base = row * 5;
        return `($${base + 1}, $${base + 2}, $${base + 3}, $${base + 4}, $${base + 5})`;
      })
      .join(", ");

    const values = chunk.flatMap((file) => [
      file.path,
      file.name,
      file.extension,
      file.size,
      contentByPath.get(file.path) ?? "",
    ]);

    statements.push({
      query: `INSERT OR REPLACE INTO files (path, name, extension, size, content)
              VALUES ${placeholders}`,
      values,
    });

    start = end;
  }

  if (rebuildSearchIndex) {
    statements.push({
      query: "INSERT INTO files_fts (files_fts) VALUES ('rebuild')",
      values: [],
    });
  }
  return statements;
}

function writeFiles(
  files: IndexedFile[],
  contents: IndexedContent[] = []
): SqlStatement[] {
  const statements: SqlStatement[] = [
    { query: "DELETE FROM files", values: [] },
    ...writeFileInserts(files, contents),
  ];
  statements.push({
    query:
      "DELETE FROM knowledge_base_files WHERE file_path NOT IN (SELECT path FROM files)",
    values: [],
  });
  statements.push({
    query:
      "DELETE FROM file_chunks WHERE file_path NOT IN (SELECT path FROM files)",
    values: [],
  });
  statements.push({
    query:
      "DELETE FROM file_chunk_state WHERE file_path NOT IN (SELECT path FROM files)",
    values: [],
  });
  statements.push({
    query:
      "DELETE FROM chunk_embeddings WHERE chunk_id NOT IN (SELECT id FROM file_chunks)",
    values: [],
  });
  statements.push({
    query: "INSERT INTO file_chunks_fts (file_chunks_fts) VALUES ('rebuild')",
    values: [],
  });
  return statements;
}

/**
 * Executes every statement on one acquired SQLite connection inside a transaction.
 */
async function runWrite(
  statements: SqlStatement[]
): Promise<void> {
  await initializeDatabase();
  await executeTransaction(statements);
}

async function executeTransaction(
  statements: SqlStatement[],
  configureWal = false
): Promise<void> {
  await withWriteLock(() =>
    invoke("execute_index_transaction", { statements, configureWal })
  );
}

/* Public API */

/** Saved folder paths, in the order they were added. */
export async function getSavedFolders(): Promise<string[]> {
  const db = await initializeDatabase();

  const rows = await db.select<{ path: string }[]>(
    "SELECT path FROM folders ORDER BY added_at, rowid"
  );

  return rows.map((row) => row.path);
}

/** Indexed folders with their current file counts, in insertion order. */
export async function getIndexedFolders(): Promise<IndexedFolder[]> {
  const db = await initializeDatabase();

  // Match on the `<folder>/` prefix so `/docs` does not also count `/docs-archive`.
  const rows = await db.select<{ path: string; file_count: number }[]>(
    `SELECT f.path AS path, COUNT(fi.path) AS file_count
       FROM folders f
       LEFT JOIN files fi
         ON fi.path = f.path
         OR fi.path LIKE f.path || '/%'
      GROUP BY f.path
      ORDER BY f.added_at, f.rowid`
  );

  return rows.map((row) => ({
    path: row.path,
    fileCount: Number(row.file_count ?? 0),
  }));
}

/** Every indexed file, sorted by name. */
export async function getSavedFiles(): Promise<IndexedFile[]> {
  const db = await initializeDatabase();

  return db.select<IndexedFile[]>(
    "SELECT name, path, extension, size FROM files ORDER BY name"
  );
}

/**
 * Atomically replaces the entire local index.
 *
 * Folders and files are written in a single transaction on purpose: writing them
 * separately could leave the folder list listing folders whose files are missing
 * if the second write failed or the app were closed in between.
 */
export async function replaceIndex(
  folders: string[],
  files: IndexedFile[],
  contents: IndexedContent[] = []
): Promise<void> {
  await runWrite([
    ...writeFolders(folders),
    ...writeFiles(files, contents),
  ]);
}

/** Replaces only the folder list, keeping the file index. */
export async function saveFolders(folders: string[]): Promise<void> {
  await runWrite(writeFolders(folders));
}

/** Registers roots as pending until their Knowledge Base content scan completes. */
export async function registerFolders(
  folders: string[],
  pendingFolders: string[]
): Promise<void> {
  await runWrite([
    ...writeFolders(folders),
    ...writePendingFolderScans(pendingFolders),
  ]);
}

/** Folder roots awaiting text extraction from a Knowledge Base scan. */
export async function getPendingFolderScans(): Promise<string[]> {
  const db = await initializeDatabase();
  const rows = await db.select<{ path: string }[]>(
    "SELECT path FROM pending_folder_scans ORDER BY rowid"
  );
  return rows.map((row) => row.path);
}

/** Adds one bounded scan batch to the shared index. */
export async function appendScannedFileBatch(
  files: IndexedFile[],
  contents: IndexedContent[] = []
): Promise<void> {
  const statements = writeFileInserts(files, contents, false);
  if (statements.length > 0) await runWrite(statements);
}

/** Marks completed scan roots as indexed so watchers can refresh them. */
export async function completeScannedFolderScan(
  folders: string[]
): Promise<void> {
  const statements = writeFolderInserts(folders);
  for (const folder of folders) {
    statements.push({
      query: "DELETE FROM pending_folder_scans WHERE path = $1",
      values: [folder],
    });
  }
  statements.push({
    query: "INSERT INTO files_fts (files_fts) VALUES ('rebuild')",
    values: [],
  });
  if (statements.length > 0) await runWrite(statements);
}

/** Persists folder roots and searchable metadata without clearing scan-pending state. */
export async function completeFolderMetadataScan(
  folders: string[]
): Promise<void> {
  const statements = writeFolderInserts(folders);
  statements.push({
    query: "INSERT INTO files_fts (files_fts) VALUES ('rebuild')",
    values: [],
  });
  await runWrite(statements);
}

/** Rebuilds full-text search after one or more streamed file batches. */
export async function rebuildFileSearchIndex(): Promise<void> {
  await runWrite([
    {
      query: "INSERT INTO files_fts (files_fts) VALUES ('rebuild')",
      values: [],
    },
  ]);
}

/** Replaces only the file index, keeping the folder list. */
export async function saveFiles(
  files: IndexedFile[],
  contents: IndexedContent[] = []
): Promise<void> {
  await runWrite(writeFiles(files, contents));
}

/** Removes a folder and every file inside it from the local index. */
export async function removeFolder(folderPath: string): Promise<void> {
  await runWrite([
    {
      query: "DELETE FROM files WHERE path = $1 OR path LIKE $2",
      values: [
        folderPath,
        `${folderPath}/%`,
      ],
    },
    { query: "DELETE FROM folders WHERE path = $1", values: [folderPath] },
    {
      query: "DELETE FROM pending_folder_scans WHERE path = $1",
      values: [folderPath],
    },
    {
      query:
        "DELETE FROM knowledge_base_files WHERE file_path NOT IN (SELECT path FROM files)",
      values: [],
    },
    {
      query:
        "DELETE FROM file_chunks WHERE file_path NOT IN (SELECT path FROM files)",
      values: [],
    },
    {
      query:
        "DELETE FROM file_chunk_state WHERE file_path NOT IN (SELECT path FROM files)",
      values: [],
    },
    {
      query:
        "DELETE FROM chunk_embeddings WHERE chunk_id NOT IN (SELECT id FROM file_chunks)",
      values: [],
    },
    { query: "INSERT INTO files_fts (files_fts) VALUES ('rebuild')", values: [] },
    { query: "INSERT INTO file_chunks_fts (file_chunks_fts) VALUES ('rebuild')", values: [] },
  ]);
}

/** Wipes the entire local index, leaving the database file in place. */
export async function clearIndex(): Promise<void> {
  await runWrite([
    { query: "DELETE FROM files", values: [] },
    { query: "DELETE FROM knowledge_base_files", values: [] },
    { query: "DELETE FROM chunk_embeddings", values: [] },
    { query: "DELETE FROM file_chunk_state", values: [] },
    { query: "DELETE FROM file_chunks", values: [] },
    { query: "DELETE FROM kg_edges", values: [] },
    { query: "DELETE FROM kg_nodes", values: [] },
    { query: "DELETE FROM kg_scope_state", values: [] },
    { query: "DELETE FROM pending_folder_scans", values: [] },
    { query: "DELETE FROM folders", values: [] },
    { query: "INSERT INTO files_fts (files_fts) VALUES ('rebuild')", values: [] },
    { query: "INSERT INTO file_chunks_fts (file_chunks_fts) VALUES ('rebuild')", values: [] },
  ]);
}

/** Wipes the entire local index and knowledge bases, then compacts the database. */
export async function resetAllLocalData(): Promise<StorageStats> {
  await runWrite([
    { query: "DELETE FROM files", values: [] },
    { query: "DELETE FROM knowledge_base_files", values: [] },
    { query: "DELETE FROM knowledge_bases", values: [] },
    { query: "DELETE FROM chunk_embeddings", values: [] },
    { query: "DELETE FROM file_chunk_state", values: [] },
    { query: "DELETE FROM file_chunks", values: [] },
    { query: "DELETE FROM kg_edges", values: [] },
    { query: "DELETE FROM kg_nodes", values: [] },
    { query: "DELETE FROM kg_scope_state", values: [] },
    { query: "DELETE FROM pending_folder_scans", values: [] },
    { query: "DELETE FROM folders", values: [] },
    { query: "INSERT INTO files_fts (files_fts) VALUES ('rebuild')", values: [] },
    { query: "INSERT INTO file_chunks_fts (file_chunks_fts) VALUES ('rebuild')", values: [] },
  ]);
  return compactStorage();
}

export async function clearGraphCache(): Promise<void> {
  await runWrite([
    { query: "DELETE FROM kg_edges", values: [] },
    { query: "DELETE FROM kg_nodes", values: [] },
    { query: "DELETE FROM kg_scope_state", values: [] },
  ]);
}

export async function clearEmbeddingCache(): Promise<void> {
  await runWrite([{ query: "DELETE FROM chunk_embeddings", values: [] }]);
}

export async function clearChunkCache(): Promise<void> {
  await runWrite([
    { query: "DELETE FROM chunk_embeddings", values: [] },
    { query: "DELETE FROM file_chunk_state", values: [] },
    { query: "DELETE FROM file_chunks", values: [] },
    { query: "INSERT INTO file_chunks_fts (file_chunks_fts) VALUES ('rebuild')", values: [] },
  ]);
}

export async function getStorageStats(): Promise<StorageStats> {
  await migrateIndex();
  return invoke<StorageStats>("get_storage_stats");
}

export async function compactStorage(): Promise<StorageStats> {
  await initializeDatabase();
  return withWriteLock(() => invoke<StorageStats>("compact_storage"));
}

export async function getKnowledgeBases(): Promise<KnowledgeBase[]> {
  const db = await initializeDatabase();
  const rows = await db.select<
    Array<{ id: string; name: string; file_count: number }>
  >(
    `SELECT kb.id, kb.name, COUNT(kbf.file_path) AS file_count
       FROM knowledge_bases kb
       LEFT JOIN knowledge_base_files kbf
         ON kbf.knowledge_base_id = kb.id
       GROUP BY kb.id
       ORDER BY kb.created_at, kb.name`
  );

  return rows.map((row) => ({
    id: row.id,
    name: row.name,
    fileCount: Number(row.file_count ?? 0),
  }));
}

export async function getKnowledgeBaseFiles(
  knowledgeBaseId: string
): Promise<IndexedFile[]> {
  const db = await initializeDatabase();
  return db.select<IndexedFile[]>(
    `SELECT f.name, f.path, f.extension, f.size
       FROM knowledge_base_files kbf
       JOIN files f ON f.path = kbf.file_path
      WHERE kbf.knowledge_base_id = $1
      ORDER BY f.name`,
    [knowledgeBaseId]
  );
}

export async function getKnowledgeBaseIdsForFile(
  filePath: string
): Promise<string[]> {
  const db = await initializeDatabase();
  const rows = await db.select<Array<{ knowledge_base_id: string }>>(
    "SELECT knowledge_base_id FROM knowledge_base_files WHERE file_path = $1",
    [filePath]
  );
  return rows.map((row) => row.knowledge_base_id);
}

/** Returns all file paths currently included in any knowledge base. */
export async function getAllKnowledgeBaseFilePaths(): Promise<string[]> {
  const db = await initializeDatabase();
  const rows = await db.select<Array<{ file_path: string }>>(
    "SELECT DISTINCT file_path FROM knowledge_base_files"
  );
  return rows.map((row) => row.file_path);
}

export async function searchKnowledgeBaseContext(
  knowledgeBaseId: string,
  raw: string,
  limit = 5
): Promise<KnowledgeBaseContextSource[]> {
  const match = buildMatchQuery(raw);
  if (!match) return [];

  const db = await initializeDatabase();
  return db.select<KnowledgeBaseContextSource[]>(
    `SELECT f.name AS name,
            f.path AS path,
            snippet(files_fts, 2, '[', ']', ' … ', 80) AS excerpt
       FROM files_fts
       JOIN files f ON f.rowid = files_fts.rowid
       JOIN knowledge_base_files kbf ON kbf.file_path = f.path
      WHERE files_fts MATCH $1
        AND kbf.knowledge_base_id = $2
        AND f.content != ''
      ORDER BY bm25(files_fts, 5.0, 1.0, 0.5)
      LIMIT $3`,
    [match, knowledgeBaseId, Math.max(1, Math.min(limit, 8))]
  );
}

export async function getKnowledgeBaseOverviewContext(
  knowledgeBaseId: string,
  limit = 6
): Promise<KnowledgeBaseContextSource[]> {
  const db = await initializeDatabase();
  return db.select<KnowledgeBaseContextSource[]>(
    `WITH ranked_sources AS (
       SELECT f.name AS name,
              f.path AS path,
              substr(f.content, 1, 3000) AS excerpt,
              ROW_NUMBER() OVER (ORDER BY f.name COLLATE NOCASE, f.path) AS ordinal,
              COUNT(*) OVER () AS source_count
         FROM knowledge_base_files kbf
         JOIN files f ON f.path = kbf.file_path
        WHERE kbf.knowledge_base_id = $1
          AND f.content != ''
     ),
     bucketed_sources AS (
       SELECT *,
              CAST(((ordinal - 1) * $2) / source_count AS INTEGER) AS bucket
         FROM ranked_sources
     ),
     sampled_sources AS (
       SELECT *,
              ROW_NUMBER() OVER (PARTITION BY bucket ORDER BY ordinal) AS bucket_order
         FROM bucketed_sources
     )
     SELECT name, path, excerpt
       FROM sampled_sources
      WHERE bucket_order = 1
      ORDER BY ordinal
      LIMIT $2`,
    [knowledgeBaseId, Math.max(1, Math.min(limit, 6))]
  );
}

export async function createKnowledgeBase(name: string): Promise<string> {
  const normalizedName = name.trim();
  if (!normalizedName || normalizedName.length > 100) {
    throw new Error("Knowledge base names must be between 1 and 100 characters.");
  }

  const id = crypto.randomUUID();
  await runWrite([
    {
      query: "INSERT INTO knowledge_bases (id, name) VALUES ($1, $2)",
      values: [id, normalizedName],
    },
  ]);
  return id;
}

export async function addKnowledgeBaseFiles(
  knowledgeBaseId: string,
  filePaths: string[]
): Promise<void> {
  if (filePaths.length === 0) {
    return;
  }

  const statements: SqlStatement[] = [];
  for (let start = 0; start < filePaths.length; start += INSERT_CHUNK_SIZE) {
    const chunk = filePaths.slice(start, start + INSERT_CHUNK_SIZE);
    const placeholders = chunk
      .map((_, index) => {
        const base = index * 2;
        return `($${base + 1}, $${base + 2})`;
      })
      .join(", ");
    statements.push({
      query: `INSERT OR IGNORE INTO knowledge_base_files (knowledge_base_id, file_path) VALUES ${placeholders}`,
      values: chunk.flatMap((path) => [knowledgeBaseId, path]),
    });
  }

  await runWrite(statements);
}

export async function removeKnowledgeBaseFile(
  knowledgeBaseId: string,
  filePath: string
): Promise<void> {
  await runWrite([
    {
      query:
        "DELETE FROM knowledge_base_files WHERE knowledge_base_id = $1 AND file_path = $2",
      values: [knowledgeBaseId, filePath],
    },
  ]);
}

export async function deleteKnowledgeBase(
  knowledgeBaseId: string
): Promise<void> {
  await runWrite([
    {
      query: "DELETE FROM knowledge_base_files WHERE knowledge_base_id = $1",
      values: [knowledgeBaseId],
    },
    {
      query: "DELETE FROM knowledge_bases WHERE id = $1",
      values: [knowledgeBaseId],
    },
  ]);
}

/**
 * Full-text search over indexed filenames, paths, and extracted document text.
 *
 * Returns an empty result for input with no searchable terms. `total` is the
 * number of matches before `limit` is applied, so the UI can report an accurate
 * count while rendering a bounded list.
 */
export async function searchFiles(
  raw: string,
  limit = 200
): Promise<{ hits: FileSearchHit[]; total: number }> {
  const match = buildMatchQuery(raw);

  if (!match) {
    return { hits: [], total: 0 };
  }

  const db = await initializeDatabase();

  // The hits and the total must describe the same snapshot, so these run
  // sequentially rather than in parallel. Two concurrent statements can be
  // served by different pooled connections and observe different states if a
  // write commits in between.
  const hits = await db.select<FileSearchHit[]>(
    `SELECT f.name      AS name,
            f.path      AS path,
            f.extension AS extension,
            f.size      AS size,
            bm25(files_fts, 5.0, 1.0, 0.5) AS score,
            snippet(files_fts, 2, '[', ']', ' … ', 18) AS excerpt
       FROM files_fts
       JOIN files f ON f.rowid = files_fts.rowid
      WHERE files_fts MATCH $1
      ORDER BY bm25(files_fts, 5.0, 1.0, 0.5)
      LIMIT $2`,
    [match, limit]
  );

  // Skip the count when the result set is not truncated.
  if (hits.length < limit) {
    return { hits, total: hits.length };
  }

  const totals = await db.select<{ total: number }[]>(
    `SELECT COUNT(*) AS total FROM files_fts WHERE files_fts MATCH $1`,
    [match]
  );

  return { hits, total: Number(totals[0]?.total ?? hits.length) };
}

/**
 * Rebuilds the full-text index on demand.
 *
 * Used once on startup to recover from index drift: earlier builds wrote to
 * `files` without maintaining `files_fts`, so existing installs would otherwise
 * have an empty or stale search index.
 */
export async function rebuildSearchIndex(): Promise<void> {
  await runWrite([
    { query: "INSERT INTO files_fts (files_fts) VALUES ('rebuild')", values: [] },
  ]);
}
