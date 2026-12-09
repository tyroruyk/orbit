
import {
  MessageSquare,
  Search,
  Library,
  Settings,
  Plus,
  PanelLeftClose,
  Sparkles,
  ChevronRight,
  FileText,
  Folder,
  FolderOpen,
  ExternalLink,
  X,
  Check,
  Database,
  RefreshCw,
  Share2,
  Trash2,
  Bot,
  ShieldCheck,
} from "lucide-react";
import "./App.css";
import { open } from "@tauri-apps/plugin-dialog";
import { openUrl } from "@tauri-apps/plugin-opener";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { buildMatchQuery } from "./lib/searchQuery";
import ChatPage, { type ChatSeed } from "./ChatPage";
import GraphPage from "./GraphPage";
import KnowledgeBasePage from "./KnowledgeBasePage";
import AgentPage from "./AgentPage";
import { UpdateBanner, useUpdater } from "./components/UpdateBanner";
import ExternalApiSettings from "./components/ExternalApiSettings";
import {
  listExternalProviders,
  type ExternalProviderConfig,
} from "./lib/externalProvider";
import {
  completeFolderMetadataScan,
  completeScannedFolderScan,
  addKnowledgeBaseFiles,
  clearChunkCache,
  clearEmbeddingCache,
  clearGraphCache,
  compactStorage,
  getAllKnowledgeBaseFilePaths,
  getIndexedFolders,
  getKnowledgeBaseIdsForFile,
  getKnowledgeBases,
  getPendingFolderScans,
  getSavedFiles,
  getStorageStats,
  migrateIndex,
  registerFolders,
  removeFolder,
  replaceIndex,
  resetAllLocalData,
  searchFiles,
  type IndexedFile,
  type IndexedFolder,
  type KnowledgeBase,
  type ScanResult,
  type StorageStats,
} from "./lib/database";
import { buildFolderTree, type FolderTreeNode } from "./lib/fileTree";
import { scanAndPersistFolders } from "./lib/folderScan";

type Page = "chat" | "agent" | "search" | "library" | "graph" | "settings";
type FilePickerOrigin = "tree" | "results";

/** How many indexed files to render when no search is active. */
const IDLE_FILE_LIMIT = 300;

/** Maximum ranked results requested from FTS5. */
const SEARCH_RESULT_LIMIT = 300;

const navigation = [
  { id: "chat" as Page, label: "AI Chat", icon: MessageSquare },
  { id: "agent" as Page, label: "Coding Agent", icon: Bot },
  { id: "search" as Page, label: "File Search", icon: Search },
  { id: "library" as Page, label: "Knowledge Base", icon: Library },
  { id: "graph" as Page, label: "Knowledge Graph", icon: Share2 },
];

function formatBytes(bytes: number): string {
  if (bytes < 1024) return `${bytes} B`;
  if (bytes < 1024 * 1024) return `${(bytes / 1024).toFixed(1)} KB`;
  if (bytes < 1024 * 1024 * 1024) return `${(bytes / (1024 * 1024)).toFixed(1)} MB`;
  return `${(bytes / (1024 * 1024 * 1024)).toFixed(2)} GB`;
}

function getScanNotice(result: ScanResult): string | null {
  const notices: string[] = [];

  if (result.truncated) {
    notices.push(
      "Index limit reached: only the first 10,000 files were indexed. Add narrower folders for full coverage."
    );
  }
  if (result.skipped.length > 0) {
    notices.push(
      `${result.skipped.length} folder${
        result.skipped.length === 1 ? "" : "s"
      } could not be read and ${
        result.skipped.length === 1 ? "was" : "were"
      } skipped. Everything else was indexed.`
    );
  }
  if (result.extraction_failures > 0) {
    const example = result.extraction_failure_samples[0];
    notices.push(
      `Text extraction failed for ${result.extraction_failures} file${
        result.extraction_failures === 1 ? "" : "s"
      }${example ? ` (for example, ${example})` : ""}. Their filenames remain searchable.`
    );
  }
  if (result.extraction_warnings > 0) {
    const example = result.extraction_warning_samples[0];
    notices.push(
      `OCR was incomplete for ${result.extraction_warnings} item${
        result.extraction_warnings === 1 ? "" : "s"
      }${example ? ` (for example, ${example})` : ""}.`
    );
  }
  if (result.content_truncated > 0) {
    notices.push(
      `Extracted text was capped for ${result.content_truncated} file${
        result.content_truncated === 1 ? "" : "s"
      }.`
    );
  }
  if (result.content_limit_reached) {
    notices.push(
      "The 4 MiB per-scan content limit was reached; later file contents were not indexed."
    );
  }

  return notices.length > 0 ? notices.join(" ") : null;
}

const FONT_SCALE_STORAGE_KEY = "orbit.fontScale";
const FONT_SCALE_OPTIONS = [
  { label: "Small", value: 0.9 },
  { label: "Default", value: 1 },
  { label: "Large", value: 1.1 },
  { label: "Extra Large", value: 1.2 },
] as const;

function getInitialFontScale(): number {
  try {
    const saved = window.localStorage.getItem(FONT_SCALE_STORAGE_KEY);
    if (saved) {
      const parsed = Number(saved);
      if (FONT_SCALE_OPTIONS.some((option) => option.value === parsed)) {
        return parsed;
      }
    }
  } catch {
    // Ignore storage access errors and fall back to default scale.
  }
  return 1;
}

