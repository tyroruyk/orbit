import assert from "node:assert/strict";
import { test } from "node:test";

import {
  approvalTitle,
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
