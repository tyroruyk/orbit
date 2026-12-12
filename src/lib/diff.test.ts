import assert from "node:assert/strict";
import { test } from "node:test";

import {
  approvalTitle,
  collectFileEdits,
  countDiffChanges,
  diffSummary,
  operationLabel,
} from "./diff.ts";

test("operationLabel names the two operations", () => {
  assert.equal(operationLabel("write"), "Write");
  assert.equal(operationLabel("edit"), "Edit");
});

test("countDiffChanges counts additions and removals", () => {
  const diff = " one\n-two\n+three\n";
  assert.deepEqual(countDiffChanges(diff), { added: 1, removed: 1 });
});

test("countDiffChanges ignores context lines", () => {
  const diff = " one\n two\n three\n";
  assert.deepEqual(countDiffChanges(diff), { added: 0, removed: 0 });
});

test("countDiffChanges counts an empty diff as no changes", () => {
  assert.deepEqual(countDiffChanges(""), { added: 0, removed: 0 });
});

test("diffSummary reports both directions", () => {
  assert.equal(diffSummary("-a\n+b\n+c\n"), "+2 −1");
});

test("diffSummary reports only additions", () => {
  assert.equal(diffSummary("+a\n"), "+1");
});

test("diffSummary reports only removals", () => {
  assert.equal(diffSummary("-a\n"), "−1");
});

test("diffSummary is empty when nothing changed", () => {
  assert.equal(diffSummary(" one\n two\n"), "");
});

test("approvalTitle names the operation and the path", () => {
  assert.equal(
    approvalTitle({
      path: "src/main.ts",
      operation: "edit",
      diff: "-a\n+b\n",
    }),
    "Edit src/main.ts"
  );
});

test("collectFileEdits aggregates edit_file and write_file traces by path", () => {
  const edits = collectFileEdits([
    {
      name: "read_file",
      arguments: { path: "src/ignored.ts" },
      status: "ok",
    },
    {
      name: "edit_file",
      arguments: {
        path: "src/App.tsx",
        old_string: "const a = 1;",
        new_string: "const a = 2;\nconst b = 3;",
      },
      status: "ok",
    },
    {
      name: "edit_file",
      arguments: {
        path: "src/App.tsx",
        old_string: "return null;",
        new_string: "return <div />;",
      },
      status: "ok",
    },
    {
      name: "write_file",
      arguments: {
        path: "src/new.ts",
        content: "export const x = 1;\nexport const y = 2;",
      },
      status: "running",
    },
  ]);

  assert.equal(edits.length, 2);
  assert.deepEqual(edits[0], {
    path: "src/App.tsx",
    added: 3,
    removed: 2,
    isRunning: false,
    hasError: false,
    hunks: [
      { removed: ["const a = 1;"], added: ["const a = 2;", "const b = 3;"] },
      { removed: ["return null;"], added: ["return <div />;"] },
    ],
  });
  assert.deepEqual(edits[1], {
    path: "src/new.ts",
    added: 2,
    removed: 0,
    isRunning: true,
    hasError: false,
    hunks: [
      { removed: [], added: ["export const x = 1;", "export const y = 2;"] },
    ],
  });
});

test("collectFileEdits trims unchanged context and parses write_file _undo and shell heredocs", () => {
  const edits = collectFileEdits([
    {
      name: "edit_file",
      arguments: {
        path: "src/ctx.ts",
        old_string: "line1\noldLine\nline3",
        new_string: "line1\nnewLine\nline3",
      },
      status: "completed",
    },
    {
      name: "write_file",
      arguments: {
        path: "src/existing.ts",
        content: "a\nb_new\nc",
        _undo: { existed: true, oldText: "a\nb_old\nc" },
      },
      status: "completed",
    },
    {
      name: "run_command",
      arguments: {
        command: "cat << 'EOF' > src/shell.ts\nconst ok = true;\nEOF",
      },
      status: "completed",
    },
  ]);

  assert.equal(edits.length, 3);
  assert.deepEqual(edits[0], {
    path: "src/ctx.ts",
    added: 1,
    removed: 1,
    isRunning: false,
    hasError: false,
    hunks: [{ removed: ["oldLine"], added: ["newLine"] }],
  });
  assert.deepEqual(edits[1], {
    path: "src/existing.ts",
    added: 1,
    removed: 1,
    isRunning: false,
    hasError: false,
    hunks: [{ removed: ["b_old"], added: ["b_new"], oldStart: 2, newStart: 2 }],
  });
  assert.deepEqual(edits[2], {
    path: "src/shell.ts",
    added: 1,
    removed: 0,
    isRunning: false,
    hasError: false,
    hunks: [{ removed: [], added: ["const ok = true;"] }],
  });
});
