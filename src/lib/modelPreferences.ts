import type { AgentModel } from "./externalProvider";

const MODEL_PREFS_KEY = "orbit_model_preferences_v1";

export type ModelPreferences = {
  /** Ordered provider IDs (e.g. "ollama", "openai", ...). */
  providerOrder: string[];
  /** Per-provider ordered model IDs. */
  modelOrder: Record<string, string[]>;
  /** Model keys (`${provider}::${id}`) hidden from Orbit's model selector. */
  hiddenModels: string[];
};

export function modelKey(provider: string, id: string): string {
  return `${provider}::${id}`;
}

export function defaultModelPreferences(): ModelPreferences {
  return {
    providerOrder: [],
    modelOrder: {},
    hiddenModels: [],
  };
}

export function loadModelPreferences(): ModelPreferences {
  try {
    const raw = window.localStorage.getItem(MODEL_PREFS_KEY);
    if (!raw) return defaultModelPreferences();
    const parsed = JSON.parse(raw) as Partial<ModelPreferences>;
    return {
      providerOrder: Array.isArray(parsed.providerOrder)
        ? parsed.providerOrder.filter((v): v is string => typeof v === "string")
        : [],
      modelOrder:
        parsed.modelOrder && typeof parsed.modelOrder === "object"
          ? parsed.modelOrder
          : {},
      hiddenModels: Array.isArray(parsed.hiddenModels)
        ? parsed.hiddenModels.filter((v): v is string => typeof v === "string")
        : [],
    };
  } catch {
    return defaultModelPreferences();
  }
}

export function saveModelPreferences(prefs: ModelPreferences): void {
  try {
    window.localStorage.setItem(MODEL_PREFS_KEY, JSON.stringify(prefs));
  } catch {
    // Ignore storage quota errors
  }
}

export type ProviderModelGroup = {
  provider: string;
  providerLabel: string;
  models: AgentModel[];
};

/** Group and sort all discovered models by providerOrder and per-provider modelOrder. */
export function groupAndOrderModels(
  allModels: AgentModel[],
  prefs: ModelPreferences
): ProviderModelGroup[] {
  const byProvider = new Map<string, ProviderModelGroup>();
  for (const m of allModels) {
    let group = byProvider.get(m.provider);
    if (!group) {
      group = {
        provider: m.provider,
        providerLabel:
          m.provider === "ollama"
            ? "Ollama (Local)"
            : m.provider === "colibri"
              ? "Colibri (Local MoE)"
              : m.provider,
        models: [],
      };
      byProvider.set(m.provider, group);
    }
    group.models.push(m);
  }

  const providerIndex = new Map(
    prefs.providerOrder.map((id, idx) => [id, idx])
  );
  const groups = Array.from(byProvider.values()).sort((a, b) => {
    const ai = providerIndex.get(a.provider);
    const bi = providerIndex.get(b.provider);
    if (ai !== undefined && bi !== undefined) return ai - bi;
    if (ai !== undefined) return -1;
    if (bi !== undefined) return 1;
    return 0;
  });

  for (const group of groups) {
    const order = prefs.modelOrder[group.provider];
    if (order && order.length > 0) {
      const idxMap = new Map(order.map((id, idx) => [id, idx]));
      group.models.sort((a, b) => {
        const ai = idxMap.get(a.id);
        const bi = idxMap.get(b.id);
        if (ai !== undefined && bi !== undefined) return ai - bi;
        if (ai !== undefined) return -1;
        if (bi !== undefined) return 1;
        return 0;
      });
    }
  }

  return groups;
}

/** Return the ordered list of visible (ticked) models for Orbit's model selector. */
export function applyModelPreferences(
  allModels: AgentModel[],
  prefs: ModelPreferences
): AgentModel[] {
  const hidden = new Set(prefs.hiddenModels);
  const groups = groupAndOrderModels(allModels, prefs);
  const result: AgentModel[] = [];
  for (const group of groups) {
    for (const m of group.models) {
      if (!hidden.has(modelKey(m.provider, m.id))) {
        result.push(m);
      }
    }
  }
  return result;
}
