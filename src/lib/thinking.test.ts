import assert from "node:assert/strict";
import test from "node:test";

import {
  defaultThinkingPolicy,
  normalizeThinkingPolicy,
  thinkingPolicyDescription,
  thinkingPolicyLabel,
  THINKING_LEVELS,
  type ThinkingLevel,
  type ThinkingPolicy,
} from "./thinking.ts";

test("the default policy lets the harness decide", () => {
  const policy = defaultThinkingPolicy();
  assert.equal(policy.kind, "auto");
});

test("a fixed policy keeps its level", () => {
  const policy = normalizeThinkingPolicy({ kind: "fixed", level: "high" });
  assert.deepEqual(policy, { kind: "fixed", level: "high" });
});

test("an unknown level falls back to auto", () => {
  const policy = normalizeThinkingPolicy({ kind: "fixed", level: "extreme" });
  assert.deepEqual(policy, { kind: "auto" });
});

test("a missing level falls back to auto", () => {
  const policy = normalizeThinkingPolicy({ kind: "fixed" });
  assert.deepEqual(policy, { kind: "auto" });
});

test("a missing policy falls back to auto", () => {
  assert.deepEqual(normalizeThinkingPolicy(undefined), { kind: "auto" });
  assert.deepEqual(normalizeThinkingPolicy(null), { kind: "auto" });
});

test("a non-object falls back to auto", () => {
  assert.deepEqual(normalizeThinkingPolicy("high"), { kind: "auto" });
  assert.deepEqual(normalizeThinkingPolicy(42), { kind: "auto" });
});

test("an unknown kind falls back to auto", () => {
  const policy = normalizeThinkingPolicy({ kind: "sometimes" });
  assert.deepEqual(policy, { kind: "auto" });
});

test("auto is kept as auto", () => {
  assert.deepEqual(normalizeThinkingPolicy({ kind: "auto" }), { kind: "auto" });
});

test("every level survives normalisation", () => {
  for (const level of THINKING_LEVELS) {
    const policy = normalizeThinkingPolicy({ kind: "fixed", level });
    assert.deepEqual(policy, { kind: "fixed", level });
  }
});

test("the label names the level when it is fixed", () => {
  assert.equal(
    thinkingPolicyLabel({ kind: "fixed", level: "high" }),
    "High"
  );
  assert.equal(thinkingPolicyLabel({ kind: "fixed", level: "off" }), "Off");
});

test("the label reads Auto when the harness decides", () => {
  assert.equal(thinkingPolicyLabel({ kind: "auto" }), "Auto");
});

test("the description explains what Auto does", () => {
  const description = thinkingPolicyDescription({ kind: "auto" });
  assert.match(description, /harness/i);
  assert.match(description, /decides/i);
});

test("the description explains each fixed level", () => {
  const descriptions = THINKING_LEVELS.map((level: ThinkingLevel) =>
    thinkingPolicyDescription({ kind: "fixed", level })
  );
  for (const description of descriptions) {
    assert.ok(description.length > 0);
  }
  assert.match(
    thinkingPolicyDescription({ kind: "fixed", level: "off" }),
    /Never/i
  );
});

test("a fixed policy is distinguishable from auto", () => {
  const fixed: ThinkingPolicy = { kind: "fixed", level: "medium" };
  assert.notEqual(
    thinkingPolicyLabel(fixed),
    thinkingPolicyLabel({ kind: "auto" })
  );
});
