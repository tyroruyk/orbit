import { Channel, invoke } from "@tauri-apps/api/core";
import {
  appendScannedFileBatch,
  rebuildFileSearchIndex,
  type ScanBatch,
  type ScanSummary,
} from "./database";

async function scanAndPersist(
  command: "scan_folders_stream" | "scan_selected_files",
  request: { folders: string[]; extractContent: boolean } | { paths: string[] },
  onProgress?: (processedFiles: number) => void
): Promise<{ summary: ScanSummary; filePaths: string[] }> {
  const filePaths: string[] = [];
  let receivedFileCount = 0;
  let expectedFileCount: number | null = null;
  let batchFailure: unknown;
  let hasBatchFailure = false;
  let resolveBatchesReceived: () => void = () => {};
  const batchesReceived = new Promise<void>((resolve) => {
    resolveBatchesReceived = resolve;
  });
  let batchWriteQueue = Promise.resolve();
  const resolveIfComplete = () => {
    if (
      expectedFileCount !== null &&
      receivedFileCount >= expectedFileCount
    ) {
      resolveBatchesReceived();
    }
  };

  const onBatch = new Channel<ScanBatch>();
  onBatch.onmessage = (batch) => {
    receivedFileCount += batch.files.length;
    filePaths.push(...batch.files.map((file) => file.path));
    batchWriteQueue = batchWriteQueue
      .then(async () => {
        if (hasBatchFailure) return;
        await appendScannedFileBatch(batch.files, batch.contents);
        onProgress?.(batch.processed_files);
      })
      .catch((writeError: unknown) => {
        hasBatchFailure = true;
        batchFailure = writeError;
      });
    resolveIfComplete();
  };

  let summary: ScanSummary;
  try {
    summary = await invoke<ScanSummary>(command, { ...request, onBatch });
  } catch (scanError) {
    await batchWriteQueue;
    if (hasBatchFailure) throw batchFailure;
    throw scanError;
  }
  expectedFileCount = summary.file_count;
  if (receivedFileCount > expectedFileCount) {
    await batchWriteQueue;
    throw new Error("The scan returned more file batches than expected.");
  }
  resolveIfComplete();
  await batchesReceived;
  await batchWriteQueue;
  if (hasBatchFailure) throw batchFailure;

  return { summary, filePaths };
}

export async function scanAndPersistFolders(
  folders: string[],
  extractContent: boolean,
  onProgress?: (processedFiles: number) => void
): Promise<{ summary: ScanSummary; filePaths: string[] }> {
  return scanAndPersist(
    "scan_folders_stream",
    { folders, extractContent },
    onProgress
  );
}

export async function scanAndPersistSelectedFiles(
  paths: string[],
  onProgress?: (processedFiles: number) => void
): Promise<ScanSummary> {
  try {
    const { summary } = await scanAndPersist(
      "scan_selected_files",
      { paths },
      onProgress
    );
    return summary;
  } finally {
    await rebuildFileSearchIndex();
  }
}
