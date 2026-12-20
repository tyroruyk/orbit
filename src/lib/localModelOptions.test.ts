import assert from "node:assert/strict";
import test from "node:test";

import {
  DEFAULT_LOCAL_MODEL_OPTIONS,
  normalizeLocalModelOptions,
} from "./localModelOptions.ts";

test("local model options use safe defaults and clamp temperature", () => {
  assert.deepEqual(normalizeLocalModelOptions(null), DEFAULT_LOCAL_MODEL_OPTIONS);
  assert.deepEqual(
    normalizeLocalModelOptions({
      temperature: 4,
      contextLength: 16_384,
      maxOutputTokens: 2_048,
      keepAlive: "1h",
    }),
    {
      temperature: 2,
      contextLength: 16_384,
      maxOutputTokens: 2_048,
      keepAlive: "1h",
    }
  );
});

test("invalid persisted local model options fall back field by field", () => {
  assert.deepEqual(
    normalizeLocalModelOptions({
      temperature: Number.NaN,
      contextLength: -1,
      maxOutputTokens: 200_000,
      keepAlive: "forever",
    }),
    DEFAULT_LOCAL_MODEL_OPTIONS
  );
});
