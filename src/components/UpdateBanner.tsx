import { useCallback, useEffect, useRef, useState } from "react";
import { check, type Update } from "@tauri-apps/plugin-updater";
import { relaunch } from "@tauri-apps/plugin-process";
import { Download, RefreshCw, X } from "lucide-react";

export type UpdateStatus =
  | "idle"
  | "checking"
  | "available"
  | "downloading"
  | "ready"
  | "up-to-date"
  | "error";

export interface UpdaterState {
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
  const [status, setStatus] = useState<UpdateStatus>("idle");
  const [version, setVersion] = useState<string | null>(null);
  const [notes, setNotes] = useState<string | null>(null);
  const [progress, setProgress] = useState<number | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [dismissed, setDismissed] = useState(false);
  const updateRef = useRef<Update | null>(null);

  const checkForUpdate = useCallback(async (manual = false) => {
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
        setNotes(update.body ?? null);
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
    if (!update) return;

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
    await relaunch();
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
  if (
    updater.status !== "available" &&
    updater.status !== "downloading" &&
    updater.status !== "ready"
  ) {
    return null;
  }

  return (
    <div className="update-banner" role="status" aria-live="polite">
      <div className="update-banner-header">
        <div className="update-banner-title">
          {updater.status === "ready"
            ? `ORBIT v${updater.version ?? ""} is ready`
            : `Update available: v${updater.version ?? ""}`}
        </div>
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

      {updater.notes && updater.status === "available" && (
        <p className="update-banner-notes">{updater.notes}</p>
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
            {updater.progress !== null
              ? `Downloading... ${updater.progress}%`
              : "Downloading update..."}
          </span>
        </div>
      )}

      {updater.status === "available" && (
        <div className="update-banner-actions">
          <button
            type="button"
            className="update-banner-btn primary"
            onClick={() => void updater.installUpdate()}
          >
            <Download size={14} />
            Update now
          </button>
          <button
            type="button"
            className="update-banner-btn"
            onClick={updater.dismiss}
          >
            Later
          </button>
        </div>
      )}

      {updater.status === "ready" && (
        <div className="update-banner-actions">
          <button
            type="button"
            className="update-banner-btn primary"
            onClick={() => void updater.restartApp()}
          >
            <RefreshCw size={14} />
            Restart to update
          </button>
        </div>
      )}
    </div>
  );
}
