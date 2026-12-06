/**
 * Pure helpers for building SQLite FTS5 queries from user input.
 *
 * Kept separate from `database.ts` so they can be unit tested without a Tauri
 * runtime.
 */

/**
 * Matches runs of letters, digits, and combining marks.
 *
 * `\p{M}` matters: Indic scripts such as Bengali attach vowel signs as separate
 * code points in the Mn/Mc categories, so omitting marks would split `বাংলা`
 * into fragments. It also keeps decomposed accents (`e` + U+0301) inside one
 * term, which combining forms of "Café" rely on.
 */
const WORD = /[\p{L}\p{N}\p{M}]+/gu;

/** Caps how many terms are searched so generated queries stay bounded. */
const MAX_TERMS = 8;

/**
 * Converts free-form user input into a safe FTS5 MATCH expression.
 *
 * This is not cosmetic. Most characters users type while searching are FTS5
 * operators: a bare `"`, `(`, `-`, `:`, `^` or a lone `*` all raise
 * "fts5: syntax error", and `AND` / `OR` / `NEAR` silently change the meaning
 * of the query.
 *
 * Splitting on non-word characters and wrapping every term in double quotes
 * turns all of that into literal text. Each term also gets a `*` suffix so
 * search behaves like "as you type" (`chem` matches `Chemistry`).
 *
 * Returns `null` when the input has nothing searchable, which callers treat as
 * "no query" rather than running an empty match.
 */
export function buildMatchQuery(raw: string): string | null {
  const terms = raw.toLowerCase().match(WORD) ?? [];

  if (terms.length === 0) {
    return null;
  }

  return terms
    .slice(0, MAX_TERMS)
    .map((term) => `"${term}"*`)
    .join(" ");
}
