import { useCallback, useEffect, useRef, useState } from "react";
import ReactMarkdown from "react-markdown";
import remarkGfm from "remark-gfm";
import { getVersion } from "@tauri-apps/api/app";
import { check, type Update } from "@tauri-apps/plugin-updater";
import { relaunch } from "@tauri-apps/plugin-process";
import { AlertCircle, Download, RefreshCw, Sparkles, X } from "lucide-react";

export type UpdateStatus =
  | "idle"
  | "checking"
  | "available"
  | "downloading"
  | "ready"
  | "up-to-date"
  | "error";

export interface UpdaterState {
  currentVersion: string | null;
  status: UpdateStatus;
  version: string | null;
  notes: string | null;
  progress: number | null;
  error: string | null;
  dismissed: boolean;
  checkForUpdate: (manual?: boolean) => Promise<void>;
  installUpdate: () => Promise<void>;
  restartApp: () => Promise<void>;
  dismiss: () => void;
}

export function useUpdater(): UpdaterState {
  const [currentVersion, setCurrentVersion] = useState<string | null>(null);
  const [status, setStatus] = useState<UpdateStatus>("idle");
  const [version, setVersion] = useState<string | null>(null);
  const [notes, setNotes] = useState<string | null>(null);
  const [progress, setProgress] = useState<number | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [dismissed, setDismissed] = useState(false);
  const updateRef = useRef<Update | null>(null);
  const statusRef = useRef<UpdateStatus>("idle");
  statusRef.current = status;

  useEffect(() => {
    let cancelled = false;
    getVersion()
      .then((v) => {
        if (!cancelled) setCurrentVersion(v);
      })
      .catch(() => {});
    return () => {
      cancelled = true;
    };
  }, []);

  const checkForUpdate = useCallback(async (manual = false) => {
    if (
      statusRef.current === "checking" ||
      statusRef.current === "downloading"
    ) {
      return;
    }

    setStatus("checking");
    setError(null);
    if (manual) {
      setDismissed(false);
    }

    try {
      const update = await check();
      if (update) {
        updateRef.current = update;
        setVersion(update.version);
        setNotes(update.body?.trim() || null);
        setStatus("available");
      } else {
        updateRef.current = null;
        setVersion(null);
        setNotes(null);
        setStatus(manual ? "up-to-date" : "idle");
      }
    } catch (err) {
      if (manual) {
        const message =
          err instanceof Error
            ? err.message
            : typeof err === "string"
              ? err
              : "Could not check for updates.";
        setError(message);
        setStatus("error");
      } else {
        // Silently ignore background check failures (e.g. offline or dev mode).
        setStatus("idle");
      }
    }
  }, []);

  const installUpdate = useCallback(async () => {
    const update = updateRef.current;
    if (!update || statusRef.current === "downloading") return;

    setStatus("downloading");
    setProgress(0);
    setError(null);

    let downloaded = 0;
    let total = 0;

    try {
      await update.downloadAndInstall((event) => {
        if (event.event === "Started") {
          total = event.data.contentLength ?? 0;
          downloaded = 0;
          setProgress(total > 0 ? 0 : null);
        } else if (event.event === "Progress") {
          downloaded += event.data.chunkLength;
          if (total > 0) {
            setProgress(Math.min(100, Math.round((downloaded / total) * 100)));
          }
        } else if (event.event === "Finished") {
          setProgress(100);
        }
      });
      setStatus("ready");
    } catch (err) {
      const message =
        err instanceof Error
          ? err.message
          : typeof err === "string"
            ? err
            : "Update install failed.";
      setError(message);
      setStatus("error");
    }
  }, []);

  const restartApp = useCallback(async () => {
    try {
      await relaunch();
    } catch (err) {
      const message =
        err instanceof Error
          ? err.message
          : typeof err === "string"
            ? err
            : "Could not restart application.";
      setError(message);
      setStatus("error");
    }
  }, []);

  const dismiss = useCallback(() => {
    setDismissed(true);
  }, []);

  useEffect(() => {
    // Delay startup check slightly so it doesn't compete with initial app load.
    const timer = window.setTimeout(() => {
      void checkForUpdate(false);
    }, 3000);
    return () => window.clearTimeout(timer);
  }, [checkForUpdate]);

  return {
    currentVersion,
    status,
    version,
    notes,
    progress,
    error,
    dismissed,
    checkForUpdate,
    installUpdate,
    restartApp,
    dismiss,
  };
}

export function UpdateBanner({ updater }: { updater: UpdaterState }) {
  if (updater.dismissed) return null;

  // Show error in the banner only if an update was already discovered (e.g. install/relaunch failed).
  // Manual check errors are surfaced inline in Settings.
  const showInstallError =
    updater.status === "error" && updater.version !== null;

  if (
    updater.status !== "available" &&
    updater.status !== "downloading" &&
    updater.status !== "ready" &&
    !showInstallError
  ) {
    return null;
  }

  return (
    <div
      className={`update-banner${showInstallError ? " is-error" : ""}`}
      role="status"
      aria-live="polite"
    >
      <div className="update-banner-header">
        <div className="update-banner-info">
          <span className="update-banner-icon" aria-hidden="true">
            {showInstallError ? (
              <AlertCircle size={14} />
            ) : (
              <Sparkles size={14} />
            )}
          </span>
          <div className="update-banner-title">
            {showInstallError
              ? `Failed to update to v${updater.version ?? ""}`
              : updater.status === "ready"
                ? `ORBIT v${updater.version ?? ""} is ready to install`
                : updater.status === "downloading"
                  ? `Downloading ORBIT v${updater.version ?? ""}…`
                  : `ORBIT v${updater.version ?? ""} is available`}
          </div>
        </div>

        <div className="update-banner-actions">
          {updater.status === "available" && (
            <>
              <button
                type="button"
                className="update-banner-btn primary"
                onClick={() => void updater.installUpdate()}
              >
                <Download size={13} />
                Update now
              </button>
              <button
                type="button"
                className="update-banner-btn"
                onClick={updater.dismiss}
              >
                Later
              </button>
            </>
          )}

          {updater.status === "ready" && (
            <button
              type="button"
              className="update-banner-btn primary"
              onClick={() => void updater.restartApp()}
            >
              <RefreshCw size={13} />
              Restart to update
            </button>
          )}

          {showInstallError && (
            <button
              type="button"
              className="update-banner-btn primary"
              onClick={() => void updater.installUpdate()}
            >
              <RefreshCw size={13} />
              Retry
            </button>
          )}

          {updater.status !== "downloading" && (
            <button
              type="button"
              className="update-banner-close"
              onClick={updater.dismiss}
              aria-label="Dismiss update notification"
            >
              <X size={14} />
            </button>
          )}
        </div>
      </div>

      {updater.notes && updater.status === "available" && (
        <div className="update-banner-notes update-banner-notes-md">
          <ReactMarkdown remarkPlugins={[remarkGfm]}>
            {updater.notes}
          </ReactMarkdown>
        </div>
      )}

      {showInstallError && updater.error && (
        <p className="update-banner-notes">{updater.error}</p>
      )}

      {updater.status === "downloading" && (
        <div className="update-banner-progress">
          <div className="update-banner-progress-track">
            <div
              className="update-banner-progress-fill"
              style={{ width: `${updater.progress ?? 100}%` }}
            />
          </div>
          <span className="update-banner-progress-label">
            {updater.progress !== null ? `${updater.progress}%` : "Downloading…"}
          </span>
        </div>
      )}
    </div>
  );
}
