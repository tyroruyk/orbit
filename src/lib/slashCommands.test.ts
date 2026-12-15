import test from "node:test";
import assert from "node:assert/strict";
import { filterSlashCommands, parseSlashCommand } from "./slashCommands.ts";
import { isSkillInvocation, skillSlashCommands } from "./skills.ts";
import type { SkillInfo } from "./types.ts";

function skill(overrides: Partial<SkillInfo>): SkillInfo {
  return {
    key: `global:orbit:${overrides.name ?? "demo"}`,
    name: "demo",
    description: "A demo skill",
    scope: "global",
    source: "orbit",
    path: "/skills/demo/SKILL.md",
    dirPath: "/skills/demo",
    enabled: true,
    allowedTools: [],
    disableModelInvocation: false,
    removable: true,
    ...overrides,
  };
}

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

test("merges skills after built-ins and drops disabled ones", () => {
  const extras = skillSlashCommands([
    skill({ name: "release-notes", description: "Write release notes" }),
    skill({ name: "disabled-one", enabled: false }),
    skill({ name: "help" }),
  ]);

  assert.deepEqual(
    extras.map((s) => s.name),
    ["release-notes"]
  );
  assert.equal(extras[0].kind, "skill");

  const merged = filterSlashCommands("/", extras);
  assert.equal(merged[0].name, "profile");
  assert.equal(merged[merged.length - 1].name, "release-notes");
  assert.deepEqual(
    filterSlashCommands("/rel", extras).map((m) => m.name),
    ["release-notes"]
  );
});

test("recognises an explicit skill invocation", () => {
  const skills = [
    skill({ name: "release-notes" }),
    skill({ name: "disabled-one", enabled: false }),
    skill({ name: "help" }),
  ];

  assert.equal(isSkillInvocation("/release-notes", skills), true);
  assert.equal(isSkillInvocation("  /release-notes do it", skills), true);
  // Rust lowercases the token in `match_slash_skill`, so casing is not a gate.
  assert.equal(isSkillInvocation("/Release-Notes", skills), true);
  assert.equal(isSkillInvocation("/disabled-one", skills), false);
  assert.equal(isSkillInvocation("/help", skills), false);
  assert.equal(isSkillInvocation("/notathing", skills), false);
  assert.equal(isSkillInvocation("release-notes", skills), false);
});
