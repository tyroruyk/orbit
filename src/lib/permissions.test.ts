import assert from "node:assert/strict";
import { test } from "node:test";

import {
  countRules,
  describeRule,
  emptyPermissions,
  formatRules,
  parsePermissionSet,
  parseRule,
  parseRules,
  permissionSummary,
} from "./permissions.ts";

test("parseRules reads one rule per line", () => {
  assert.deepEqual(parseRules("Bash(git *)\nBash(npm *)"), [
    "Bash(git *)",
    "Bash(npm *)",
  ]);
});

test("parseRules ignores blank lines and comments", () => {
  assert.deepEqual(parseRules("# a comment\n\nBash(git *)\n   \n"), [
    "Bash(git *)",
  ]);
});

test("parseRules trims surrounding whitespace", () => {
  assert.deepEqual(parseRules("  Bash(git *)  "), ["Bash(git *)"]);
});

test("formatRules joins rules with newlines", () => {
  assert.equal(formatRules(["a", "b"]), "a\nb");
});

test("parsePermissionSet splits the three buckets", () => {
  const set = parsePermissionSet("a", "b", "c");
  assert.deepEqual(set.allow, ["a"]);
  assert.deepEqual(set.ask, ["b"]);
  assert.deepEqual(set.deny, ["c"]);
});

test("parseRule splits a scoped rule", () => {
  const rule = parseRule("Bash(npm run *)");
  assert.deepEqual(rule, { tool: "Bash", specifier: "npm run *" });
});

test("parseRule handles a bare tool name", () => {
  assert.deepEqual(parseRule("Bash"), { tool: "Bash", specifier: null });
});

test("parseRule rejects a rule with no tool name", () => {
  assert.equal(parseRule("(npm *)"), null);
  assert.equal(parseRule("   "), null);
});

test("parseRule rejects an unbalanced parenthesis", () => {
  // `Bash(rm` would otherwise become a rule about a tool named `Bash(rm`,
  // which matches nothing — so the user would believe `rm` was denied when
  // it was not. The backend rejects these too.
  assert.equal(parseRule("Bash(rm"), null);
  assert.equal(parseRule("Bash rm)"), null);
  assert.notEqual(parseRule("Bash(rm)"), null);
});

test("describeRule reports an unbalanced rule as invalid", () => {
  assert.equal(describeRule("Bash(rm", "deny"), "Invalid rule");
});

test("describeRule explains a bare deny rule", () => {
  assert.equal(describeRule("Bash", "deny"), "Bash is never allowed");
});

test("describeRule explains a scoped allow rule", () => {
  const text = describeRule("Bash(git *)", "allow");
  assert.ok(text.includes("without asking"));
  assert.ok(text.includes("git *"));
});

test("describeRule explains an ask rule", () => {
  assert.ok(describeRule("Read", "ask").includes("asks first"));
});

test("describeRule reports an invalid rule", () => {
  assert.equal(describeRule("(npm *)", "allow"), "Invalid rule");
});

test("countRules counts every bucket", () => {
  assert.equal(countRules(emptyPermissions()), 0);
  assert.equal(
    countRules({ allow: ["a"], ask: ["b", "c"], deny: ["d"] }),
    4
  );
});

test("permissionSummary reports when there are no rules", () => {
  assert.equal(permissionSummary(emptyPermissions()), "No rules");
});

test("permissionSummary lists the buckets that have rules", () => {
  const summary = permissionSummary({
    allow: ["a"],
    ask: ["b"],
    deny: ["c", "d"],
  });
  assert.ok(summary.includes("2 deny"));
  assert.ok(summary.includes("1 ask"));
  assert.ok(summary.includes("1 allow"));
});
