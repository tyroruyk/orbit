/**
 * Tests for the FTS5 query builder.
 *
 * Run with: node --test src/lib/searchQuery.test.ts
 * (Node 24 strips the TypeScript types natively, no build step needed.)
 */
import assert from "node:assert/strict";
import test from "node:test";

import { buildMatchQuery } from "./searchQuery.ts";

test("single word becomes a quoted prefix term", () => {
  assert.equal(buildMatchQuery("chem"), '"chem"*');
});

test("multiple words become separate prefix terms", () => {
  assert.equal(buildMatchQuery("chem mid"), '"chem"* "mid"*');
  assert.equal(buildMatchQuery("Silberberg 7th Edition"), '"silberberg"* "7th"* "edition"*');
});

test("query is lowercased so matching is case-insensitive", () => {
  assert.equal(buildMatchQuery("CHEM"), '"chem"*');
});

test("FTS5 operators are neutralised by quoting", () => {
  // Each of these raises "fts5: syntax error" if passed through raw.
  assert.equal(buildMatchQuery('"'), null);
  assert.equal(buildMatchQuery("*"), null);
  assert.equal(buildMatchQuery("("), null);
  assert.equal(buildMatchQuery("-"), null);
  assert.equal(buildMatchQuery("^"), null);
  assert.equal(buildMatchQuery(":"), null);
  assert.equal(buildMatchQuery("\\"), null);

  assert.equal(buildMatchQuery("AND"), '"and"*');
  assert.equal(buildMatchQuery("NEAR("), '"near"*');
  assert.equal(buildMatchQuery("name:foo"), '"name"* "foo"*');
});

test("operator words no longer change query semantics", () => {
  // Raw "a OR b" would become a boolean OR; here OR is just a search term.
  assert.equal(buildMatchQuery("a OR b"), '"a"* "or"* "b"*');
});

test("whitespace-only and empty input produce no query", () => {
  assert.equal(buildMatchQuery(""), null);
  assert.equal(buildMatchQuery("   "), null);
  assert.equal(buildMatchQuery("\t\n"), null);
});

test("punctuation between words is treated as a separator", () => {
  assert.equal(buildMatchQuery("chem-mid"), '"chem"* "mid"*');
  assert.equal(buildMatchQuery("a/b/c.pdf"), '"a"* "b"* "c"* "pdf"*');
});

test("accented letters are preserved inside a term, not split", () => {
  // Regression: splitting on non-ASCII bytes turned "Café" into "Caf".
  assert.equal(buildMatchQuery("Café"), '"café"*');
  assert.equal(buildMatchQuery("Résumé"), '"résumé"*');
  assert.equal(buildMatchQuery("Naïve Notes"), '"naïve"* "notes"*');
});

test("non-latin scripts are preserved", () => {
  assert.equal(buildMatchQuery("বাংলা"), '"বাংলা"*');
  assert.equal(buildMatchQuery("日本語"), '"日本語"*');
});

test("term count is capped to keep queries bounded", () => {
  const many = Array.from({ length: 20 }, (_, i) => `w${i}`).join(" ");
  const match = buildMatchQuery(many) ?? "";

  assert.equal(match.split(" ").length, 8);
  assert.ok(match.startsWith('"w0"*'));
});

test("quotes cannot escape the wrapping quotes", () => {
  // Every term is wrapped, so an injected quote would break the expression.
  // Splitting on non-word characters removes them entirely.
  const match = buildMatchQuery('foo"bar');
  assert.equal(match, '"foo"* "bar"*');
  assert.equal((match ?? "").match(/"/g)?.length, 4);
});
