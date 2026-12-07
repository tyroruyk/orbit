import assert from "node:assert/strict";
import test from "node:test";

import { isKnowledgeBaseOverviewRequest } from "./chatIntent.ts";

test("recognizes direct requests to summarize the whole knowledge base", () => {
  assert.equal(
    isKnowledgeBaseOverviewRequest("Summarize this knowledge base", []),
    true
  );
  assert.equal(
    isKnowledgeBaseOverviewRequest("What's in the knowledge base?", []),
    true
  );
  assert.equal(
    isKnowledgeBaseOverviewRequest("What are the most important takeaways?", []),
    true
  );
  assert.equal(
    isKnowledgeBaseOverviewRequest("Give me a study guide for these sources", []),
    true
  );
});

test("recognizes a short knowledge-base clarification after a summary request", () => {
  assert.equal(
    isKnowledgeBaseOverviewRequest("the knowledge base", [
      "Can you summarize the thing?",
    ]),
    true
  );
});

test("keeps topic-specific summaries on normal retrieval", () => {
  assert.equal(
    isKnowledgeBaseOverviewRequest("Summarize photosynthesis", []),
    false
  );
  assert.equal(
    isKnowledgeBaseOverviewRequest("Summarize this document", []),
    false
  );
  assert.equal(
    isKnowledgeBaseOverviewRequest("What are the key takeaways on photosynthesis?", []),
    false
  );
});
