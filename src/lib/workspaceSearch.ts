/**
 * Pure helpers for the workspace search panel.
 *
 * Kept separate from the React components so they can be unit tested without a
 * Tauri or React runtime.
 */

import type { SearchHit, SearchMatchType } from "./types";

/**
 * How long to wait after the last keystroke before searching.
 *
 * Long enough that a burst of typing is one query, short enough that the
 * results feel live.
 */
export const SEARCH_DEBOUNCE_MS = 120;

/**
 * The label shown on a result's match-type badge.
 */
export function matchTypeLabel(matchType: SearchMatchType): string {
  switch (matchType) {
    case "filename":
      return "Name";
    case "both":
      return "Name + text";
    case "content":
    default:
      return "Text";
  }
}

/**
 * The kind of a hit, for the badge next to its name.
 */
export function hitKindLabel(hit: SearchHit): string {
  switch (hit.kind) {
    case "markdown":
      return "MD";
    case "code":
      return "Code";
    case "pdf":
      return "PDF";
    case "office":
      return "Doc";
    case "image":
      return "Image";
    case "text":
      return "Text";
    case "other":
    default:
      return "File";
  }
}

/**
 * Strip the FTS5 highlight markers from an excerpt.
 *
 * The backend marks the matched span with `«` and `»` so the caller can show
 * it, but the raw markers are noise in a plain-text excerpt.
 */
export function cleanExcerpt(excerpt: string): string {
  return excerpt.replace(/[«»]/g, "");
}

/**
 * The excerpt, split into the parts before, inside, and after the match.
 *
 * The backend marks the matched span with `«` and `»`. Splitting on them lets
 * the panel style the matched text without re-parsing the string in the
 * component.
 */
export function splitExcerpt(
  excerpt: string
): { before: string; match: string; after: string } {
  const start = excerpt.indexOf("«");
  const end = excerpt.indexOf("»");

  if (start < 0 || end < 0 || end < start) {
    return { before: cleanExcerpt(excerpt), match: "", after: "" };
  }

  return {
    before: excerpt.slice(0, start),
    match: excerpt.slice(start + 1, end),
    after: excerpt.slice(end + 1),
  };
}

/**
 * Whether a query is worth searching for.
 *
 * An empty or whitespace-only query has no terms, so the backend would
 * return nothing; there is no point in asking.
 */
export function isSearchableQuery(query: string): boolean {
  return query.trim().length > 0;
}

/**
 * The one-line summary shown above the results.
 */
export function resultSummary(hits: SearchHit[], query: string): string {
  if (!isSearchableQuery(query)) {
    return "Type a word or two to search the workspace.";
  }
  if (hits.length === 0) {
    return `No matches for “${query.trim()}”.`;
  }
  if (hits.length === 1) {
    return "1 match";
  }
  return `${hits.length} matches`;
}
