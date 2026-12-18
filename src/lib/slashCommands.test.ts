import test from "node:test";
import assert from "node:assert/strict";
import {
  filterSlashCommands,
  findSlashTrigger,
  parseSlashCommand,
  removeSlashTrigger,
} from "./slashCommands.ts";
import {
  isSkillInvocation,
  parseSkillInvocations,
  skillSlashCommands,
} from "./skills.ts";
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

test("finds slash triggers anywhere in input and ignores paths", () => {
  assert.deepEqual(findSlashTrigger("/pr"), {
    start: 0,
    end: 3,
    query: "pr",
    atStart: true,
  });
  assert.deepEqual(findSlashTrigger("build a scene with /blen"), {
    start: 19,
    end: 24,
    query: "blen",
    atStart: false,
  });
  assert.deepEqual(findSlashTrigger("use /blen for this", 9), {
    start: 4,
    end: 9,
    query: "blen",
    atStart: false,
  });
  // File paths and URLs must not trigger slash autocomplete.
  assert.equal(findSlashTrigger("check src/lib/skills"), null);
  assert.equal(findSlashTrigger("visit https://example.com/foo"), null);
});

test("removes slash trigger cleanly without double spaces", () => {
  const triggerMid = findSlashTrigger("use /blen for this", 9)!;
  assert.deepEqual(removeSlashTrigger("use /blen for this", triggerMid), {
    text: "use for this",
    cursor: 4,
  });

  const triggerStart = findSlashTrigger("/blen build cube", 5)!;
  assert.deepEqual(removeSlashTrigger("/blen build cube", triggerStart), {
    text: "build cube",
    cursor: 0,
  });

  const triggerEnd = findSlashTrigger("build cube /blen")!;
  assert.deepEqual(removeSlashTrigger("build cube /blen", triggerEnd), {
    text: "build cube ",
    cursor: 11,
  });
});

test("parses multiple leading skill invocations", () => {
  const skills = [
    skill({ name: "blender" }),
    skill({ name: "ui-design" }),
    skill({ name: "disabled-one", enabled: false }),
    skill({ name: "help" }),
  ];

  assert.deepEqual(
    parseSkillInvocations("/blender /ui-design /blender make a lamp", skills),
    {
      skillNames: ["blender", "ui-design"],
      task: "make a lamp",
    }
  );
  assert.deepEqual(parseSkillInvocations("/help test", skills), {
    skillNames: [],
    task: "/help test",
  });
  assert.deepEqual(parseSkillInvocations("/disabled-one test", skills), {
    skillNames: [],
    task: "/disabled-one test",
  });
});
