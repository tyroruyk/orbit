import { invoke } from "@tauri-apps/api/core";

export type ColibriPhase =
  | "not_installed"
  | "stopped"
  | "starting"
  | "running"
  | "error";

export type ColibriSettings = {
  installDir: string;
  modelsDir: string;
  activeModelPath: string;
  port: number;
  contextLength: number | null;
  cacheCap: string;
  autoStart: boolean;
  extraArgs: string;
};

export type ColibriDeviceHints = {
  platform: string;
  totalMemoryGb: number | null;
  recommendedCtx: number;
  recommendedCap: string;
  pythonInstallCmd: string;
  libompAvailable: boolean;
  libompInstallCmd: string | null;
};

export type ColibriStatus = {
  phase: ColibriPhase;
  installed: boolean;
  coliPath: string | null;
  installedVersion: string | null;
  defaultInstallDir: string;
  defaultModelsDir: string;
  pythonAvailable: boolean;
  pythonVersion: string | null;
  deviceHints: ColibriDeviceHints;
  managedProcess: boolean;
  pid: number | null;
  baseUrl: string;
  loadedModels: string[];
  lastError: string | null;
  logs: string[];
  settings: ColibriSettings;
};

export type ColibriModelEntry = {
  name: string;
  path: string;
  sizeBytes: number;
  shardCount: number;
  architecture: string | null;
  looksRemoteOrRemovable: boolean;
};

export type ColibriInstallProgress = {
  phase: "checking" | "downloading" | "extracting" | "done";
  version: string;
  downloadedBytes: number;
  totalBytes: number | null;
  message: string;
};

export type ColibriSpecialization =
  | "coding"
  | "reasoning"
  | "general"
  | "frontier";

export type ColibriSizeTier = "compact" | "large" | "frontier";

export type CuratedColibriModel = {
  repo: string;
  label: string;
  params: string;
  approxSize: string;
  ramHint: string;
  sizeTier: ColibriSizeTier;
  specializations: ColibriSpecialization[];
  note: string;
};

export const COLIBRI_SPECIALIZATION_TABS: Array<{
  id: "all" | ColibriSpecialization;
  label: string;
}> = [
  { id: "all", label: "All" },
  { id: "coding", label: "Coding" },
  { id: "reasoning", label: "Reasoning" },
  { id: "general", label: "General & Writing" },
  { id: "frontier", label: "Frontier 300B+" },
];

export const COLIBRI_SIZE_FILTERS: Array<{
  id: "all" | ColibriSizeTier;
  label: string;
}> = [
  { id: "all", label: "All sizes" },
  { id: "compact", label: "Compact (< 25 GB)" },
  { id: "large", label: "Large (80–180 GB)" },
  { id: "frontier", label: "XL (350 GB+)" },
];

