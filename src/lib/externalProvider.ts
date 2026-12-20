import { invoke } from "@tauri-apps/api/core";

/** The name the external provider is known by. */
export const EXTERNAL_PROVIDER_ID = "external";

/** The name the local Ollama provider is known by. */
export const OLLAMA_PROVIDER_ID = "ollama";

/** The name the managed local Colibri MoE provider is known by. */
export const COLIBRI_PROVIDER_ID = "colibri";

/**
 * The external provider's settings, as the app sees them.
 *
 * The API key is never in here — the backend only tells the UI whether one is
 * stored, so a masked field can be shown without the key reaching the
 * frontend at all.
 */
export type ExternalProviderConfig = {
  providerId: string;
  baseUrl: string;
  model: string;
  hasApiKey: boolean;
};

/** A model the agent can be run against, and the provider that serves it. */
export type AgentModel = {
  id: string;
  provider: string;
  label: string;
};

/** Load all configured external providers. */
export async function listExternalProviders(): Promise<
  ExternalProviderConfig[]
> {
  return invoke<ExternalProviderConfig[]>("list_external_providers");
}

/** Create or update a named external provider. */
export async function upsertExternalProvider(input: {
  providerId: string;
  baseUrl: string;
  apiKey?: string | null;
  model?: string | null;
}): Promise<ExternalProviderConfig> {
  return invoke<ExternalProviderConfig>("upsert_external_provider", {
    providerId: input.providerId,
    baseUrl: input.baseUrl,
    apiKey: input.apiKey ?? null,
    model: input.model ?? null,
  });
}

/** Delete a named external provider. */
export async function deleteExternalProvider(providerId: string): Promise<void> {
  await invoke<void>("delete_external_provider", { providerId });
}

/** Load the external provider's settings. */
export async function getExternalProvider(): Promise<ExternalProviderConfig> {
  return invoke<ExternalProviderConfig>("get_external_provider");
}

/**
 * Save the external provider's settings.
 *
 * An empty `apiKey` keeps the key that is already stored, so the user does not
 * have to retype it after editing the URL. Pass `null` to leave it alone and
 * an empty string to clear it.
 */
export async function setExternalProvider(input: {
  baseUrl: string;
  apiKey?: string | null;
  model?: string | null;
}): Promise<ExternalProviderConfig> {
  return invoke<ExternalProviderConfig>("set_external_provider", {
    baseUrl: input.baseUrl,
    apiKey: input.apiKey ?? null,
    model: input.model ?? null,
  });
}

/** Remove the external provider's settings entirely. */
export async function clearExternalProvider(): Promise<void> {
  await invoke<void>("clear_external_provider");
}

/**
 * Check that the server answers, and return the models it offers.
 *
 * The base URL and key are passed in rather than read from the stored config,
 * so the user can test a server before saving it.
 */
export async function testExternalProvider(input: {
  providerId?: string | null;
  baseUrl?: string | null;
  apiKey?: string | null;
}): Promise<string[]> {
  return invoke<string[]>("test_external_provider", {
    providerId: input.providerId ?? null,
    baseUrl: input.baseUrl ?? null,
    apiKey: input.apiKey ?? null,
  });
}

/** List the models the external server offers. */
export async function listExternalProviderModels(): Promise<string[]> {
  return invoke<string[]>("list_external_provider_models");
}

/**
 * List every model the agent can be run against.
 *
 * Both the local Ollama service and the external API are included when both
 * are available. A provider that cannot be reached is skipped, so the list
 * still works while one of them is down.
 */
export async function listAgentModels(): Promise<AgentModel[]> {
  return invoke<AgentModel[]>("list_agent_models");
}

/**
 * Sanitize a provider name as the user types: lowercase, no spaces, only
 * letters, digits, and hyphens.
 */
export function sanitizeProviderName(raw: string): string {
  return raw
    .toLowerCase()
    .replace(/\s+/g, "-")
    .replace(/[^a-z0-9-]/g, "");
}

/** Whether a provider name is valid and not reserved. */
export function isValidProviderName(name: string): boolean {
  if (
    !name ||
    name === OLLAMA_PROVIDER_ID ||
    name === COLIBRI_PROVIDER_ID
  ) {
    return false;
  }
  if (name.startsWith("-") || name.endsWith("-")) return false;
  return /^[a-z0-9-]+$/.test(name);
}

/** Human-friendly group heading for a provider id. */
export function providerDisplayName(provider: string): string {
  if (provider === OLLAMA_PROVIDER_ID) return "Ollama";
  if (provider === COLIBRI_PROVIDER_ID) return "Colibri";
  if (provider === EXTERNAL_PROVIDER_ID) return "External";
  return provider;
}

export type AgentModelGroup = {
  provider: string;
  label: string;
  models: AgentModel[];
};

/** Group models by provider, keeping Ollama first and other providers in order. */
export function groupAgentModels(models: AgentModel[]): AgentModelGroup[] {
  const map = new Map<string, AgentModel[]>();
  for (const model of models) {
    const list = map.get(model.provider);
    if (list) {
      list.push(model);
    } else {
      map.set(model.provider, [model]);
    }
  }

  return Array.from(map.entries()).map(([provider, groupModels]) => ({
    provider,
    label: providerDisplayName(provider),
    models: groupModels,
  }));
}

/**
 * The label shown for a model in the dropdown.
 *
 * The model id alone is ambiguous when two providers offer the same one, so
 * the provider is spelled out.
 */
export function describeAgentModel(model: AgentModel): string {
  if (model.provider === OLLAMA_PROVIDER_ID) {
    return `${model.label} · Ollama`;
  }
  if (model.provider === COLIBRI_PROVIDER_ID) {
    return `${model.label} · Colibri`;
  }
  if (model.provider === EXTERNAL_PROVIDER_ID) {
    return `${model.label} · External`;
  }
  return model.label;
}
