import assert from "node:assert/strict";
import { test } from "node:test";

import {
  deriveMemoryTitle,
  isMemoryEditable,
  memoryEditorValue,
  memoryLineCount,
  memoryStatusLabel,
  type ProjectMemory,
} from "./agentMemory.ts";

function memory(overrides: Partial<ProjectMemory> = {}): ProjectMemory {
  return {
    content: "",
    source: "none",
    path: null,
    editable: true,
    ...overrides,
  };
}

test("memoryLineCount counts every line including blanks", () => {
  assert.equal(memoryLineCount("one\ntwo"), 2);
  assert.equal(memoryLineCount("one\n\ntwo"), 3);
});

test("memoryLineCount returns zero for blank memory", () => {
  assert.equal(memoryLineCount(""), 0);
  assert.equal(memoryLineCount("   \n  "), 0);
});

test("deriveMemoryTitle uses the first non-empty line", () => {
  assert.equal(deriveMemoryTitle("Use tabs.\nMore detail."), "Use tabs.");
});

test("deriveMemoryTitle skips blank leading lines", () => {
  assert.equal(deriveMemoryTitle("\n\n  Use tabs."), "Use tabs.");
});

test("deriveMemoryTitle falls back for blank memory", () => {
  assert.equal(deriveMemoryTitle("   "), "Project instructions");
});

test("deriveMemoryTitle truncates a long first line", () => {
  const title = deriveMemoryTitle("a".repeat(80));
  assert.equal(title.length, 61);
  assert.ok(title.endsWith("…"));
});

test("memoryStatusLabel reports when there is no memory", () => {
  assert.equal(memoryStatusLabel(memory()), "No project instructions");
});

test("memoryStatusLabel describes stored memory", () => {
  const label = memoryStatusLabel(
    memory({ content: "Use tabs.", source: "stored" })
  );
  assert.equal(label, "1 line · stored");
});

test("memoryStatusLabel names the discovered file", () => {
  const label = memoryStatusLabel(
    memory({
      content: "Use tabs.\nBe concise.",
      source: "discovered",
      path: "CLAUDE.md",
      editable: false,
    })
  );
  assert.equal(label, "2 lines · from CLAUDE.md");
});

test("memoryStatusLabel pluralises lines correctly", () => {
  const one = memoryStatusLabel(memory({ content: "a", source: "stored" }));
  const two = memoryStatusLabel(memory({ content: "a\nb", source: "stored" }));
  assert.ok(one.startsWith("1 line ·"));
  assert.ok(two.startsWith("2 lines ·"));
});

test("isMemoryEditable is false for discovered files", () => {
  assert.equal(
    isMemoryEditable(memory({ source: "discovered", editable: false })),
    false
  );
});

test("isMemoryEditable is true for stored memory", () => {
  assert.equal(isMemoryEditable(memory({ source: "stored" })), true);
});

test("memoryEditorValue exposes the memory text", () => {
  assert.equal(
    memoryEditorValue(memory({ content: "Use tabs." })),
    "Use tabs."
  );
});
