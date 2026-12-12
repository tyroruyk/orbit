import test from "node:test";
import assert from "node:assert/strict";
import { filterSlashCommands, parseSlashCommand } from "./slashCommands.ts";

test("parses /profile variants", () => {
  assert.deepEqual(parseSlashCommand("/profile freehand"), {
    kind: "profile",
    profile: "freeHand",
  });
  assert.deepEqual(parseSlashCommand("/profile hybrid"), {
    kind: "profile",
    profile: "hybrid",
  });
  assert.equal(parseSlashCommand("/profile unknown")?.kind, "error");
});

test("parses /probe and requires a task", () => {
  assert.deepEqual(parseSlashCommand("/probe optimize parser"), {
    kind: "probe",
    task: "optimize parser",
  });
  assert.equal(parseSlashCommand("/probe")?.kind, "error");
});

test("parses /think levels and auto", () => {
  assert.deepEqual(parseSlashCommand("/think auto"), {
    kind: "think",
    policy: { kind: "auto" },
  });
  assert.deepEqual(parseSlashCommand("/think high"), {
    kind: "think",
    policy: { kind: "fixed", level: "high" },
  });
  assert.deepEqual(parseSlashCommand("/think off"), {
    kind: "think",
    policy: { kind: "fixed", level: "off" },
  });
  assert.equal(parseSlashCommand("/think sideways")?.kind, "error");
  assert.equal(parseSlashCommand("/think")?.kind, "error");
});

test("ignores normal non-slash messages", () => {
  assert.equal(parseSlashCommand("hello world"), null);
});

test("filters slash commands for autocomplete", () => {
  const matches = filterSlashCommands("/pr");
  assert.deepEqual(
    matches.map((m) => m.name),
    ["profile", "probe"]
  );
  assert.deepEqual(filterSlashCommands("/profile auto"), []);
  assert.deepEqual(
    filterSlashCommands("/t").map((m) => m.name),
    ["think"]
  );
});
