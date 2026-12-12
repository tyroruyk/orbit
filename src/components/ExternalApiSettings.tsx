import { useCallback, useEffect, useState } from "react";
import { Check, Loader2, Pencil, Plug, PlugZap, Plus, Trash2, X } from "lucide-react";

import {
  deleteExternalProvider,
  isValidProviderName,
  listExternalProviders,
  sanitizeProviderName,
  testExternalProvider,
  upsertExternalProvider,
  type ExternalProviderConfig,
} from "../lib/externalProvider";

type ExternalApiSettingsProps = {
  /** Preloaded providers from App state so Settings renders instantaneously without waiting on IPC. */
  initialProviders?: ExternalProviderConfig[];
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
  onChanged,
}: ExternalApiSettingsProps) {
  const [providers, setProviders] = useState<ExternalProviderConfig[]>(
    () => initialProviders ?? []
  );
  const [editingId, setEditingId] = useState<string | null>(null);
  const [providerName, setProviderName] = useState("");
  const [baseUrl, setBaseUrl] = useState("");
  const [apiKey, setApiKey] = useState("");
  const [hasApiKey, setHasApiKey] = useState(false);
  const [isLoading, setIsLoading] = useState(() => initialProviders === undefined);
  const [isSaving, setIsSaving] = useState(false);
  const [isTesting, setIsTesting] = useState(false);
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

  const disabled = isLoading || isSaving;
  const canSave =
    !disabled &&
    isValidProviderName(sanitizeProviderName(providerName)) &&
    baseUrl.trim().length > 0;

  return (
    <div className="external-api">
      <p>
        Add one or more servers that speak the OpenAI chat-completions API —
        OpenAI, OpenRouter, LM Studio, vLLM, Groq, Together, and others.
        Providers added here are only available for the coding agent.
      </p>

      {providers.length > 0 && (
        <div className="external-api-list">
          {providers.map((provider) => (
            <div
              key={provider.providerId}
              className={`external-api-item ${
                editingId === provider.providerId ? "is-editing" : ""
              }`}
            >
              <div className="external-api-item-info">
                <span className="external-api-item-name">
                  <PlugZap size={12} />
                  {provider.providerId}
                </span>
                <span className="external-api-item-url" title={provider.baseUrl}>
                  {provider.baseUrl}
                </span>
              </div>
              <div className="external-api-item-actions">
                <button
                  type="button"
                  className="external-api-item-btn"
                  onClick={() => startEdit(provider)}
                  disabled={disabled}
                  title={`Edit ${provider.providerId}`}
                >
                  <Pencil size={12} />
                </button>
                <button
                  type="button"
                  className="external-api-item-btn external-api-item-delete"
                  onClick={() => void handleDelete(provider.providerId)}
                  disabled={disabled}
                  title={`Remove ${provider.providerId}`}
                >
                  <Trash2 size={12} />
                </button>
              </div>
            </div>
          ))}
        </div>
      )}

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
