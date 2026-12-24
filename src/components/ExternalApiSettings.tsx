import { useCallback, useEffect, useState } from "react";
import {
  ArrowDown,
  ArrowUp,
  Check,
  ChevronDown,
  ChevronRight,
  GripVertical,
  Loader2,
  Pencil,
  Plug,
  PlugZap,
  Plus,
  RefreshCw,
  Trash2,
  X,
} from "lucide-react";

import {
  deleteExternalProvider,
  isValidProviderName,
  listExternalProviders,
  sanitizeProviderName,
  testExternalProvider,
  upsertExternalProvider,
  OLLAMA_PROVIDER_ID,
  type AgentModel,
  type ExternalProviderConfig,
} from "../lib/externalProvider";
import {
  groupAndOrderModels,
  modelKey,
  type ModelPreferences,
} from "../lib/modelPreferences";

type ExternalApiSettingsProps = {
  /** Preloaded providers from App state so Settings renders instantaneously without waiting on IPC. */
  initialProviders?: ExternalProviderConfig[];
  allModels?: AgentModel[];
  modelPrefs?: ModelPreferences;
  onModelPrefsChange?: (prefs: ModelPreferences) => void;
  /** Called ONLY when providers are added, updated, or removed (never on mount). */
  onChanged?: (providers: ExternalProviderConfig[]) => void;
};

/**
 * Multi-provider OpenAI-compatible API settings.
 *
 * Users can add any number of named providers (lowercase, no spaces, hyphens
 * allowed — e.g. `openrouter`, `groq`, `my-vllm`). API keys are stored in the
 * local database and never returned to the frontend.
 */
