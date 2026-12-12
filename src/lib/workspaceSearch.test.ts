/**
 * Tests for the workspace search helpers.
 *
 * Run with: node --test src/lib/workspaceSearch.test.ts
 */
import assert from "node:assert/strict";
import test from "node:test";

import {
  cleanExcerpt,
  hitKindLabel,
  isSearchableQuery,
  matchTypeLabel,
  resultSummary,
  splitExcerpt,
} from "./workspaceSearch.ts";
import type { SearchHit } from "./types.ts";

const hit = (overrides: Partial<SearchHit> = {}): SearchHit => ({
  path: "notes/a.md",
  name: "a.md",
  kind: "markdown",
  matchType: "content",
  excerpt: "",
  score: -1,
  ...overrides,
});

test("the match type is labelled", () => {
  assert.equal(matchTypeLabel("filename"), "Name");
  assert.equal(matchTypeLabel("both"), "Name + text");
  assert.equal(matchTypeLabel("content"), "Text");
});

test("the file kind is labelled with a short tag", () => {
  assert.equal(hitKindLabel(hit({ kind: "markdown" })), "MD");
  assert.equal(hitKindLabel(hit({ kind: "pdf" })), "PDF");
  assert.equal(hitKindLabel(hit({ kind: "code" })), "Code");
  assert.equal(hitKindLabel(hit({ kind: "other" })), "File");
});

test("the highlight markers are stripped from an excerpt", () => {
  assert.equal(cleanExcerpt("the «silicon» chip"), "the silicon chip");
});

test("an excerpt is split around the matched span", () => {
  const parts = splitExcerpt("the «silicon» chip");
  assert.equal(parts.before, "the ");
  assert.equal(parts.match, "silicon");
  assert.equal(parts.after, " chip");
});

test("an excerpt with no markers has no match span", () => {
  const parts = splitExcerpt("nothing marked");
  assert.equal(parts.before, "nothing marked");
  assert.equal(parts.match, "");
  assert.equal(parts.after, "");
});

test("a whitespace-only query is not worth searching for", () => {
  assert.equal(isSearchableQuery(""), false);
  assert.equal(isSearchableQuery("   "), false);
  assert.equal(isSearchableQuery("chem"), true);
});

test("the result summary counts the hits", () => {
  assert.equal(resultSummary([], "chem"), "No matches for “chem”.");
  assert.equal(resultSummary([hit()], "chem"), "1 match");
  assert.equal(resultSummary([hit(), hit()], "chem"), "2 matches");
});

test("an empty query asks for input instead of reporting no matches", () => {
  assert.match(resultSummary([], ""), /Type a word/);
});
