/**
 * Tests for the model badge label.
 *
 * Run with: node --test src/lib/modelLabel.test.ts
 */
import assert from "node:assert/strict";
import test from "node:test";

import {
  formatModelLabel,
  formatModelTitle,
  formatReadinessModelLabel,
} from "./modelLabel.ts";

test("a bare model name is shown as-is", () => {
  assert.equal(formatModelLabel("qwen3:8b"), "qwen3:8b");
});

test("a provider-qualified key shows only the model", () => {
  assert.equal(formatModelLabel("ollama::qwen3:8b"), "qwen3:8b");
  assert.equal(formatModelLabel("openai::gpt-5"), "gpt-5");
});

test("a model name containing a colon is not mistaken for a provider", () => {
  // "qwen3:8b" has a colon but no "::" separator.
  assert.equal(formatModelLabel("qwen3:8b"), "qwen3:8b");
  assert.equal(formatModelLabel("llama3.2:3b-instruct"), "llama3.2:3b-instruct");
});

test("surrounding whitespace is trimmed", () => {
  assert.equal(formatModelLabel("  ollama::qwen3:8b  "), "qwen3:8b");
});

test("an absent model produces no label at all", () => {
  assert.equal(formatModelLabel(undefined), "");
  assert.equal(formatModelLabel(null), "");
  assert.equal(formatModelLabel(""), "");
  assert.equal(formatModelLabel("   "), "");
});

test("a provider-qualified title names both the model and the provider", () => {
  assert.equal(formatModelTitle("ollama::qwen3:8b"), "qwen3:8b · ollama");
});

test("a bare title is just the model", () => {
  assert.equal(formatModelTitle("qwen3:8b"), "qwen3:8b");
});

test("an absent title is empty", () => {
  assert.equal(formatModelTitle(undefined), "");
  assert.equal(formatModelTitle(null), "");
});

test("readiness badge strips provider:: delimiter without leaving a leading colon", () => {
  assert.equal(
    formatReadinessModelLabel("ollama::qwen3:8b"),
    "qwen3:8b · Local"
  );
  assert.equal(
    formatReadinessModelLabel("colibri::glm-5.3-flash"),
    "glm-5.3-flash · Local"
  );
  assert.equal(formatReadinessModelLabel("openai::gpt-5"), "gpt-5");
  assert.equal(
    formatReadinessModelLabel("anthropic::claude-sonnet-4-6"),
    "claude-sonnet-4-6"
  );
  assert.equal(formatReadinessModelLabel("qwen3:8b"), "qwen3:8b");
  assert.equal(formatReadinessModelLabel("ollama::"), "");
  assert.equal(formatReadinessModelLabel(""), "");
  assert.equal(formatReadinessModelLabel(null), "");
});