/** Curated Hugging Face pre-converted Colibri MoE model containers across specializations & sizes. */
export const CURATED_COLIBRI_MODELS: CuratedColibriModel[] = [
  {
    repo: "sabrewing-engine/Inkling-colibri-int4",
    label: "Inkling (int4)",
    params: "Frontier MoE",
    approxSize: "~514 GB",
    ramHint: "32 GB+ RAM",
    sizeTier: "frontier",
    specializations: ["general", "frontier"],
    note: "Large open-weight Inkling container for everyday chat, Q&A, and summarization streamed off NVMe.",
  },
  {
    repo: "sabrewing-engine/Inkling-Gutenberg-DPO-colibri-int4",
    label: "Inkling Gutenberg DPO (int4)",
    params: "Frontier MoE",
    approxSize: "~514 GB",
    ramHint: "32 GB+ RAM",
    sizeTier: "frontier",
    specializations: ["general", "frontier"],
    note: "DPO-aligned Inkling container for long-form writing, editing, creative prose, and document drafting.",
  },
  {
    repo: "Colibri-Engine/Qwen3-Coder-30B-A3B-colibri-int4",
    label: "Qwen3-Coder 30B-A3B (int4)",
    params: "30B (3.3B active)",
    approxSize: "~19 GB",
    ramHint: "8–16 GB RAM",
    sizeTier: "compact",
    specializations: ["coding"],
    note: "Fastest agentic coding & tool-calling MoE (256K context) for laptops and 16 GB machines.",
  },
  {
    repo: "Kreuzzelg/qwen36-35b-a3b-colibri-i4",
    label: "Qwen3.6 35B-A3B (int4)",
    params: "35B (3B active)",
    approxSize: "~20 GB",
    ramHint: "8–16 GB RAM",
    sizeTier: "compact",
    specializations: ["reasoning", "general"],
    note: "Per-row int4 hybrid MoE for fast step-by-step thinking and everyday tasks on low RAM.",
  },
  {
    repo: "Kreuzzelg/qwen36-35b-a3b-colibri-i4-gs64",
    label: "Qwen3.6 35B-A3B (int4-gs64)",
    params: "35B (3B active)",
    approxSize: "~22 GB",
    ramHint: "12–16 GB RAM",
    sizeTier: "compact",
    specializations: ["coding", "reasoning"],
    note: "Higher-precision group-64 scaled container preventing reasoning loops on multi-step tasks.",
  },
  {
    repo: "Kanposer/DeepSeek-V4-Flash-0731-speedy-colibri-mxfp4",
    label: "DeepSeek-V4 Flash (mxfp4)",
    params: "Flash MoE",
    approxSize: "~95 GB",
    ramHint: "24 GB+ RAM",
    sizeTier: "large",
    specializations: ["coding", "reasoning"],
    note: "High-throughput mxfp4 DeepSeek MoE tuned for multi-file software engineering and harnesses.",
  },
  {
    repo: "Kanposer/Kimi-K3-speedy-colibri-mxfp4",
    label: "Kimi K3 (mxfp4)",
    params: "K3 MoE",
    approxSize: "~140 GB",
    ramHint: "24–32 GB RAM",
    sizeTier: "large",
    specializations: ["reasoning", "coding"],
    note: "Moonshot Kimi K3 container for deep planning, research synthesis, and long-context agent turns.",
  },
  {
    repo: "UnderstandLing/Hy3-colibri-int4",
    label: "Tencent Hy3 295B (int4)",
    params: "295B MoE",
    approxSize: "~155 GB",
    ramHint: "24 GB+ RAM",
    sizeTier: "large",
    specializations: ["general", "frontier"],
    note: "295B sparse MoE engineered for multilingual knowledge and general chat streamed off NVMe.",
  },
  {
    repo: "Colibri-Engine/GLM-5.3-Flash-colibri-int4-g64",
    label: "GLM-5.3 Flash (int4-g64)",
    params: "321B MoE",
    approxSize: "~165 GB",
    ramHint: "16–24 GB RAM",
    sizeTier: "large",
    specializations: ["general", "coding", "frontier"],
    note: "321B Flash MoE balancing fast expert routing, strong coding, and general knowledge.",
  },
  {
    repo: "jlnsrk/GLM-5.2-colibri-int4",
    label: "GLM-5.2 744B (int4)",
    params: "744B MoE",
    approxSize: "~370 GB",
    ramHint: "24–32 GB RAM",
    sizeTier: "frontier",
    specializations: ["frontier", "reasoning"],
    note: "Smallest-disk 744B reference frontier container runnable on ~25 GB RAM + fast NVMe SSD.",
  },
  {
    repo: "Colibri-Engine/GLM-5.3-colibri-int4-g64",
    label: "GLM-5.3 744B (int4-g64)",
    params: "744B MoE",
    approxSize: "~380 GB",
    ramHint: "24–32 GB RAM",
    sizeTier: "frontier",
    specializations: ["frontier", "coding", "reasoning"],
    note: "Flagship group-64 scaled 744B MoE delivering peak local coding & reasoning fidelity.",
  },
  {
    repo: "mastouri/GLM-5.2-colibri-int4-g64-with-int8-mtp",
    label: "GLM-5.2 744B + int8 MTP",
    params: "744B MoE + MTP",
    approxSize: "~385 GB",
    ramHint: "24–32 GB RAM",
    sizeTier: "frontier",
    specializations: ["frontier", "reasoning"],
    note: "Includes int8 Multi-Token Prediction heads for faster speculative token decoding.",
  },
];

export function filterCuratedColibriModels(
  models: CuratedColibriModel[],
  specialization: "all" | ColibriSpecialization,
  sizeTier: "all" | ColibriSizeTier
): CuratedColibriModel[] {
  return models.filter((m) => {
    if (
      specialization !== "all" &&
      !m.specializations.includes(specialization)
    ) {
      return false;
    }
    if (sizeTier !== "all" && m.sizeTier !== sizeTier) {
      return false;
    }
    return true;
  });
}