function App() {
  const updater = useUpdater();
  const [fontScale, setFontScale] = useState<number>(getInitialFontScale);

  useEffect(() => {
    document.documentElement.style.setProperty("--ui-zoom", String(fontScale));
    try {
      window.localStorage.setItem(FONT_SCALE_STORAGE_KEY, String(fontScale));
    } catch {
      // Ignore storage write errors.
    }
  }, [fontScale]);
  const [page, setPage] = useState<Page>("chat");
  const [ollamaReady, setOllamaReady] = useState(false);
  const [chatResetVersion, setChatResetVersion] = useState(0);
  const [pendingChatSeed, setPendingChatSeed] = useState<ChatSeed | null>(null);
  const [requestedGraphScope, setRequestedGraphScope] = useState<{
    scopeId: string;
    nonce: number;
  } | null>(null);
  const [sidebarOpen, setSidebarOpen] = useState(true);
  const [selectedFolders, setSelectedFolders] = useState<IndexedFolder[]>([]);
  const [expandedFolders, setExpandedFolders] = useState<Set<string>>(
    () => new Set()
  );
  const [indexedFiles, setIndexedFiles] = useState<IndexedFile[]>([]);
  const [searchResults, setSearchResults] = useState<
    Array<IndexedFile & { excerpt?: string }>
  >([]);
  const [searchResultCount, setSearchResultCount] = useState<number | null>(null);
  const [isScanning, setIsScanning] = useState(false);
  const [isLoadingIndex, setIsLoadingIndex] = useState(true);
  const [searchQuery, setSearchQuery] = useState("");
  const [indexError, setIndexError] = useState<string | null>(null);
  const [indexNotice, setIndexNotice] = useState<string | null>(null);
  const [aboutError, setAboutError] = useState<string | null>(null);
  const [knowledgeBases, setKnowledgeBases] = useState<KnowledgeBase[]>([]);
  const [isLoadingKnowledgeBases, setIsLoadingKnowledgeBases] = useState(false);
  const [knowledgeBaseLoadError, setKnowledgeBaseLoadError] = useState<
    string | null
  >(null);
  const [knowledgeBasePickerPath, setKnowledgeBasePickerPath] = useState<
    string | null
  >(null);
  const [knowledgeBasePickerOrigin, setKnowledgeBasePickerOrigin] =
    useState<FilePickerOrigin | null>(null);
  const [fileKnowledgeBaseIds, setFileKnowledgeBaseIds] = useState<Set<string>>(
    () => new Set()
  );
  const [fileMembershipError, setFileMembershipError] = useState<string | null>(
    null
  );
  const [isLoadingFileMemberships, setIsLoadingFileMemberships] =
    useState(false);
  const [savingKnowledgeBaseFilePath, setSavingKnowledgeBaseFilePath] =
    useState<string | null>(null);
  const [storageStats, setStorageStats] = useState<StorageStats | null>(null);
  const [isLoadingStorage, setIsLoadingStorage] = useState(false);
  const [storageActionBusy, setStorageActionBusy] = useState<string | null>(
    null
  );
  const [storageNotice, setStorageNotice] = useState<string | null>(null);
  const [storageError, setStorageError] = useState<string | null>(null);
  const [isConfirmingResetIndex, setIsConfirmingResetIndex] = useState(false);
  const [externalProviders, setExternalProviders] = useState<
    ExternalProviderConfig[]
  >([]);
  const [modelListNonce, setModelListNonce] = useState(0);
  const knowledgeBasePickerRequest = useRef(0);
  const isScanningRef = useRef(false);
  const watcherRefreshInProgress = useRef(false);
  const watcherRefreshPending = useRef(false);
  const refreshWatchedIndexRef = useRef<() => Promise<void>>(async () => {});

  const syncIndexWatcher = useCallback(async (folders: string[]) => {
    try {
      await invoke("watch_index_folders", { folders });
    } catch (error) {
      console.error("Could not update file watching:", error);
      setIndexError(
        `File watching could not be updated: ${
          error instanceof Error ? error.message : String(error)
        }`
      );
    }
  }, []);

  const handleFoldersProcessed = useCallback(
    async (folders: string[]) => {
      if (folders.length === 0) return;

      await completeScannedFolderScan(folders);
      const savedFolders = await getIndexedFolders();
      const pendingFolders = new Set(await getPendingFolderScans());
      setSelectedFolders(savedFolders);
      setIndexedFiles(await getSavedFiles());
      await syncIndexWatcher(
        savedFolders
          .filter((folder) => !pendingFolders.has(folder.path))
          .map((folder) => folder.path)
      );
    },
    [syncIndexWatcher]
  );

  const refreshWatchedIndex = useCallback(async () => {
    if (isScanningRef.current) return;
    if (watcherRefreshInProgress.current) {
      watcherRefreshPending.current = true;
      return;
    }

    watcherRefreshInProgress.current = true;
    isScanningRef.current = true;
    setIsScanning(true);
    try {
      do {
        watcherRefreshPending.current = false;
        const allFolders = await getIndexedFolders();
        const pendingFolders = new Set(await getPendingFolderScans());
        const foldersToScan = allFolders
          .filter((folder) => !pendingFolders.has(folder.path))
          .map((folder) => folder.path);
        if (foldersToScan.length === 0) break;

        const extractContentPaths = await getAllKnowledgeBaseFilePaths();
        const result = await invoke<ScanResult>("refresh_folders", {
          folders: foldersToScan,
          pendingFolders: [...pendingFolders],
          extractContentPaths,
        });
        const retainedPendingFolders = allFolders
          .filter((folder) => pendingFolders.has(folder.path))
          .map((folder) => folder.path);
        const retainedFolderPaths = new Set([
          ...result.folders,
          ...retainedPendingFolders,
        ]);
        await replaceIndex(
          allFolders
            .map((folder) => folder.path)
            .filter((folder) => retainedFolderPaths.has(folder)),
          result.files,
          result.contents
        );

        setSelectedFolders(await getIndexedFolders());
        setIndexedFiles(result.files);
        setIndexError(null);
        setIndexNotice(
          getScanNotice(result) ?? "Files updated automatically."
        );
        if (result.folders.join("\0") !== foldersToScan.join("\0")) {
          await syncIndexWatcher(result.folders);
        }

        try {
          setKnowledgeBases(await getKnowledgeBases());
        } catch (error) {
          console.error("Could not refresh knowledge-base counts:", error);
        }
      } while (watcherRefreshPending.current);
    } catch (error) {
      console.error("Automatic file re-index failed:", error);
      setIndexError(
        `Automatic file re-index failed: ${
          error instanceof Error ? error.message : String(error)
        }`
      );
    } finally {
      watcherRefreshInProgress.current = false;
      isScanningRef.current = false;
      setIsScanning(false);
    }
  }, [syncIndexWatcher]);
  refreshWatchedIndexRef.current = refreshWatchedIndex;

  const pageTitles: Record<Page, string> = {
    chat: "AI Chat",
    agent: "Coding Agent",
    search: "File Search",
    library: "Knowledge Base",
    graph: "Knowledge Graph",
    settings: "Settings",
  };

  /**
   * Reads the persisted index from SQLite. This is what makes the index survive
   * restarts: no scan is run on startup, the stored rows are simply displayed.
   */
  const loadIndex = useCallback(async () => {
    try {
      // Rebuilds the full-text index once per schema change so databases created
      // before FTS5 existed become searchable. Awaited before reading, since it
      // is a write and reads must not observe a half-rebuilt index.
      await migrateIndex();

      // Sequential, not Promise.all: each read may be served by a different
      // pooled connection, and this keeps counts consistent with the rows.
      const folders = await getIndexedFolders();
      const files = await getSavedFiles();
      const pendingFolders = new Set(await getPendingFolderScans());

      setSelectedFolders(folders);
      setIndexedFiles(files);
      setIndexError(null);
      await syncIndexWatcher(
        folders
          .filter((folder) => !pendingFolders.has(folder.path))
          .map((folder) => folder.path)
      );
    } catch (error) {
      console.error("Could not load local index:", error);
      setIndexError(
        `Could not load the saved file index: ${
          error instanceof Error ? error.message : String(error)
        }`
      );
    } finally {
      setIsLoadingIndex(false);
    }
  }, [syncIndexWatcher]);

  useEffect(() => {
    let timer: number | undefined;
    let stopped = false;
    let unlistenChanges: (() => void) | undefined;
    let unlistenErrors: (() => void) | undefined;

    const scheduleRefresh = () => {
      if (timer !== undefined) window.clearTimeout(timer);
      timer = window.setTimeout(() => {
        if (isScanningRef.current) {
          scheduleRefresh();
          return;
        }
        void refreshWatchedIndexRef.current();
      }, 700);
    };

    void listen("index-changed", scheduleRefresh)
      .then((unlisten) => {
        if (stopped) unlisten();
        else unlistenChanges = unlisten;
      })
      .catch((error: unknown) => {
        setIndexError(
          `Could not listen for file changes: ${
            error instanceof Error ? error.message : String(error)
          }`
        );
      });

    void listen<string>("index-watch-error", (event) => {
      setIndexError(`File watcher error: ${event.payload}`);
    })
      .then((unlisten) => {
        if (stopped) unlisten();
        else unlistenErrors = unlisten;
      })
      .catch((error: unknown) => {
        setIndexError(
          `Could not listen for file-watcher errors: ${
            error instanceof Error ? error.message : String(error)
          }`
        );
      });

    return () => {
      stopped = true;
      if (timer !== undefined) window.clearTimeout(timer);
      unlistenChanges?.();
      unlistenErrors?.();
    };
  }, []);

  useEffect(() => {
    void loadIndex();
  }, [loadIndex]);

  useEffect(() => {
    if (page !== "search") return;

    let cancelled = false;
    setIsLoadingKnowledgeBases(true);
    setKnowledgeBaseLoadError(null);
    getKnowledgeBases()
      .then((bases) => {
        if (!cancelled) setKnowledgeBases(bases);
      })
      .catch((error: unknown) => {
        if (!cancelled) {
          const message =
            error instanceof Error ? error.message : String(error);
          setKnowledgeBases([]);
          setKnowledgeBaseLoadError(message);
          setIndexError(
            `Could not load knowledge bases: ${message}`
          );
        }
      })
      .finally(() => {
        if (!cancelled) setIsLoadingKnowledgeBases(false);
      });

    return () => {
      cancelled = true;
    };
  }, [page]);

  const refreshStorageStats = useCallback(async () => {
    setIsLoadingStorage(true);
    setStorageError(null);
    try {
      const stats = await getStorageStats();
      setStorageStats(stats);
    } catch (error) {
      setStorageError(
        `Could not inspect local storage: ${
          error instanceof Error ? error.message : String(error)
        }`
      );
    } finally {
      setIsLoadingStorage(false);
    }
  }, []);

  useEffect(() => {
    if (page !== "settings") {
      setIsConfirmingResetIndex(false);
      return;
    }
    setStorageNotice(null);
    void refreshStorageStats();
  }, [page, refreshStorageStats]);

  // The privacy badge reflects whether any external API providers are
  // configured, so the list is read once here rather than only when the
  // settings page opens.
  useEffect(() => {
    let cancelled = false;

    void listExternalProviders()
      .then((providers) => {
        if (!cancelled) setExternalProviders(providers);
      })
      .catch(() => {
        // A missing config is not an error worth showing; the badge simply
        // stays on "Disabled".
        if (!cancelled) setExternalProviders([]);
      });

    return () => {
      cancelled = true;
    };
  }, []);

  useEffect(() => {
    if (page === "search") return;
    knowledgeBasePickerRequest.current += 1;
    setKnowledgeBasePickerPath(null);
    setKnowledgeBasePickerOrigin(null);
    setIsLoadingFileMemberships(false);
  }, [page]);

  useEffect(() => {
    if (!knowledgeBasePickerPath || isLoadingKnowledgeBases) return;

    let cancelled = false;
    const requestId = ++knowledgeBasePickerRequest.current;
    setFileMembershipError(null);
    setIsLoadingFileMemberships(true);
    getKnowledgeBaseIdsForFile(knowledgeBasePickerPath)
      .then((ids) => {
        if (!cancelled && requestId === knowledgeBasePickerRequest.current) {
          setFileKnowledgeBaseIds(new Set(ids));
        }
      })
      .catch((error: unknown) => {
        if (!cancelled && requestId === knowledgeBasePickerRequest.current) {
          setFileMembershipError(
            error instanceof Error ? error.message : String(error)
          );
          setIndexError(
            `Could not check knowledge-base sources: ${
              error instanceof Error ? error.message : String(error)
            }`
          );
        }
      })
      .finally(() => {
        if (!cancelled && requestId === knowledgeBasePickerRequest.current) {
          setIsLoadingFileMemberships(false);
        }
      });

    return () => {
      cancelled = true;
      knowledgeBasePickerRequest.current += 1;
    };
  }, [knowledgeBasePickerPath, isLoadingKnowledgeBases]);

  async function addFolder() {
    let selected: string | string[] | null = null;

    try {
      selected = await open({
        directory: true,
        multiple: true,
        title: "Choose folders to register",
      });
    } catch (error) {
      setIndexError(
        `Could not open the folder picker: ${
          error instanceof Error ? error.message : String(error)
        }`
      );
      return;
    }

    if (!selected) {
      return;
    }

    const picked = Array.isArray(selected) ? selected : [selected];
    const existing = new Set(selectedFolders.map((folder) => folder.path));
    const newFolders = picked.filter((folder) => !existing.has(folder));
    const nextFolderPaths = [
      ...selectedFolders.map((folder) => folder.path),
      ...newFolders,
    ];

    if (newFolders.length === 0) {
      setIndexNotice("That folder is already registered.");
      return;
    }

    closeKnowledgeBasePicker();
    setIndexError(null);
    setIndexNotice(null);
    isScanningRef.current = true;
    setIsScanning(true);

    try {
      await registerFolders(nextFolderPaths, newFolders);
      setSelectedFolders(await getIndexedFolders());
      const pendingFolders = new Set(await getPendingFolderScans());
      await syncIndexWatcher(
        nextFolderPaths.filter((folder) => !pendingFolders.has(folder))
      );
      const { summary } = await scanAndPersistFolders(newFolders, false);
      await completeFolderMetadataScan(summary.folders);
      setIndexedFiles(await getSavedFiles());
      setSelectedFolders(await getIndexedFolders());
      const scanNotices = [
        `Folder added. Indexed metadata for ${summary.file_count} file${
          summary.file_count === 1 ? "" : "s"
        }; select files from a knowledge base to extract text.`
      ];
      if (summary.truncated) {
        scanNotices.push("The scan reached its 10,000-file limit.");
      }
      if (summary.skipped.length > 0) {
        scanNotices.push(
          `${summary.skipped.length} folder${
            summary.skipped.length === 1 ? "" : "s"
          } could not be read and ${
            summary.skipped.length === 1 ? "was" : "were"
          } skipped.`
        );
      }
      setIndexNotice(scanNotices.join(" "));
    } catch (error) {
      console.error("Could not add folder:", error);
      await loadIndex();
      setIndexError(
        `Could not index folder metadata: ${
          error instanceof Error ? error.message : String(error)
        }`
      );
    } finally {
      isScanningRef.current = false;
      setIsScanning(false);
    }
  }

  async function handleOpenFile(path: string) {
    setIndexError(null);
    setIndexNotice(null);

    try {
      await invoke("open_indexed_file", { path });
    } catch (error) {
      console.error("Could not open indexed file:", error);
      setIndexError(
        `Could not open file: ${
          error instanceof Error ? error.message : String(error)
        }`
      );
    }
  }

  async function handleOpenExternalLink(url: string) {
    setAboutError(null);
    try {
      await openUrl(url);
    } catch (error) {
      console.error("Could not open external link:", error);
      setAboutError(
        `Could not open link: ${
          error instanceof Error ? error.message : String(error)
        }`
      );
    }
  }

  async function handleClearEmbeddings() {
    if (storageActionBusy || isScanning) return;
    setStorageActionBusy("embeddings");
    setStorageError(null);
    setStorageNotice(null);
    try {
      await clearEmbeddingCache();
      const next = await compactStorage();
      setStorageStats(next);
      setStorageNotice(
        "Cleared cached semantic embeddings and compacted the database."
      );
    } catch (error) {
      setStorageError(
        `Could not clear embeddings: ${
          error instanceof Error ? error.message : String(error)
        }`
      );
    } finally {
      setStorageActionBusy(null);
    }
  }

  async function handleClearChunks() {
    if (storageActionBusy || isScanning) return;
    setStorageActionBusy("chunks");
    setStorageError(null);
    setStorageNotice(null);
    try {
      await clearChunkCache();
      const next = await compactStorage();
      setStorageStats(next);
      setStorageNotice(
        "Cleared cached RAG passages and embeddings. They rebuild automatically on next KB chat."
      );
    } catch (error) {
      setStorageError(
        `Could not clear RAG chunk cache: ${
          error instanceof Error ? error.message : String(error)
        }`
      );
    } finally {
      setStorageActionBusy(null);
    }
  }

  async function handleClearGraph() {
    if (storageActionBusy || isScanning) return;
    setStorageActionBusy("graph");
    setStorageError(null);
    setStorageNotice(null);
    try {
      await clearGraphCache();
      const next = await compactStorage();
      setStorageStats(next);
      setStorageNotice(
        "Cleared Knowledge Graph nodes and edges. They regenerate automatically when opened."
      );
    } catch (error) {
      setStorageError(
        `Could not clear Knowledge Graph cache: ${
          error instanceof Error ? error.message : String(error)
        }`
      );
    } finally {
      setStorageActionBusy(null);
    }
  }

  async function handleCompactStorage() {
    if (storageActionBusy || isScanning) return;
    setStorageActionBusy("compact");
    setStorageError(null);
    setStorageNotice(null);
    try {
      const next = await compactStorage();
      setStorageStats(next);
      setStorageNotice(
        `Database compacted (${formatBytes(next.dbFileBytes)} on disk).`
      );
    } catch (error) {
      setStorageError(
        `Could not compact database: ${
          error instanceof Error ? error.message : String(error)
        }`
      );
    } finally {
      setStorageActionBusy(null);
    }
  }

  async function handleResetLocalData() {
    if (storageActionBusy || isScanning) return;
    setStorageActionBusy("reset");
    setStorageError(null);
    setStorageNotice(null);
    try {
      const next = await resetAllLocalData();
      setStorageStats(next);
      setIndexedFiles([]);
      setSelectedFolders([]);
      setKnowledgeBases([]);
      setSearchResults([]);
      setSearchResultCount(null);
      setIsConfirmingResetIndex(false);
      await syncIndexWatcher([]);
      setStorageNotice(
        "Cleared all indexed folders, files, knowledge bases, and caches. Original files on disk were not touched."
      );
    } catch (error) {
      setStorageError(
        `Could not reset local index: ${
          error instanceof Error ? error.message : String(error)
        }`
      );
    } finally {
      setStorageActionBusy(null);
    }
  }

  function closeKnowledgeBasePicker() {
    knowledgeBasePickerRequest.current += 1;
    setKnowledgeBasePickerPath(null);
    setKnowledgeBasePickerOrigin(null);
    setFileKnowledgeBaseIds(new Set());
    setFileMembershipError(null);
    setIsLoadingFileMemberships(false);
  }

  function toggleKnowledgeBasePicker(
    filePath: string,
    origin: FilePickerOrigin
  ) {
    if (
      knowledgeBasePickerPath === filePath &&
      knowledgeBasePickerOrigin === origin
    ) {
      closeKnowledgeBasePicker();
      return;
    }

    const sameFile = knowledgeBasePickerPath === filePath;
    setIndexError(null);
    setKnowledgeBasePickerPath(filePath);
    setKnowledgeBasePickerOrigin(origin);
    if (!sameFile) {
      setFileKnowledgeBaseIds(new Set());
      setFileMembershipError(null);
    }
  }

  async function handleAddFileToKnowledgeBase(
    file: IndexedFile,
    knowledgeBase: KnowledgeBase
  ) {
    if (
      savingKnowledgeBaseFilePath ||
      fileKnowledgeBaseIds.has(knowledgeBase.id) ||
      isScanning
    ) {
      return;
    }

    setSavingKnowledgeBaseFilePath(file.path);
    setIndexError(null);
    setIndexNotice(null);
    try {
      await addKnowledgeBaseFiles(knowledgeBase.id, [file.path]);
      setFileKnowledgeBaseIds((current) =>
        new Set(current).add(knowledgeBase.id)
      );
      setKnowledgeBases((current) =>
        current.map((base) =>
          base.id === knowledgeBase.id
            ? { ...base, fileCount: base.fileCount + 1 }
            : base
        )
      );
      setIndexNotice(`Added “${file.name}” to “${knowledgeBase.name}”.`);
    } catch (error) {
      setIndexError(
        `Could not add ${file.name} to ${knowledgeBase.name}: ${
          error instanceof Error ? error.message : String(error)
        }`
      );
    } finally {
      setSavingKnowledgeBaseFilePath(null);
    }
  }

  function renderKnowledgeBasePicker(
    file: IndexedFile,
    origin: FilePickerOrigin
  ) {
    const isOpen =
      knowledgeBasePickerPath === file.path &&
      knowledgeBasePickerOrigin === origin;

    return (
      <>
        <button
          className="icon-button tree-file-add"
          disabled={isScanning || Boolean(savingKnowledgeBaseFilePath)}
          title={`Add ${file.name} to a knowledge base`}
          aria-label={`Add ${file.name} to a knowledge base`}
          aria-expanded={isOpen}
          type="button"
          onClick={() => toggleKnowledgeBasePicker(file.path, origin)}
        >
          <Plus size={14} />
        </button>
        {isOpen && (
          <div
            className="file-kb-menu"
            role="group"
            aria-label={`Add ${file.name} to a knowledge base`}
          >
            <div className="file-kb-menu-heading">
              <strong>Add to knowledge base</strong>
              <button
                className="icon-button"
                title="Close"
                aria-label="Close knowledge-base picker"
                type="button"
                onClick={closeKnowledgeBasePicker}
              >
                <X size={13} />
              </button>
            </div>
            {isLoadingKnowledgeBases || isLoadingFileMemberships ? (
              <p className="file-kb-menu-empty">Loading knowledge bases...</p>
            ) : knowledgeBaseLoadError ? (
              <p className="file-kb-menu-empty" role="alert">
                Could not load knowledge bases. Leave and return to File
                Search to retry.
              </p>
            ) : fileMembershipError ? (
              <p className="file-kb-menu-empty" role="alert">
                Could not check existing sources. Close and reopen to try again.
              </p>
            ) : knowledgeBases.length === 0 ? (
              <div className="file-kb-menu-empty">
                <span>No knowledge bases yet.</span>
                <button
                  className="file-kb-create"
                  type="button"
                  onClick={() => setPage("library")}
                >
                  Create a knowledge base
                </button>
              </div>
            ) : (
              <div className="file-kb-options">
                {knowledgeBases.map((knowledgeBase) => {
                  const alreadyAdded = fileKnowledgeBaseIds.has(
                    knowledgeBase.id
                  );
                  const isSaving = savingKnowledgeBaseFilePath === file.path;
                  return (
                    <button
                      className="file-kb-option"
                      disabled={
                        isScanning ||
                        alreadyAdded ||
                        Boolean(savingKnowledgeBaseFilePath)
                      }
                      key={knowledgeBase.id}
                      type="button"
                      onClick={() =>
                        void handleAddFileToKnowledgeBase(file, knowledgeBase)
                      }
                    >
                      <span>{knowledgeBase.name}</span>
                      <small>
                        {alreadyAdded ? (
                          <>
                            <Check size={12} />
                            Added
                          </>
                        ) : isSaving ? (
                          "Adding..."
                        ) : (
                          `${knowledgeBase.fileCount} source${
                            knowledgeBase.fileCount === 1 ? "" : "s"
                          }`
                        )}
                      </small>
                    </button>
                  );
                })}
              </div>
            )}
          </div>
        )}
      </>
    );
  }

  async function handleRemoveFolder(folderPath: string) {
    closeKnowledgeBasePicker();
    const nextFolderPaths = selectedFolders
      .map((folder) => folder.path)
      .filter((path) => path !== folderPath);

    setIndexError(null);
    setIndexNotice(null);

    try {
      // Folders no longer indexed, so their files must go too.
      await removeFolder(folderPath);

      if (nextFolderPaths.length === 0) {
        setIndexedFiles([]);
        setSelectedFolders([]);
        await syncIndexWatcher([]);
        return;
      }

      // Rescan the remaining folders from scratch; this is the only way to know
      // whether files were added or removed on disk since the last scan.
      isScanningRef.current = true;
      setIsScanning(true);
      const pendingFolders = new Set(await getPendingFolderScans());
      const foldersToScan = nextFolderPaths.filter(
        (path) => !pendingFolders.has(path)
      );
      if (foldersToScan.length === 0) {
        setSelectedFolders(await getIndexedFolders());
        await syncIndexWatcher([]);
        return;
      }

      const extractContentPaths = await getAllKnowledgeBaseFilePaths();
      const result = await invoke<ScanResult>("refresh_folders", {
        folders: foldersToScan,
        pendingFolders: [...pendingFolders],
        extractContentPaths,
      });

      const retainedPendingFolders = nextFolderPaths.filter((path) =>
        pendingFolders.has(path)
      );
      await replaceIndex(
        [...result.folders, ...retainedPendingFolders],
        result.files,
        result.contents
      );

      setIndexedFiles(result.files);
      setSelectedFolders(await getIndexedFolders());
      await syncIndexWatcher(result.folders);
      setIndexNotice(getScanNotice(result));
    } catch (error) {
      console.error("Could not remove folder:", error);
      setIndexError(
        `Could not remove this folder from the index: ${
          error instanceof Error ? error.message : String(error)
        }`
      );
      // Re-read the database so the UI reflects what is actually persisted.
      await loadIndex();
    } finally {
      isScanningRef.current = false;
      setIsScanning(false);
    }
  }

  /**
   * Runs the full-text search whenever the query changes.
   *
   * Debounced so typing does not fire a query per keystroke, and guarded with a
   * cancellation flag so a slow earlier query cannot overwrite a newer result.
   */
  useEffect(() => {
    const trimmed = searchQuery.trim();

    if (!trimmed) {
      // Idle view. Capped because the index can hold 10,000 files and rendering
      // them all would stall the window.
      setSearchResults(indexedFiles.slice(0, IDLE_FILE_LIMIT));
      setSearchResultCount(null);
      return;
    }

    if (buildMatchQuery(trimmed) === null) {
      // Nothing but operator characters, e.g. "*" or "-": not a real query.
      setSearchResults([]);
      setSearchResultCount(0);
      return;
    }

    let cancelled = false;

    const timer = window.setTimeout(() => {
      searchFiles(trimmed, SEARCH_RESULT_LIMIT)
        .then(({ hits, total }) => {
          if (!cancelled) {
            setSearchResults(hits);
            setSearchResultCount(total);
          }
        })
        .catch((error: unknown) => {
          if (!cancelled) {
            console.error("Search failed:", error);
            setIndexError(
              `Search failed: ${
                error instanceof Error ? error.message : String(error)
              }`
            );
          }
        });
    }, 120);

    return () => {
      cancelled = true;
      window.clearTimeout(timer);
    };
  }, [searchQuery, indexedFiles]);

  const normalizedQuery = searchQuery.trim();
  const folderTree = useMemo(
    () => buildFolderTree(selectedFolders, indexedFiles),
    [selectedFolders, indexedFiles]
  );
  let renderedTreeFileCount = 0;

  function toggleFolder(folderPath: string) {
    setExpandedFolders((current) => {
      const next = new Set(current);
      if (next.has(folderPath)) {
        next.delete(folderPath);
      } else {
        next.add(folderPath);
      }
      return next;
    });
  }

  function renderFolder(node: FolderTreeNode, depth = 0) {
    const isExpanded = expandedFolders.has(node.path);
    const visibleFiles = isExpanded
      ? node.files.slice(
          0,
          Math.max(0, IDLE_FILE_LIMIT - renderedTreeFileCount)
        )
      : [];
    renderedTreeFileCount += visibleFiles.length;

    return (
      <div className="tree-folder" key={node.path}>
        <div
          className="tree-folder-row"
          style={{ paddingLeft: `${depth * 18}px` }}
        >
          <button
            className="tree-folder-toggle"
            aria-expanded={isExpanded}
            onClick={() => toggleFolder(node.path)}
            title={depth === 0 ? node.path : node.name}
          >
            <ChevronRight
              className={`tree-chevron ${isExpanded ? "expanded" : ""}`}
              size={15}
            />
            {isExpanded ? <FolderOpen size={17} /> : <Folder size={17} />}
            <span>{depth === 0 ? node.path : node.name}</span>
            <small>
              {node.fileCount} file{node.fileCount === 1 ? "" : "s"}
            </small>
          </button>
          {depth === 0 && (
            <button
              className="icon-button folder-remove"
              title="Remove from index"
              disabled={isScanning}
              onClick={() => handleRemoveFolder(node.path)}
            >
              <X size={15} />
            </button>
          )}
        </div>

        {isExpanded && (
          <div className="tree-children">
            {node.directories.map((directory) =>
              renderFolder(directory, depth + 1)
            )}
            {visibleFiles.map((file) => (
              <div
                className="tree-file-entry"
                key={file.path}
                style={{ paddingLeft: `${(depth + 1) * 18 + 15}px` }}
              >
                <div className="tree-file" title={file.path}>
                  <FileText size={15} />
                  <span>{file.name}</span>
                  <small>
                    {file.size < 1024
                      ? `${file.size} B`
                      : file.size < 1024 * 1024
                      ? `${(file.size / 1024).toFixed(1)} KB`
                      : `${(file.size / (1024 * 1024)).toFixed(1)} MB`}
                  </small>
                  {renderKnowledgeBasePicker(file, "tree")}
                  <button
                    className="icon-button tree-file-open"
                    title={`Open ${file.name}`}
                    aria-label={`Open ${file.name}`}
                    onClick={() => void handleOpenFile(file.path)}
                  >
                    <ExternalLink size={14} />
                  </button>
                </div>
              </div>
            ))}
          </div>
        )}
      </div>
    );
  }

  return (
    <div className="app-shell">
      {sidebarOpen && (
        <aside className="sidebar">
          <div className="brand">
            <div className="brand-icon">
              <Sparkles size={19} />
            </div>
            <span>ORBIT</span>
          </div>

          <button
            className="new-chat"
            onClick={() => {
              setPage("chat");
              setChatResetVersion((version) => version + 1);
            }}
          >
            <Plus size={17} />
            <span>New conversation</span>
          </button>

          <div className="nav-label">WORKSPACE</div>

          <nav className="navigation">
            {navigation.map((item) => {
              const Icon = item.icon;

              return (
                <button
                  key={item.id}
                  className={`nav-item ${
                    page === item.id ? "active" : ""
                  }`}
                  onClick={() => setPage(item.id)}
                >
                  <Icon size={17} />
                  <span>{item.label}</span>
                </button>
              );
            })}
          </nav>

          <div className="sidebar-bottom">
            <div className="sidebar-local-banner">
              <div className="sidebar-local-banner-header">
                <ShieldCheck size={13} />
                <span>Local-first</span>
              </div>
              <p className="sidebar-local-banner-text">
                Files &amp; chat stay on-device.{" "}
                {externalProviders.length > 0
                  ? "Cloud AI enabled for Coding Agent only."
                  : "Optional cloud AI for Coding Agent only."}
              </p>
              <button
                type="button"
                className="sidebar-local-banner-action"
                onClick={() => setPage("settings")}
              >
                <span>
                  {externalProviders.length > 0
                    ? "Manage cloud providers"
                    : "Add cloud provider"}
                </span>
                <ChevronRight size={12} />
              </button>
            </div>

            <button
              className={`nav-item ${
                page === "settings" ? "active" : ""
              }`}
              onClick={() => setPage("settings")}
            >
              <Settings size={17} />
              <span>Settings</span>
            </button>

            <div className="sidebar-footer">
              <span>ORBIT</span>
              <span>v0.1.6 · Preview</span>
            </div>
          </div>
        </aside>
      )}

      <main className="main-area">
        <header className="topbar">
          <button
            className="icon-button"
            onClick={() => setSidebarOpen(!sidebarOpen)}
            title="Toggle sidebar"
          >
            <PanelLeftClose size={18} />
          </button>

          <div className="breadcrumb">
            <span>ORBIT</span>
            <span className="breadcrumb-separator">/</span>
            <strong>{pageTitles[page]}</strong>
          </div>

          <div className="topbar-right">
            <div
              className="model-indicator"
              data-ready={ollamaReady}
              title={ollamaReady ? "Ollama ready" : "Ollama offline or connecting"}
            >
              <span className="model-dot" />
              Ollama · local
            </div>
          </div>
        </header>

        <ChatPage
          active={page === "chat"}
          resetVersion={chatResetVersion}
          pendingSeed={pendingChatSeed}
          onOllamaReadyChange={setOllamaReady}
        />

        <GraphPage
          active={page === "graph"}
          requestedScope={requestedGraphScope}
          onAskAboutNode={(knowledgeBaseId, prompt) => {
            setPendingChatSeed({
              knowledgeBaseId,
              prompt,
              nonce: Date.now(),
            });
            setPage("chat");
          }}
        />

        <AgentPage
          active={page === "agent"}
          modelListNonce={modelListNonce}
        />

        {page === "search" && (
          <section className="page-content">
            <div className="page-heading">
              <h1>File Search</h1>
              <p>Search files inside your selected folders.</p>
            </div>

            <div className="search-box">
              <Search size={19} />
              <input
                value={searchQuery}
                onChange={(e) => setSearchQuery(e.target.value)}
                placeholder="Search filenames, paths, or file contents..."
              />
            </div>

            <div className="folder-list">
              <div className="index-summary">
                <span>
                  {isScanning
                    ? "Scanning folders..."
                    : isLoadingIndex
                    ? "Loading saved index..."
                    : normalizedQuery
                    ? searchResultCount === null
                      ? "Searching..."
                      : `${searchResultCount} match${
                          searchResultCount === 1 ? "" : "es"
                        } for “${normalizedQuery}” · ranked by relevance`
                    : `${indexedFiles.length} files indexed in ${selectedFolders.length} folder${
                        selectedFolders.length === 1 ? "" : "s"
                      }`}
                </span>

                <button
                  className="primary-button"
                  onClick={addFolder}
                  disabled={isScanning}
                >
                  <Plus size={16} />
                  Add folder
                </button>
              </div>

              {indexError && (
                <p className="index-error" role="alert">
                  {indexError}
                </p>
              )}

              {indexNotice && (
                <p className="index-notice" role="status">
                  {indexNotice}
                </p>
              )}

              {folderTree.map((folder) => renderFolder(folder))}

              {renderedTreeFileCount >= IDLE_FILE_LIMIT &&
                indexedFiles.length > IDLE_FILE_LIMIT && (
                  <p className="index-empty">
                    Showing up to {IDLE_FILE_LIMIT} files in expanded folders.
                    Search to find the rest.
                  </p>
                )}

              {!isLoadingIndex &&
                selectedFolders.length === 0 &&
                !isScanning && (
                  <div className="empty-state">
                    <FolderOpen size={28} />
                  <h3>No folders added yet</h3>
                  <p>
                    Add a folder here, then scan it from a knowledge base to
                    index its files.
                  </p>
                  </div>
                )}

              {!isLoadingIndex &&
                indexedFiles.length > 0 &&
                searchResults.length === 0 && (
                  <p className="index-empty">
                    No indexed files match “{searchQuery.trim()}”.
                  </p>
                )}

              {normalizedQuery && searchResults.map((file) => (
                <div className="file-item" key={file.path}>
                  <div className="file-icon">
                    <span>
                      {file.extension
                        ? file.extension.toUpperCase().slice(0, 4)
                        : "FILE"}
                    </span>
                  </div>

                  <div className="file-details">
                    <strong>{file.name}</strong>
                    <small>{file.path}</small>
                    {file.excerpt && (
                      <small className="file-excerpt">{file.excerpt}</small>
                    )}
                  </div>

                  <span className="file-size">
                    {file.size < 1024
                      ? `${file.size} B`
                      : file.size < 1024 * 1024
                      ? `${(file.size / 1024).toFixed(1)} KB`
                      : `${(file.size / (1024 * 1024)).toFixed(1)} MB`}
                  </span>
                  {renderKnowledgeBasePicker(file, "results")}
                  <button
                    className="icon-button file-open-button"
                    title={`Open ${file.name}`}
                    aria-label={`Open ${file.name}`}
                    onClick={() => void handleOpenFile(file.path)}
                  >
                    <ExternalLink size={15} />
                  </button>
                </div>
              ))}

              {searchResultCount !== null &&
                searchResultCount > searchResults.length && (
                  <p className="index-empty">
                    Showing the top {searchResults.length} of{" "}
                    {searchResultCount} matches, ranked by relevance. Refine
                    your search to narrow the list.
                  </p>
                )}

              {!normalizedQuery && indexedFiles.length > IDLE_FILE_LIMIT && (
                <p className="index-empty">
                  Showing the first {IDLE_FILE_LIMIT} of {indexedFiles.length}{" "}
                  files. Search to find anything in the index.
                </p>
              )}
            </div>
          </section>
        )}

        {page === "library" && (
          <KnowledgeBasePage
            indexedFiles={indexedFiles}
            indexedFolders={selectedFolders}
            onFoldersProcessed={handleFoldersProcessed}
            onOpenFullGraph={(knowledgeBaseId) => {
              setRequestedGraphScope({
                scopeId: knowledgeBaseId,
                nonce: Date.now(),
              });
              setPage("graph");
            }}
            onAskAboutNode={(knowledgeBaseId, prompt) => {
              setPendingChatSeed({
                knowledgeBaseId,
                prompt,
                nonce: Date.now(),
              });
              setPage("chat");
            }}
          />
        )}

        {page === "settings" && (
          <section className="page-content">
            <div className="page-heading">
              <h1>Settings</h1>
              <p>Configure your AI workspace.</p>
            </div>

            <div className="settings-section">
              <h3>Appearance</h3>
              <p>Adjust the interface and reading font size across ORBIT.</p>
              <div className="setting-row setting-row-align-center">
                <span>Font size</span>
                <div
                  className="font-size-options"
                  role="group"
                  aria-label="Font size"
                >
                  {FONT_SCALE_OPTIONS.map((option) => (
                    <button
                      key={option.value}
                      type="button"
                      className={`font-size-option ${
                        fontScale === option.value ? "active" : ""
                      }`}
                      aria-pressed={fontScale === option.value}
                      onClick={() => setFontScale(option.value)}
                    >
                      {option.label}
                    </button>
                  ))}
                </div>
              </div>
            </div>

            <div className="settings-section">
              <div className="storage-heading">
                <div>
                  <h3>Storage Management</h3>
                  <p>
                    Inspect and clean local SQLite caches, extracted text, RAG
                    passages, and vector embeddings. Original files on disk are
                    never deleted.
                  </p>
                </div>
                <button
                  className="icon-button"
                  disabled={isLoadingStorage || Boolean(storageActionBusy)}
                  onClick={() => void refreshStorageStats()}
                  title="Refresh storage stats"
                  aria-label="Refresh storage stats"
                  type="button"
                >
                  <RefreshCw
                    className={isLoadingStorage ? "is-spinning" : ""}
                    size={15}
                  />
                </button>
              </div>

              {storageError && (
                <p className="settings-error" role="alert">
                  {storageError}
                </p>
              )}
              {storageNotice && (
                <p className="storage-notice" role="status">
                  {storageNotice}
                </p>
              )}

              <div className="storage-cards">
                <div className="storage-card">
                  <span>Database on disk</span>
                  <strong>
                    {storageStats
                      ? formatBytes(storageStats.dbFileBytes)
                      : isLoadingStorage
                      ? "Calculating..."
                      : "—"}
                  </strong>
                  <small title={storageStats?.dbPath ?? ""}>
                    {storageStats?.dbPath || "sqlite:orbit.db"}
                  </small>
                </div>
                <div className="storage-card">
                  <span>Indexed files & text</span>
                  <strong>
                    {storageStats
                      ? `${storageStats.fileCount.toLocaleString()} files`
                      : "—"}
                  </strong>
                  <small>
                    {storageStats
                      ? `${storageStats.folderCount} folder${
                          storageStats.folderCount === 1 ? "" : "s"
                        } · ${formatBytes(storageStats.extractedTextBytes)} text`
                      : ""}
                  </small>
                </div>
                <div className="storage-card">
                  <span>RAG chunk cache</span>
                  <strong>
                    {storageStats
                      ? `${storageStats.chunkCount.toLocaleString()} chunks`
                      : "—"}
                  </strong>
                  <small>
                    {storageStats
                      ? `${storageStats.knowledgeBaseCount} KB${
                          storageStats.knowledgeBaseCount === 1 ? "" : "s"
                        } · ${formatBytes(storageStats.chunkBytes)}`
                      : ""}
                  </small>
                </div>
                <div className="storage-card">
                  <span>Vector embeddings</span>
                  <strong>
                    {storageStats
                      ? `${storageStats.embeddingCount.toLocaleString()} vectors`
                      : "—"}
                  </strong>
                  <small>
                    {storageStats
                      ? formatBytes(storageStats.embeddingBytes)
                      : ""}
                  </small>
                </div>
                <div className="storage-card">
                  <span>Knowledge Graph</span>
                  <strong>
                    {storageStats
                      ? `${storageStats.graphNodeCount.toLocaleString()} nodes`
                      : "—"}
                  </strong>
                  <small>
                    {storageStats
                      ? `${storageStats.graphEdgeCount.toLocaleString()} connections`
                      : ""}
                  </small>
                </div>
              </div>

              <div className="storage-actions">
                <button
                  className="secondary-button"
                  type="button"
                  disabled={
                    Boolean(storageActionBusy) ||
                    isScanning ||
                    (storageStats?.embeddingCount ?? 0) === 0
                  }
                  onClick={() => void handleClearEmbeddings()}
                >
                  {storageActionBusy === "embeddings"
                    ? "Clearing..."
                    : "Clear embeddings"}
                </button>
                <button
                  className="secondary-button"
                  type="button"
                  disabled={
                    Boolean(storageActionBusy) ||
                    isScanning ||
                    ((storageStats?.chunkCount ?? 0) === 0 &&
                      (storageStats?.embeddingCount ?? 0) === 0)
                  }
                  onClick={() => void handleClearChunks()}
                >
                  {storageActionBusy === "chunks"
                    ? "Clearing..."
                    : "Clear RAG chunk cache"}
                </button>
                <button
                  className="secondary-button"
                  type="button"
                  disabled={
                    Boolean(storageActionBusy) ||
                    isScanning ||
                    ((storageStats?.graphNodeCount ?? 0) === 0 &&
                      (storageStats?.graphEdgeCount ?? 0) === 0)
                  }
                  onClick={() => void handleClearGraph()}
                >
                  {storageActionBusy === "graph"
                    ? "Clearing..."
                    : "Clear graph cache"}
                </button>
                <button
                  className="secondary-button"
                  type="button"
                  disabled={Boolean(storageActionBusy) || isScanning}
                  onClick={() => void handleCompactStorage()}
                >
                  <Database size={14} />
                  {storageActionBusy === "compact"
                    ? "Compacting..."
                    : "Compact database"}
                </button>
                <button
                  className="danger-button"
                  type="button"
                  disabled={
                    Boolean(storageActionBusy) ||
                    isScanning ||
                    ((storageStats?.fileCount ?? 0) === 0 &&
                      (storageStats?.folderCount ?? 0) === 0 &&
                      (storageStats?.knowledgeBaseCount ?? 0) === 0)
                  }
                  onClick={() => setIsConfirmingResetIndex(true)}
                >
                  <Trash2 size={14} />
                  Reset local index
                </button>
              </div>

              {isConfirmingResetIndex && (
                <div
                  className="knowledge-delete-confirm storage-reset-confirm"
                  role="group"
                  aria-labelledby="storage-reset-prompt"
                >
                  <p id="storage-reset-prompt">
                    Clear all indexed folders, extracted file text, knowledge
                    bases, RAG chunks, and embeddings from ORBIT? Your original
                    files on disk will not be touched.
                  </p>
                  <div>
                    <button
                      className="secondary-button"
                      type="button"
                      disabled={Boolean(storageActionBusy)}
                      onClick={() => setIsConfirmingResetIndex(false)}
                    >
                      Cancel
                    </button>
                    <button
                      className="danger-button"
                      type="button"
                      disabled={Boolean(storageActionBusy)}
                      onClick={() => void handleResetLocalData()}
                    >
                      {storageActionBusy === "reset"
                        ? "Resetting..."
                        : "Confirm reset"}
                    </button>
                  </div>
                </div>
              )}
            </div>

            <div className="settings-section">
              <h3>Local AI · Ollama</h3>
              <p>
                Start Ollama and install a model once. ORBIT connects to
                127.0.0.1 only; local inference works offline.
              </p>
              <div className="setting-row">
                <span>Install a model</span>
                <code>ollama pull &lt;model-name&gt;</code>
              </div>
            </div>

            <div className="settings-section">
              <h3>External AI · OpenAI-compatible (Coding Agent only)</h3>
              <ExternalApiSettings
                onChanged={(providers) => {
                  setExternalProviders(providers);
                  // The agent's model list depends on which providers are
                  // available, so it has to be rebuilt when one changes.
                  setModelListNonce((nonce) => nonce + 1);
                }}
              />
            </div>

            <div className="settings-section">
              <h3>Privacy</h3>
              <p>
                {externalProviders.length > 0
                  ? "Files, search, and chat stay local on your machine. External AI is configured for the Coding Agent only and is used only when you select an external model."
                  : "ORBIT is designed for local-first processing. Files, search, and chat stay on your machine; cloud AI is only available if you configure a provider for the Coding Agent."}
              </p>
              <div className="setting-row">
                <span>Files, Search &amp; Chat</span>
                <span className="setting-badge">Local only</span>
              </div>
              <div className="setting-row">
                <span>Cloud AI (Coding Agent)</span>
                {externalProviders.length > 0 ? (
                  <span className="setting-badge setting-badge-active">
                    {externalProviders.length === 1
                      ? `Enabled · ${externalProviders[0].providerId}`
                      : `Enabled · ${externalProviders.length} providers`}
                  </span>
                ) : (
                  <span className="setting-badge">Disabled</span>
                )}
              </div>
            </div>

            <div className="settings-section">
              <h3>Application</h3>
              <div className="setting-row">
                <span>Version</span>
                <span>v0.1.6</span>
              </div>
            </div>

            <div className="settings-section">
              <h3>About ORBIT</h3>
              <p>Created by Avishek Dutta.</p>
              <div className="setting-row">
                <span>Website</span>
                <a
                  href="https://tyroruyk.github.io/"
                  onClick={(event) => {
                    event.preventDefault();
                    void handleOpenExternalLink("https://tyroruyk.github.io/");
                  }}
                >
                  tyroruyk.github.io
                </a>
              </div>
              <div className="setting-row">
                <span>Source code</span>
                <a
                  href="https://github.com/tyroruyk/orbit"
                  onClick={(event) => {
                    event.preventDefault();
                    void handleOpenExternalLink(
                      "https://github.com/tyroruyk/orbit"
                    );
                  }}
                >
                  github.com/tyroruyk/orbit
                </a>
              </div>
              <div className="setting-row">
                <span>Updates</span>
                <div className="setting-update-controls">
                  {updater.status === "up-to-date" && (
                    <span className="setting-update-status">Up to date</span>
                  )}
                  {updater.status === "available" && (
                    <span className="setting-update-status">
                      v{updater.version} available
                    </span>
                  )}
                  {updater.status === "error" && updater.error && (
                    <span className="setting-update-status error">
                      {updater.error}
                    </span>
                  )}
                  <button
                    type="button"
                    className="setting-update-btn"
                    disabled={
                      updater.status === "checking" ||
                      updater.status === "downloading"
                    }
                    onClick={() => void updater.checkForUpdate(true)}
                  >
                    {updater.status === "checking"
                      ? "Checking..."
                      : "Check for updates"}
                  </button>
                </div>
              </div>
              {aboutError && (
                <p className="settings-error" role="alert">
                  {aboutError}
                </p>
              )}
            </div>
          </section>
        )}
      </main>
      <UpdateBanner updater={updater} />
    </div>
  );
}

export default App;
