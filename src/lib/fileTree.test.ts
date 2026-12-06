import assert from "node:assert/strict";
import test from "node:test";

import { buildFolderTree } from "./fileTree.ts";
import type { IndexedFile, IndexedFolder } from "./database.ts";

const folders: IndexedFolder[] = [
  { path: "/docs", fileCount: 3 },
  { path: "/docs/projects", fileCount: 1 },
  { path: "/docs-archive", fileCount: 1 },
];

const files: IndexedFile[] = [
  { name: "root.txt", path: "/docs/root.txt", extension: "txt", size: 1 },
  { name: "notes.md", path: "/docs/work/notes.md", extension: "md", size: 2 },
  {
    name: "plan.pdf",
    path: "/docs/projects/plan.pdf",
    extension: "pdf",
    size: 3,
  },
  {
    name: "old.txt",
    path: "/docs-archive/old.txt",
    extension: "txt",
    size: 4,
  },
];

test("builds nested folders and assigns overlapping roots to the deepest root", () => {
  const tree = buildFolderTree(folders, files);

  assert.deepEqual(
    tree.map((folder) => [folder.name, folder.fileCount]),
    [["/docs", 2], ["/docs/projects", 1], ["/docs-archive", 1]]
  );
  assert.deepEqual(tree[0].files.map((file) => file.name), ["root.txt"]);
  assert.equal(tree[0].directories[0].name, "work");
  assert.deepEqual(
    tree[0].directories[0].files.map((file) => file.name),
    ["notes.md"]
  );
  assert.deepEqual(
    tree[1].files.map((file) => file.name),
    ["plan.pdf"]
  );
});

test("matches path boundaries and normalizes Windows separators", () => {
  const tree = buildFolderTree(
    [{ path: "C:\\docs\\", fileCount: 1 }],
    [{ name: "readme.md", path: "C:\\docs\\readme.md", extension: "md", size: 1 }]
  );

  assert.deepEqual(tree[0].files.map((file) => file.name), ["readme.md"]);
});
