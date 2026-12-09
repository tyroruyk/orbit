import assert from "node:assert/strict";
import { test } from "node:test";

import {
  agentToolAllowlist,
  formatSeconds,
  parseAgentDefinition,
  parseAgentFrontmatter,
  summarizeAgentRun,
} from "./subagents.ts";

test("parseAgentFrontmatter reads the fields", () => {
  const frontmatter = parseAgentFrontmatter(
    "---\nname: explore\ndescription: Finds things.\nmax_turns: 6\n---\n\nBody."
  );
  assert.equal(frontmatter.name, "explore");
  assert.equal(frontmatter.description, "Finds things.");
  assert.equal(frontmatter.maxTurns, 6);
});

test("parseAgentFrontmatter reads a tools list", () => {
  const frontmatter = parseAgentFrontmatter(
    "---\nname: x\ndescription: y\ntools: [read_file, search_code]\n---\n"
  );
  assert.deepEqual(frontmatter.tools, ["read_file", "search_code"]);
});

test("parseAgentFrontmatter reads a bare tools list", () => {
  const frontmatter = parseAgentFrontmatter(
    "---\nname: x\ndescription: y\ntools: read_file, search_code\n---\n"
  );
  assert.deepEqual(frontmatter.tools, ["read_file", "search_code"]);
});

test("parseAgentFrontmatter strips quotes", () => {
  const frontmatter = parseAgentFrontmatter(
    "---\nname: \"explore\"\ndescription: 'Finds things.'\n---\n"
  );
  assert.equal(frontmatter.name, "explore");
  assert.equal(frontmatter.description, "Finds things.");
});

test("parseAgentFrontmatter returns empty for a file without frontmatter", () => {
  const frontmatter = parseAgentFrontmatter("Just text.");
  assert.equal(frontmatter.name, null);
  assert.equal(frontmatter.description, null);
  assert.deepEqual(frontmatter.tools, []);
});

test("parseAgentFrontmatter ignores comments and blank lines", () => {
  const frontmatter = parseAgentFrontmatter(
    "---\n# a comment\n\nname: x\ndescription: y\n---\n"
  );
  assert.equal(frontmatter.name, "x");
});

test("parseAgentDefinition builds a definition", () => {
  const definition = parseAgentDefinition(
    "---\nname: explore\ndescription: Finds things.\n---\n\nBody."
  );
  assert.ok(definition);
  assert.equal(definition?.name, "explore");
  assert.equal(definition?.maxTurns, 8);
});

test("parseAgentDefinition rejects an incomplete frontmatter", () => {
  assert.equal(parseAgentDefinition("---\nname: x\n---\n"), null);
  assert.equal(parseAgentDefinition("no frontmatter"), null);
});

test("agentToolAllowlist never includes delegate", () => {
  const definition = {
    name: "x",
    description: "y",
    tools: ["read_file", "delegate"],
    maxTurns: 8,
  };
  assert.deepEqual(agentToolAllowlist(definition), ["read_file"]);
});

test("agentToolAllowlist is empty for a definition with no tools", () => {
  // The safe reading of "no tool list" is "this agent only talks", not "this
  // agent may do anything".
  const definition = parseAgentDefinition("---\nname: x\ndescription: y\n---\n");
  assert.ok(definition);
  assert.deepEqual(agentToolAllowlist(definition!), []);
});

test("summarizeAgentRun names the agent and counts the steps", () => {
  const summary = summarizeAgentRun({
    agent: "explore",
    steps: 6,
    durationMs: 2400,
    report: "Found it.",
  });
  assert.ok(summary.includes("explore agent"));
  assert.ok(summary.includes("6 steps"));
  assert.ok(summary.includes("2.4 s"));
});

test("summarizeAgentRun uses the singular for one step", () => {
  const summary = summarizeAgentRun({
    agent: "plan",
    steps: 1,
    durationMs: 500,
    report: "",
  });
  assert.ok(summary.includes("1 step"));
  assert.ok(!summary.includes("1 steps"));
});

test("summarizeAgentRun omits the step count when there were none", () => {
  const summary = summarizeAgentRun({
    agent: "plan",
    steps: 0,
    durationMs: 500,
    report: "",
  });
  assert.ok(!summary.includes("step"));
});

test("formatSeconds keeps one decimal place", () => {
  assert.equal(formatSeconds(2400), "2.4 s");
  assert.equal(formatSeconds(1000), "1.0 s");
  assert.equal(formatSeconds(0), "0.0 s");
});
