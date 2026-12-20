import assert from "node:assert/strict";
import test from "node:test";

import {
  buildHfDownloadCommand,
  colibriStatusBadgeLabel,
  colibriSubtitle,
  CURATED_COLIBRI_MODELS,
  filterCuratedColibriModels,
  formatColibriBytes,
  formatLocalRuntimePill,
  type ColibriStatus,
} from "./colibri.ts";
import { groupAndOrderModels, defaultModelPreferences } from "./modelPreferences.ts";

function sampleStatus(overrides: Partial<ColibriStatus> = {}): ColibriStatus {
  return {
    phase: "stopped",
    installed: true,
    coliPath: "/Users/me/.orbit/colibri/coli",
    installedVersion: "v2.4.0",
    defaultInstallDir: "/Users/me/.orbit/colibri",
    defaultModelsDir: "/Users/me/.orbit/colibri-models",
    pythonAvailable: true,
    pythonVersion: "Python 3.12.4",
    deviceHints: {
      platform: "macos",
      totalMemoryGb: 16,
      recommendedCtx: 8192,
      recommendedCap: "0",
      pythonInstallCmd: "brew install python@3.12",
      libompAvailable: true,
      libompInstallCmd: null,
    },
    managedProcess: false,
    pid: null,
    baseUrl: "http://127.0.0.1:11435/v1",
    loadedModels: [],
    lastError: null,
    logs: [],
    settings: {
      installDir: "",
      modelsDir: "",
      activeModelPath: "",
      port: 11435,
      contextLength: null,
      cacheCap: "",
      autoStart: false,
      extraArgs: "",
    },
    ...overrides,
  };
}

test("formatColibriBytes formats shard and container sizes cleanly", () => {
  assert.equal(formatColibriBytes(0), "0 B");
  assert.equal(formatColibriBytes(512), "512 B");
  assert.equal(formatColibriBytes(10 * 1024 * 1024), "10 MB");
  assert.equal(formatColibriBytes(19.4 * 1024 * 1024 * 1024), "19.4 GB");
});

test("colibriStatusBadgeLabel and colibriSubtitle reflect lifecycle phases", () => {
  assert.equal(colibriStatusBadgeLabel(null), "Checking…");
  assert.equal(
    colibriStatusBadgeLabel(sampleStatus({ phase: "not_installed", installed: false })),
    "Not installed"
  );
  assert.equal(colibriStatusBadgeLabel(sampleStatus({ phase: "stopped" })), "Stopped");
  assert.equal(colibriStatusBadgeLabel(sampleStatus({ phase: "starting" })), "Starting…");
  assert.equal(
    colibriStatusBadgeLabel(sampleStatus({ phase: "running", managedProcess: true })),
    "Running"
  );
  assert.equal(
    colibriStatusBadgeLabel(sampleStatus({ phase: "running", managedProcess: false })),
    "Connected"
  );

  const runningSub = colibriSubtitle(
    sampleStatus({ phase: "running", managedProcess: true })
  );
  assert.match(runningSub, /127\.0\.0\.1:11435/);
  assert.match(runningSub, /v2\.4\.0/);
});

test("buildHfDownloadCommand quotes paths with spaces and uses repo leaf name", () => {
  assert.equal(
    buildHfDownloadCommand(
      "Colibri-Engine/Qwen3-Coder-30B-A3B-colibri-int4",
      "/nvme/models"
    ),
    "hf download Colibri-Engine/Qwen3-Coder-30B-A3B-colibri-int4 --local-dir /nvme/models/Qwen3-Coder-30B-A3B-colibri-int4"
  );
  assert.equal(
    buildHfDownloadCommand(
      "Colibri-Engine/GLM-5.3-Flash-colibri-int4-g64",
      "/Volumes/Fast SSD/models/"
    ),
    'hf download Colibri-Engine/GLM-5.3-Flash-colibri-int4-g64 --local-dir "/Volumes/Fast SSD/models/GLM-5.3-Flash-colibri-int4-g64"'
  );
});

test("formatLocalRuntimePill treats Colibri as local rather than an external API", () => {
  assert.equal(formatLocalRuntimePill(true, false, 0), "Ollama Local");
  assert.equal(formatLocalRuntimePill(false, true, 0), "Colibri Local");
  assert.equal(formatLocalRuntimePill(true, true, 1), "Ollama + Colibri Local · +1 API");
  assert.equal(formatLocalRuntimePill(false, false, 2), "Local Offline · +2 API");
});

test("groupAndOrderModels labels colibri as Colibri (Local MoE)", () => {
  const groups = groupAndOrderModels(
    [
      { id: "qwen3-coder-30b", provider: "colibri", label: "qwen3-coder-30b" },
      { id: "llama3.2", provider: "ollama", label: "llama3.2" },
    ],
    defaultModelPreferences()
  );
  const colibriGroup = groups.find((g) => g.provider === "colibri");
  assert.ok(colibriGroup);
  assert.equal(colibriGroup.providerLabel, "Colibri (Local MoE)");
});

test("filterCuratedColibriModels filters by specialization tab and size tier", () => {
  assert.ok(CURATED_COLIBRI_MODELS.length >= 10);

  const codingCompact = filterCuratedColibriModels(
    CURATED_COLIBRI_MODELS,
    "coding",
    "compact"
  );
  assert.ok(codingCompact.length >= 2);
  assert.ok(
    codingCompact.every(
      (m) => m.specializations.includes("coding") && m.sizeTier === "compact"
    )
  );

  const frontierOnly = filterCuratedColibriModels(
    CURATED_COLIBRI_MODELS,
    "frontier",
    "frontier"
  );
  assert.ok(frontierOnly.length >= 3);
  assert.ok(frontierOnly.every((m) => m.sizeTier === "frontier"));
});