export default function ExternalApiSettings({
  initialProviders,
  allModels = [],
  modelPrefs,
  onModelPrefsChange,
  onChanged,
}: ExternalApiSettingsProps) {
  const [providers, setProviders] = useState<ExternalProviderConfig[]>(
    () => initialProviders ?? []
  );
  const [expandedProviders, setExpandedProviders] = useState<
    Record<string, boolean>
  >({});
  const [dragProviderId, setDragProviderId] = useState<string | null>(null);
  const [dragOverProviderId, setDragOverProviderId] = useState<string | null>(
    null
  );
  const [dragModel, setDragModel] = useState<{
    providerId: string;
    modelId: string;
  } | null>(null);
  const [dragOverModelKey, setDragOverModelKey] = useState<string | null>(null);
  const [editingId, setEditingId] = useState<string | null>(null);
  const [providerName, setProviderName] = useState("");
  const [baseUrl, setBaseUrl] = useState("");
  const [apiKey, setApiKey] = useState("");
  const [hasApiKey, setHasApiKey] = useState(false);
  const [isLoading, setIsLoading] = useState(() => initialProviders === undefined);
  const [isSaving, setIsSaving] = useState(false);
  const [isTesting, setIsTesting] = useState(false);
  const [isRefreshingAll, setIsRefreshingAll] = useState(false);
  const [refreshingProviderId, setRefreshingProviderId] = useState<string | null>(
    null
  );
  const [error, setError] = useState<string | null>(null);
  const [notice, setNotice] = useState<string | null>(null);

  const loadProviders = useCallback(async () => {
    const loaded = await listExternalProviders();
    setProviders(loaded);
    return loaded;
  }, []);

  useEffect(() => {
    let cancelled = false;

    void (async () => {
      try {
        const loaded = await listExternalProviders();
        if (cancelled) return;
        setProviders(loaded);
      } catch (loadError) {
        if (cancelled) return;
        setError(
          loadError instanceof Error ? loadError.message : String(loadError)
        );
      } finally {
        if (!cancelled) setIsLoading(false);
      }
    })();

    return () => {
      cancelled = true;
    };
  }, []);

  const resetForm = useCallback(() => {
    setEditingId(null);
    setProviderName("");
    setBaseUrl("");
    setApiKey("");
    setHasApiKey(false);
    setError(null);
  }, []);

  const startEdit = useCallback((provider: ExternalProviderConfig) => {
    setEditingId(provider.providerId);
    setProviderName(provider.providerId);
    setBaseUrl(provider.baseUrl);
    setApiKey("");
    setHasApiKey(provider.hasApiKey);
    setError(null);
    setNotice(null);
  }, []);

  const handleSave = useCallback(async () => {
    setError(null);
    setNotice(null);

    const normalizedName = sanitizeProviderName(providerName);
    if (!isValidProviderName(normalizedName)) {
      setError(
        "Provider name must be lowercase letters, numbers, or hyphens (no spaces, not 'ollama')."
      );
      return;
    }

    setIsSaving(true);
    try {
      const saved = await upsertExternalProvider({
        providerId: normalizedName,
        baseUrl,
        apiKey: apiKey.trim().length > 0 ? apiKey : null,
      });

      const updated = await loadProviders();
      setNotice(`Provider "${saved.providerId}" saved.`);
      resetForm();
      onChanged?.(updated);
    } catch (saveError) {
      setError(
        saveError instanceof Error ? saveError.message : String(saveError)
      );
    } finally {
      setIsSaving(false);
    }
  }, [apiKey, baseUrl, loadProviders, onChanged, providerName, resetForm]);

  const handleTest = useCallback(async () => {
    setError(null);
    setNotice(null);
    setIsTesting(true);

    try {
      const models = await testExternalProvider({
        providerId: editingId ?? (providerName.trim() || null),
        baseUrl: baseUrl.trim().length > 0 ? baseUrl : null,
        apiKey: apiKey.trim().length > 0 ? apiKey : null,
      });

      setNotice(
        models.length > 0
          ? `Connected. The server offers ${models.length} model${
              models.length === 1 ? "" : "s"
            }.`
          : "Connected. The server did not list any models."
      );
    } catch (testError) {
      setError(
        testError instanceof Error ? testError.message : String(testError)
      );
    } finally {
      setIsTesting(false);
    }
  }, [apiKey, baseUrl, editingId, providerName]);

  const handleDelete = useCallback(
    async (providerId: string) => {
      setError(null);
      setNotice(null);
      setIsSaving(true);

      try {
        await deleteExternalProvider(providerId);
        const updated = await loadProviders();
        if (editingId === providerId) {
          resetForm();
        }
        setNotice(`Provider "${providerId}" removed.`);
        onChanged?.(updated);
      } catch (deleteError) {
        setError(
          deleteError instanceof Error
            ? deleteError.message
            : String(deleteError)
        );
      } finally {
        setIsSaving(false);
      }
    },
    [editingId, loadProviders, onChanged, resetForm]
  );

  const handleRefreshAll = useCallback(async () => {
    setError(null);
    setNotice(null);
    setIsRefreshingAll(true);
    try {
      const loaded = await loadProviders();
      onChanged?.(loaded);
      setNotice("Refreshed providers and models.");
    } catch (refreshError) {
      setError(
        refreshError instanceof Error
          ? refreshError.message
          : String(refreshError)
      );
    } finally {
      setIsRefreshingAll(false);
    }
  }, [loadProviders, onChanged]);

  const handleRefreshProvider = useCallback(
    async (provider: ExternalProviderConfig) => {
      setError(null);
      setNotice(null);
      setRefreshingProviderId(provider.providerId);
      try {
        const models = await testExternalProvider({
          providerId: provider.providerId,
          baseUrl: null,
          apiKey: null,
        });
        onChanged?.(providers);
        setNotice(
          `Refreshed "${provider.providerId}": ${models.length} model${
            models.length === 1 ? "" : "s"
          } available.`
        );
      } catch (refreshError) {
        setError(
          refreshError instanceof Error
            ? refreshError.message
            : String(refreshError)
        );
      } finally {
        setRefreshingProviderId(null);
      }
    },
    [onChanged, providers]
  );

  const disabled = isLoading || isSaving;
  const canSave =
    !disabled &&
    isValidProviderName(sanitizeProviderName(providerName)) &&
    baseUrl.trim().length > 0;

  return (
    <div className="external-api">
      <div
        style={{
          display: "flex",
          alignItems: "center",
          justifyContent: "space-between",
          gap: 12,
        }}
      >
        <span
          style={{
            fontSize: 12,
            fontWeight: 500,
            color: "var(--text-2)",
          }}
        >
          Configured providers ({providers.length})
        </span>
        <button
          type="button"
          className="secondary-button"
          style={{
            display: "inline-flex",
            alignItems: "center",
            gap: 5,
            padding: "4px 10px",
            fontSize: 11,
          }}
          onClick={() => void handleRefreshAll()}
          disabled={disabled || isRefreshingAll}
          title="Refresh all providers and models"
          aria-label="Refresh all providers and models"
        >
          {isRefreshingAll ? (
            <Loader2 size={12} className="spin" />
          ) : (
            <RefreshCw size={12} />
          )}
          <span>Refresh all</span>
        </button>
      </div>

      {(() => {
        const prefs: ModelPreferences = modelPrefs ?? {
          providerOrder: [],
          modelOrder: {},
          hiddenModels: [],
        };
        const hiddenSet = new Set(prefs.hiddenModels);
        const modelGroups = groupAndOrderModels(
          allModels.filter((model) => model.provider !== OLLAMA_PROVIDER_ID),
          prefs
        );
        const modelsByProvider = new Map(
          modelGroups.map((g) => [g.provider, g.models])
        );
        const externalProviders = providers.filter(
          (provider) => provider.providerId !== OLLAMA_PROVIDER_ID
        );
        const externalById = new Map(
          externalProviders.map((p) => [p.providerId, p])
        );

        // Build unified ordered list: all providers that have models + any configured external providers
        const seen = new Set<string>();
        const orderedIds: string[] = [];
        for (const g of modelGroups) {
          if (!seen.has(g.provider)) {
            seen.add(g.provider);
            orderedIds.push(g.provider);
          }
        }
        for (const p of externalProviders) {
          if (!seen.has(p.providerId)) {
            seen.add(p.providerId);
            orderedIds.push(p.providerId);
          }
        }

        if (orderedIds.length === 0) return null;

        const reorderProvider = (fromId: string, toId: string) => {
          if (!onModelPrefsChange || fromId === toId) return;
          const fromIdx = orderedIds.indexOf(fromId);
          const toIdx = orderedIds.indexOf(toId);
          if (fromIdx < 0 || toIdx < 0) return;
          const nextOrder = [...orderedIds];
          const [moved] = nextOrder.splice(fromIdx, 1);
          nextOrder.splice(toIdx, 0, moved);
          onModelPrefsChange({ ...prefs, providerOrder: nextOrder });
        };

        const reorderModel = (
          providerId: string,
          ids: string[],
          fromModelId: string,
          toModelId: string
        ) => {
          if (!onModelPrefsChange || fromModelId === toModelId) return;
          const fromIdx = ids.indexOf(fromModelId);
          const toIdx = ids.indexOf(toModelId);
          if (fromIdx < 0 || toIdx < 0) return;
          const nextIds = [...ids];
          const [moved] = nextIds.splice(fromIdx, 1);
          nextIds.splice(toIdx, 0, moved);
          onModelPrefsChange({
            ...prefs,
            modelOrder: { ...prefs.modelOrder, [providerId]: nextIds },
          });
        };

        const moveProvider = (index: number, delta: -1 | 1) => {
          if (!onModelPrefsChange) return;
          const target = index + delta;
          if (target < 0 || target >= orderedIds.length) return;
          const nextOrder = [...orderedIds];
          [nextOrder[index], nextOrder[target]] = [
            nextOrder[target],
            nextOrder[index],
          ];
          onModelPrefsChange({ ...prefs, providerOrder: nextOrder });
        };

        const moveModel = (
          providerId: string,
          ids: string[],
          index: number,
          delta: -1 | 1
        ) => {
          if (!onModelPrefsChange) return;
          const target = index + delta;
          if (target < 0 || target >= ids.length) return;
          const nextIds = [...ids];
          [nextIds[index], nextIds[target]] = [nextIds[target], nextIds[index]];
          onModelPrefsChange({
            ...prefs,
            modelOrder: { ...prefs.modelOrder, [providerId]: nextIds },
          });
        };

        const toggleModel = (providerId: string, id: string) => {
          if (!onModelPrefsChange) return;
          const key = modelKey(providerId, id);
          const nextHidden = new Set(prefs.hiddenModels);
          if (nextHidden.has(key)) nextHidden.delete(key);
          else nextHidden.add(key);
          onModelPrefsChange({
            ...prefs,
            hiddenModels: Array.from(nextHidden),
          });
        };

        return (
          <div className="external-api-list">
            {orderedIds.map((providerId, pIdx) => {
              const ext = externalById.get(providerId);
              const pModels = modelsByProvider.get(providerId) ?? [];
              const modelIds = pModels.map((m) => m.id);
              const visibleCount = pModels.filter(
                (m) => !hiddenSet.has(modelKey(providerId, m.id))
              ).length;
              const isExpanded = Boolean(expandedProviders[providerId]);

              return (
                <div
                  key={providerId}
                  draggable={Boolean(onModelPrefsChange)}
                  onDragStart={(e) => {
                    if (dragModel) return;
                    setDragProviderId(providerId);
                    e.dataTransfer.effectAllowed = "move";
                  }}
                  onDragOver={(e) => {
                    if (!dragProviderId || dragProviderId === providerId) return;
                    e.preventDefault();
                    setDragOverProviderId(providerId);
                  }}
                  onDragLeave={() => {
                    if (dragOverProviderId === providerId) {
                      setDragOverProviderId(null);
                    }
                  }}
                  onDrop={(e) => {
                    e.preventDefault();
                    if (dragProviderId && dragProviderId !== providerId) {
                      reorderProvider(dragProviderId, providerId);
                    }
                    setDragProviderId(null);
                    setDragOverProviderId(null);
                  }}
                  onDragEnd={() => {
                    setDragProviderId(null);
                    setDragOverProviderId(null);
                  }}
                  className={`model-prefs-group ${
                    editingId === providerId ? "is-editing" : ""
                  } ${dragOverProviderId === providerId ? "is-drag-over" : ""}`}
                  data-expanded={isExpanded}
                >
                  <div className="external-api-item">
                    {onModelPrefsChange && (
                      <span
                        className="model-prefs-drag-handle"
                        title="Drag to reorder provider"
                      >
                        <GripVertical size={13} />
                      </span>
                    )}
                    <button
                      type="button"
                      className="model-prefs-group-toggle"
                      onClick={() =>
                        setExpandedProviders((prev) => ({
                          ...prev,
                          [providerId]: !prev[providerId],
                        }))
                      }
                      aria-expanded={isExpanded}
                    >
                      {isExpanded ? (
                        <ChevronDown size={13} />
                      ) : (
                        <ChevronRight size={13} />
                      )}
                      <div className="external-api-item-info">
                        <span className="external-api-item-name">
                          <PlugZap size={12} />
                          {providerId}
                          {pModels.length > 0 && (
                            <small style={{ color: "var(--text-2)", fontWeight: 400 }}>
                              {" "}
                              ({visibleCount}/{pModels.length})
                            </small>
                          )}
                        </span>
                        {ext && (
                          <span
                            className="external-api-item-url"
                            title={ext.baseUrl}
                          >
                            {ext.baseUrl}
                          </span>
                        )}
                      </div>
                    </button>
                    <div className="external-api-item-actions">
                      {onModelPrefsChange && (
                        <>
                          <button
                            type="button"
                            className="external-api-item-btn"
                            disabled={pIdx === 0}
                            onClick={() => moveProvider(pIdx, -1)}
                            title="Move provider up"
                          >
                            <ArrowUp size={12} />
                          </button>
                          <button
                            type="button"
                            className="external-api-item-btn"
                            disabled={pIdx === orderedIds.length - 1}
                            onClick={() => moveProvider(pIdx, 1)}
                            title="Move provider down"
                          >
                            <ArrowDown size={12} />
                          </button>
                        </>
                      )}
                      {ext && (
                        <>
                          <button
                            type="button"
                            className="external-api-item-btn"
                            onClick={() => void handleRefreshProvider(ext)}
                            disabled={
                              disabled ||
                              isRefreshingAll ||
                              refreshingProviderId === ext.providerId
                            }
                            title={`Refresh models for ${ext.providerId}`}
                            aria-label={`Refresh models for ${ext.providerId}`}
                          >
                            {refreshingProviderId === ext.providerId ? (
                              <Loader2 size={12} className="spin" />
                            ) : (
                              <RefreshCw size={12} />
                            )}
                          </button>
                          <button
                            type="button"
                            className="external-api-item-btn"
                            onClick={() => startEdit(ext)}
                            disabled={disabled}
                            title={`Edit ${ext.providerId}`}
                          >
                            <Pencil size={12} />
                          </button>
                          <button
                            type="button"
                            className="external-api-item-btn external-api-item-delete"
                            onClick={() => void handleDelete(ext.providerId)}
                            disabled={disabled}
                            title={`Remove ${ext.providerId}`}
                          >
                            <Trash2 size={12} />
                          </button>
                        </>
                      )}
                    </div>
                  </div>

                  {isExpanded && (
                    <ul className="model-prefs-list">
                      {pModels.length === 0 ? (
                        <li className="todo-empty">No models loaded.</li>
                      ) : (
                        pModels.map((m, mIdx) => {
                          const checked = !hiddenSet.has(
                            modelKey(providerId, m.id)
                          );
                          const mKey = modelKey(providerId, m.id);
                          return (
                            <li
                              key={mKey}
                              draggable={Boolean(onModelPrefsChange)}
                              onDragStart={(e) => {
                                e.stopPropagation();
                                setDragModel({ providerId, modelId: m.id });
                                e.dataTransfer.effectAllowed = "move";
                              }}
                              onDragOver={(e) => {
                                if (
                                  !dragModel ||
                                  dragModel.providerId !== providerId ||
                                  dragModel.modelId === m.id
                                ) {
                                  return;
                                }
                                e.preventDefault();
                                e.stopPropagation();
                                setDragOverModelKey(mKey);
                              }}
                              onDragLeave={() => {
                                if (dragOverModelKey === mKey) {
                                  setDragOverModelKey(null);
                                }
                              }}
                              onDrop={(e) => {
                                e.preventDefault();
                                e.stopPropagation();
                                if (
                                  dragModel &&
                                  dragModel.providerId === providerId &&
                                  dragModel.modelId !== m.id
                                ) {
                                  reorderModel(
                                    providerId,
                                    modelIds,
                                    dragModel.modelId,
                                    m.id
                                  );
                                }
                                setDragModel(null);
                                setDragOverModelKey(null);
                              }}
                              onDragEnd={() => {
                                setDragModel(null);
                                setDragOverModelKey(null);
                              }}
                              className={`model-prefs-row ${
                                dragOverModelKey === mKey ? "is-drag-over" : ""
                              }`}
                              data-enabled={checked}
                            >
                              {onModelPrefsChange && (
                                <span
                                  className="model-prefs-drag-handle"
                                  title="Drag to reorder model"
                                >
                                  <GripVertical size={12} />
                                </span>
                              )}
                              <label className="model-prefs-check">
                                <input
                                  type="checkbox"
                                  checked={checked}
                                  onChange={() =>
                                    toggleModel(providerId, m.id)
                                  }
                                />
                                <span>{m.id}</span>
                              </label>
                              <div className="model-prefs-order-btns">
                                <button
                                  type="button"
                                  className="model-prefs-icon-btn"
                                  disabled={mIdx === 0}
                                  onClick={() =>
                                    moveModel(providerId, modelIds, mIdx, -1)
                                  }
                                  title="Move model up"
                                >
                                  <ArrowUp size={11} />
                                </button>
                                <button
                                  type="button"
                                  className="model-prefs-icon-btn"
                                  disabled={mIdx === pModels.length - 1}
                                  onClick={() =>
                                    moveModel(providerId, modelIds, mIdx, 1)
                                  }
                                  title="Move model down"
                                >
                                  <ArrowDown size={11} />
                                </button>
                              </div>
                            </li>
                          );
                        })
                      )}
                    </ul>
                  )}
                </div>
              );
            })}
          </div>
        );
      })()}

      <div className="external-api-form-title">
        {editingId ? `Edit provider "${editingId}"` : "Add provider"}
      </div>

      <div className="external-api-field">
        <label htmlFor="external-api-name">Provider name</label>
        <input
          id="external-api-name"
          type="text"
          className="external-api-input"
          value={providerName}
          disabled={disabled || editingId !== null}
          placeholder="openrouter, groq, my-vllm"
          spellCheck={false}
          autoComplete="off"
          onChange={(event) =>
            setProviderName(sanitizeProviderName(event.target.value))
          }
        />
        <small>Lowercase letters, numbers, and hyphens only (no spaces).</small>
      </div>

      <div className="external-api-field">
        <label htmlFor="external-api-base-url">Base URL</label>
        <input
          id="external-api-base-url"
          type="text"
          className="external-api-input"
          value={baseUrl}
          disabled={disabled}
          placeholder="https://api.openai.com/v1"
          spellCheck={false}
          autoComplete="off"
          onChange={(event) => setBaseUrl(event.target.value)}
        />
        <small>
          Include the <code>/v1</code> path if your server serves it there.
        </small>
      </div>

      <div className="external-api-field">
        <label htmlFor="external-api-key">API key</label>
        <input
          id="external-api-key"
          type="password"
          className="external-api-input"
          value={apiKey}
          disabled={disabled}
          placeholder={hasApiKey ? "••••••••••••••••  (saved)" : "sk-…"}
          spellCheck={false}
          autoComplete="off"
          onChange={(event) => setApiKey(event.target.value)}
        />
        <small>
          {hasApiKey
            ? "A key is saved. Leave this empty to keep it, or type a new one to replace it."
            : "Stored in the local database. Leave empty if your server needs no key."}
        </small>
      </div>

      {error && (
        <p className="settings-error" role="alert">
          {error}
        </p>
      )}
      {notice && (
        <p className="settings-notice" role="status">
          {notice}
        </p>
      )}

      <div className="external-api-actions">
        <button
          type="button"
          className="external-api-test"
          onClick={() => void handleTest()}
          disabled={disabled || isTesting || baseUrl.trim().length === 0}
        >
          {isTesting ? (
            <Loader2 className="is-spinning" size={13} />
          ) : (
            <Plug size={13} />
          )}
          {isTesting ? "Testing..." : "Test connection"}
        </button>

        <button
          type="button"
          className="external-api-save"
          onClick={() => void handleSave()}
          disabled={!canSave}
        >
          {editingId ? <Check size={13} /> : <Plus size={13} />}
          {editingId ? "Update" : "Add provider"}
        </button>

        {editingId && (
          <button
            type="button"
            className="external-api-clear"
            onClick={resetForm}
            disabled={disabled}
          >
            <X size={13} />
            Cancel
          </button>
        )}
      </div>
    </div>
  );
}
