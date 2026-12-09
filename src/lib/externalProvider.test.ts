import test from "node:test";
import assert from "node:assert/strict";

import {
  describeAgentModel,
  EXTERNAL_PROVIDER_ID,
  OLLAMA_PROVIDER_ID,
} from "./externalProvider.ts";

test("describeAgentModel names the local provider", () => {
  assert.equal(
    describeAgentModel({
      id: "llama3",
      provider: OLLAMA_PROVIDER_ID,
      label: "llama3",
    }),
    "llama3 · Ollama"
  );
});

test("describeAgentModel names the external provider", () => {
  assert.equal(
    describeAgentModel({
      id: "gpt-4o",
      provider: EXTERNAL_PROVIDER_ID,
      label: "gpt-4o",
    }),
    "gpt-4o · External"
  );
});

test("describeAgentModel falls back to the label for an unknown provider", () => {
  assert.equal(
    describeAgentModel({
      id: "mystery",
      provider: "something-else",
      label: "mystery",
    }),
    "mystery"
  );
});

test("the two provider ids are distinct", () => {
  assert.notEqual(OLLAMA_PROVIDER_ID, EXTERNAL_PROVIDER_ID);
});
