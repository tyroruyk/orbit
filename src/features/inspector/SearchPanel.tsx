import { memo, useCallback, useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { FileText, Loader2, RefreshCw, Search, X } from "lucide-react";
import {
  SEARCH_DEBOUNCE_MS,
  cleanExcerpt,
  hitKindLabel,
  isSearchableQuery,
  matchTypeLabel,
  resultSummary,
  splitExcerpt,
} from "../../lib/workspaceSearch";
import type { SearchHit } from "../../lib/types";

type SearchPanelProps = {
  workspace: string;
  onOpenFile: (relativePath: string) => void;
};

/**
 * The workspace search panel.
 *
 * The index is built lazily: the first visit to this panel scans the folder,
 * and a later visit reuses what is already indexed. Searches run on a
 * debounce so a burst of typing is one query, not one query per keystroke.
 */
const SearchPanel = memo(function SearchPanel({
  workspace,
  onOpenFile,
}: SearchPanelProps) {
  const [query, setQuery] = useState("");
  const [hits, setHits] = useState<SearchHit[]>([]);
  const [busy, setBusy] = useState(false);
  const [indexing, setIndexing] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [indexNote, setIndexNote] = useState<string | null>(null);
  const [searched, setSearched] = useState(false);

  const timerRef = useRef<number | null>(null);
  // Guards against an older, slower response landing after a newer one.
  const requestRef = useRef(0);

  const clearTimer = useCallback(() => {
    if (timerRef.current !== null) {
      window.clearTimeout(timerRef.current);
      timerRef.current = null;
    }
  }, []);

  useEffect(() => clearTimer, [clearTimer]);

  const runSearch = useCallback(
    async (raw: string) => {
      const request = ++requestRef.current;

      if (!isSearchableQuery(raw)) {
        setHits([]);
        setSearched(false);
        setError(null);
        return;
      }

      setBusy(true);
      try {
        const results = await invoke<SearchHit[]>("search_agent_workspace", {
          workspace,
          query: raw,
          limit: 50,
        });
        if (request !== requestRef.current) return;
        setHits(results);
        setError(null);
      } catch (err) {
        if (request !== requestRef.current) return;
        setHits([]);
        setError(String(err));
      } finally {
        if (request === requestRef.current) {
          setBusy(false);
          setSearched(true);
        }
      }
    },
    [workspace]
  );

  // Debounced search: every keystroke restarts the timer, so only the query
  // the user actually stopped typing is sent.
  useEffect(() => {
    clearTimer();
    if (!isSearchableQuery(query)) {
      setHits([]);
      setSearched(false);
      return;
    }
    timerRef.current = window.setTimeout(() => {
      void runSearch(query);
    }, SEARCH_DEBOUNCE_MS);
    return clearTimer;
  }, [query, runSearch, clearTimer]);

  // Build the index on first use of this panel.
  const buildIndex = useCallback(async () => {
    setIndexing(true);
    setError(null);
    try {
      const summary = await invoke<{
        indexed: number;
        skipped: number;
        failed: number;
        totalFiles: number;
      }>("index_agent_workspace", { workspace });
      setIndexNote(
        `Indexed ${summary.indexed} of ${summary.totalFiles} files` +
          (summary.skipped > 0 ? ` · ${summary.skipped} skipped` : "") +
          (summary.failed > 0 ? ` · ${summary.failed} failed` : "")
      );
      if (isSearchableQuery(query)) {
        await runSearch(query);
      }
    } catch (err) {
      setError(String(err));
    } finally {
      setIndexing(false);
    }
  }, [workspace, query, runSearch]);

  useEffect(() => {
    void buildIndex();
    // Rebuild only when the workspace changes; the query is handled by the
    // debounced effect above.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [workspace]);

  return (
    <div className="inspector-pane inspector-search-pane">
      <div className="inspector-search">
        <Search size={13} />
        <input
          type="text"
          value={query}
          onChange={(e) => setQuery(e.target.value)}
          placeholder="Search this workspace..."
          aria-label="Search workspace"
        />
        {busy && <Loader2 size={12} className="spin" />}
        {query && !busy && (
          <button
            type="button"
            className="rail-search-clear"
            onClick={() => setQuery("")}
            aria-label="Clear search"
          >
            <X size={12} />
          </button>
        )}
      </div>

      <div className="search-panel-status">
        <span>{resultSummary(hits, query)}</span>
        <button
          type="button"
          className="ws-action-btn"
          onClick={() => void buildIndex()}
          disabled={indexing}
          title="Rebuild the search index"
          aria-label="Rebuild the search index"
        >
          <RefreshCw size={11} className={indexing ? "spin" : ""} />
        </button>
      </div>

      {indexNote && <small className="inspector-muted">{indexNote}</small>}
      {error && <small className="inspector-error">{error}</small>}

      <div className="search-results">
        {hits.map((hit) => {
          const parts = splitExcerpt(hit.excerpt);
          return (
            <button
              key={hit.path}
              type="button"
              className="search-result"
              onClick={() => onOpenFile(hit.path)}
              title={hit.path}
            >
              <div className="search-result-head">
                <FileText size={12} />
                <span className="search-result-name">{hit.name}</span>
                <span className="search-result-kind">
                  {hitKindLabel(hit)}
                </span>
                <span className="search-result-match">
                  {matchTypeLabel(hit.matchType)}
                </span>
              </div>
              {parts.match ? (
                <p className="search-result-excerpt">
                  {parts.before}
                  <mark>{parts.match}</mark>
                  {parts.after}
                </p>
              ) : (
                <p className="search-result-excerpt">
                  {cleanExcerpt(hit.excerpt)}
                </p>
              )}
              <small className="search-result-path">{hit.path}</small>
            </button>
          );
        })}

        {hits.length === 0 && searched && !error && (
          <div className="inspector-empty">
            <Search size={20} />
            <p>Nothing matched “{query.trim()}”.</p>
            <small>Try a shorter term, or a prefix of the word you want.</small>
          </div>
        )}

        {hits.length === 0 && !searched && (
          <div className="inspector-empty">
            <Search size={20} />
            <p>Search everything in this folder.</p>
            <small>
              Matches inside PDFs, Word documents, and spreadsheets too — not
              just filenames.
            </small>
          </div>
        )}
      </div>
    </div>
  );
});

export default SearchPanel;