export function formatColibriBytes(bytes: number): string {
  if (!Number.isFinite(bytes) || bytes <= 0) return "0 B";
  const units = ["B", "KB", "MB", "GB", "TB"];
  let val = bytes;
  let idx = 0;
  while (val >= 1024 && idx < units.length - 1) {
    val /= 1024;
    idx += 1;
  }
  return `${val.toFixed(idx >= 3 ? 1 : 0)} ${units[idx]}`;
}

export function colibriStatusBadgeLabel(status: ColibriStatus | null): string {
  if (!status) return "Checking…";
  switch (status.phase) {
    case "running":
      return status.managedProcess ? "Running" : "Connected";
    case "starting":
      return "Starting…";
    case "stopped":
      return "Stopped";
    case "error":
      return "Error";
    case "not_installed":
    default:
      return "Not installed";
  }
}

export function colibriSubtitle(status: ColibriStatus | null): string {
  if (!status) return "Checking local Colibri MoE runtime…";
  if (status.phase === "running") {
    const host = status.baseUrl.replace(/^https?:\/\//, "").replace(/\/v1$/, "");
    const ver = status.installedVersion ? ` · ${status.installedVersion}` : "";
    return `Serving at ${host}${ver}`;
  }
  if (status.phase === "starting") {
    return "Starting `coli serve` and mapping model experts…";
  }
  if (!status.installed) {
    return "Run massive MoE models locally via VRAM → RAM → NVMe streaming.";
  }
  if (!status.pythonAvailable) {
    return "Python 3 is required in PATH to launch Colibri's OpenAI gateway.";
  }
  if (status.phase === "error" && status.lastError) {
    return status.lastError;
  }
  const ver = status.installedVersion ? ` (${status.installedVersion})` : "";
  return `Installed${ver} · Select a model container and start server.`;
}

/** Build a ready-to-paste `hf download` command targeting the user's models directory. */
export function buildHfDownloadCommand(
  repo: string,
  modelsDir: string
): string {
  const cleanRepo = repo.trim();
  const folderName = cleanRepo.split("/").pop() || "colibri-model";
  const baseDir = (modelsDir || "~/.orbit/colibri-models")
    .trim()
    .replace(/\/+$/, "");
  const dest = `${baseDir}/${folderName}`;
  const quotedDest = dest.includes(" ") ? `"${dest}"` : dest;
  return `hf download ${cleanRepo} --local-dir ${quotedDest}`;
}

/** Format the sidebar privacy/runtime footer label. */
export function formatLocalRuntimePill(
  ollamaReady: boolean,
  colibriReady: boolean,
  externalProviderCount: number
): string {
  let localPart: string;
  if (ollamaReady && colibriReady) {
    localPart = "Ollama + Colibri Local";
  } else if (colibriReady) {
    localPart = "Colibri Local";
  } else if (ollamaReady) {
    localPart = "Ollama Local";
  } else {
    localPart = "Local Offline";
  }
  return externalProviderCount > 0
    ? `${localPart} · +${externalProviderCount} API`
    : localPart;
}

export async function getColibriStatus(): Promise<ColibriStatus> {
  return invoke<ColibriStatus>("get_colibri_status");
}

export async function saveColibriSettings(
  settings: ColibriSettings
): Promise<ColibriStatus> {
  return invoke<ColibriStatus>("save_colibri_settings", { settings });
}

export async function installColibriRuntime(): Promise<ColibriStatus> {
  return invoke<ColibriStatus>("install_colibri_runtime");
}

export async function scanColibriModels(
  modelsDir?: string
): Promise<ColibriModelEntry[]> {
  return invoke<ColibriModelEntry[]>("scan_colibri_models", {
    modelsDir: modelsDir ?? null,
  });
}

export async function startColibriServer(): Promise<ColibriStatus> {
  return invoke<ColibriStatus>("start_colibri_server");
}

export async function stopColibriServer(): Promise<ColibriStatus> {
  return invoke<ColibriStatus>("stop_colibri_server");
}

export async function runColibriDoctor(): Promise<string> {
  return invoke<string>("run_colibri_doctor");
}
