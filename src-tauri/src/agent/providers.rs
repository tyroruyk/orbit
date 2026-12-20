//! The connection details for an external OpenAI-compatible API.
//!
//! ORBIT ships with the local Ollama service, but a user may also point it at
//! any server that speaks the OpenAI chat-completions API. The connection
//! details are global rather than per-workspace: there is one external
//! account, and the user configures it once.
//!
//! The API key is stored in the same SQLite database as everything else. That
//! is a deliberate trade — the OS keychain would be better, but it needs a
//! dependency and a keychain that is not always there — and it means the key
//! travels with a copied database.

use serde::{Deserialize, Serialize};
use sqlx::{Row, SqlitePool};

/// The name the external provider is known by in the model list.
pub const EXTERNAL_PROVIDER_ID: &str = "external";

/// Validate a user-chosen provider name: lowercase letters, digits, and hyphens
/// only, no spaces, and not the reserved `"ollama"` name.
pub fn validate_provider_name(raw: &str) -> Result<String, String> {
    let name = raw.trim().to_ascii_lowercase();
    if name.is_empty() {
        return Err("Provider name is required.".into());
    }
    if name == "ollama" {
        return Err("Provider name 'ollama' is reserved for the local Ollama service.".into());
    }
    if name == crate::colibri::COLIBRI_PROVIDER_ID {
        return Err(
            "Provider name 'colibri' is reserved for the managed local Colibri runtime.".into(),
        );
    }
    if !name
        .chars()
        .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
    {
        return Err(
            "Provider name must be lowercase letters, numbers, or hyphens (no spaces).".into(),
        );
    }
    if name.starts_with('-') || name.ends_with('-') {
        return Err("Provider name cannot start or end with a hyphen.".into());
    }
    Ok(name)
}

/// The connection details for an external API provider.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExternalProviderConfig {
    /// The unique lowercase identifier for this provider (e.g. "openrouter", "my-vllm").
    #[serde(default)]
    pub provider_id: String,
    /// The base URL of the API, without a trailing slash.
    pub base_url: String,
    /// The API key. Empty when the server needs none.
    ///
    /// This is never sent back to the frontend: [`PublicExternalProviderConfig`]
    /// is what the UI sees.
    pub api_key: String,
    /// The model the user picked, if any.
    pub model: String,
}

impl ExternalProviderConfig {
    /// True when there is enough here to talk to the server.
    pub fn is_configured(&self) -> bool {
        !self.base_url.trim().is_empty()
    }
}

/// The external provider config as the frontend sees it.
///
/// The API key is deliberately absent. The UI only needs to know whether one
/// is set, so it can show a masked field and let the user clear or replace it
/// without ever receiving the stored value.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PublicExternalProviderConfig {
    /// The name the frontend knows this provider by.
    pub provider_id: String,
    /// The base URL of the API.
    pub base_url: String,
    /// The model the user picked, if any.
    pub model: String,
    /// True when an API key is stored.
    pub has_api_key: bool,
}

impl From<&ExternalProviderConfig> for PublicExternalProviderConfig {
    fn from(config: &ExternalProviderConfig) -> Self {
        let provider_id = if config.provider_id.trim().is_empty() {
            EXTERNAL_PROVIDER_ID.to_string()
        } else {
            config.provider_id.clone()
        };
        Self {
            provider_id,
            base_url: config.base_url.clone(),
            model: config.model.clone(),
            has_api_key: !config.api_key.trim().is_empty(),
        }
    }
}

/// Create the tables that back external provider configs.
pub async fn ensure_external_provider_schema(pool: &SqlitePool) -> Result<(), String> {
    sqlx::query(
        "CREATE TABLE IF NOT EXISTS agent_external_provider ( \
         id INTEGER PRIMARY KEY CHECK (id = 1), \
         base_url TEXT NOT NULL DEFAULT '', \
         api_key TEXT NOT NULL DEFAULT '', \
         model TEXT NOT NULL DEFAULT '', \
         updated_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP )",
    )
    .execute(pool)
    .await
    .map_err(|error| error.to_string())?;

    sqlx::query(
        "CREATE TABLE IF NOT EXISTS agent_external_providers ( \
         provider_id TEXT PRIMARY KEY, \
         base_url TEXT NOT NULL DEFAULT '', \
         api_key TEXT NOT NULL DEFAULT '', \
         model TEXT NOT NULL DEFAULT '', \
         updated_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP )",
    )
    .execute(pool)
    .await
    .map_err(|error| error.to_string())?;

    // Migrate any legacy single-provider row into the multi-provider table once.
    sqlx::query(
        "INSERT OR IGNORE INTO agent_external_providers (provider_id, base_url, api_key, model, updated_at) \
         SELECT 'external', base_url, api_key, model, updated_at \
         FROM agent_external_provider WHERE id = 1 AND TRIM(base_url) != ''",
    )
    .execute(pool)
    .await
    .map_err(|error| error.to_string())?;

    Ok(())
}

/// List all configured external providers, sorted by provider name.
pub async fn list_external_providers(
    pool: &SqlitePool,
) -> Result<Vec<ExternalProviderConfig>, String> {
    ensure_external_provider_schema(pool).await?;

    let rows = sqlx::query(
        "SELECT provider_id, base_url, api_key, model \
         FROM agent_external_providers \
         WHERE TRIM(base_url) != '' \
         ORDER BY provider_id ASC",
    )
    .fetch_all(pool)
    .await
    .map_err(|error| error.to_string())?;

    Ok(rows
        .iter()
        .map(|row| ExternalProviderConfig {
            provider_id: row.get::<String, _>("provider_id"),
            base_url: row.get::<String, _>("base_url"),
            api_key: row.get::<String, _>("api_key"),
            model: row.get::<String, _>("model"),
        })
        .collect())
}

/// Load a single external provider by name.
pub async fn load_external_provider_by_id(
    pool: &SqlitePool,
    provider_id: &str,
) -> Result<Option<ExternalProviderConfig>, String> {
    ensure_external_provider_schema(pool).await?;

    let row = sqlx::query(
        "SELECT provider_id, base_url, api_key, model \
         FROM agent_external_providers WHERE provider_id = $1 LIMIT 1",
    )
    .bind(provider_id.trim())
    .fetch_optional(pool)
    .await
    .map_err(|error| error.to_string())?;

    Ok(row.map(|row| ExternalProviderConfig {
        provider_id: row.get::<String, _>("provider_id"),
        base_url: row.get::<String, _>("base_url"),
        api_key: row.get::<String, _>("api_key"),
        model: row.get::<String, _>("model"),
    }))
}

/// Insert or update a named external provider.
pub async fn upsert_external_provider(
    pool: &SqlitePool,
    config: &ExternalProviderConfig,
) -> Result<ExternalProviderConfig, String> {
    ensure_external_provider_schema(pool).await?;

    let provider_id = validate_provider_name(&config.provider_id)?;
    let base_url = config.base_url.trim().trim_end_matches('/').to_string();
    let model = config.model.trim().to_string();
    let api_key = config.api_key.trim().to_string();

    if base_url.is_empty() {
        return Err("Base URL is required.".into());
    }

    sqlx::query(
        "INSERT INTO agent_external_providers (provider_id, base_url, api_key, model) \
         VALUES ($1, $2, $3, $4) \
         ON CONFLICT(provider_id) DO UPDATE SET \
         base_url = excluded.base_url, \
         api_key = excluded.api_key, \
         model = excluded.model, \
         updated_at = CURRENT_TIMESTAMP",
    )
    .bind(&provider_id)
    .bind(&base_url)
    .bind(&api_key)
    .bind(&model)
    .execute(pool)
    .await
    .map_err(|error| error.to_string())?;

    Ok(ExternalProviderConfig {
        provider_id,
        base_url,
        api_key,
        model,
    })
}

/// Delete a named external provider.
pub async fn delete_external_provider(pool: &SqlitePool, provider_id: &str) -> Result<(), String> {
    ensure_external_provider_schema(pool).await?;
    let trimmed = provider_id.trim();
    sqlx::query("DELETE FROM agent_external_providers WHERE provider_id = $1")
        .bind(trimmed)
        .execute(pool)
        .await
        .map_err(|error| error.to_string())?;
    if trimmed == EXTERNAL_PROVIDER_ID {
        let _ = sqlx::query("DELETE FROM agent_external_provider WHERE id = 1")
            .execute(pool)
            .await;
    }
    Ok(())
}

/// Load the legacy single external provider config.
///
/// An unconfigured app has no row, which reads the same as an empty config.
pub async fn load_external_provider(pool: &SqlitePool) -> Result<ExternalProviderConfig, String> {
    ensure_external_provider_schema(pool).await?;

    let row = sqlx::query(
        "SELECT base_url, api_key, model FROM agent_external_provider WHERE id = 1 LIMIT 1",
    )
    .fetch_optional(pool)
    .await
    .map_err(|error| error.to_string())?;

    Ok(match row {
        Some(row) => ExternalProviderConfig {
            provider_id: EXTERNAL_PROVIDER_ID.to_string(),
            base_url: row.get::<String, _>("base_url"),
            api_key: row.get::<String, _>("api_key"),
            model: row.get::<String, _>("model"),
        },
        None => ExternalProviderConfig::default(),
    })
}

/// Save the external provider config.
///
/// An empty base URL clears the config: there is no point keeping a key for a
/// server that is no longer configured.
pub async fn save_external_provider(
    pool: &SqlitePool,
    config: &ExternalProviderConfig,
) -> Result<(), String> {
    ensure_external_provider_schema(pool).await?;

    let base_url = config.base_url.trim().trim_end_matches('/').to_string();
    let model = config.model.trim().to_string();
    let api_key = config.api_key.trim().to_string();

    if base_url.is_empty() {
        sqlx::query("DELETE FROM agent_external_provider WHERE id = 1")
            .execute(pool)
            .await
            .map_err(|error| error.to_string())?;
        return Ok(());
    }

    sqlx::query(
        "INSERT INTO agent_external_provider (id, base_url, api_key, model) \
         VALUES (1, $1, $2, $3) \
         ON CONFLICT(id) DO UPDATE SET \
         base_url = excluded.base_url, \
         api_key = excluded.api_key, \
         model = excluded.model, \
         updated_at = CURRENT_TIMESTAMP",
    )
    .bind(&base_url)
    .bind(&api_key)
    .bind(&model)
    .execute(pool)
    .await
    .map_err(|error| error.to_string())?;

    Ok(())
}

/// Clear the external provider config.
pub async fn clear_external_provider(pool: &SqlitePool) -> Result<(), String> {
    ensure_external_provider_schema(pool).await?;
    sqlx::query("DELETE FROM agent_external_provider WHERE id = 1")
        .execute(pool)
        .await
        .map_err(|error| error.to_string())?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    async fn test_pool() -> SqlitePool {
        let pool = SqlitePool::connect("sqlite::memory:").await.expect("pool");
        ensure_external_provider_schema(&pool)
            .await
            .expect("schema");
        pool
    }

    #[tokio::test]
    async fn an_unconfigured_app_has_no_config() {
        let pool = test_pool().await;
        let config = load_external_provider(&pool).await.expect("load");
        assert!(!config.is_configured());
        assert!(config.api_key.is_empty());
    }

    #[tokio::test]
    async fn stores_and_loads_the_config() {
        let pool = test_pool().await;
        let config = ExternalProviderConfig {
            base_url: "https://api.openai.com/v1".into(),
            api_key: "sk-test".into(),
            model: "gpt-4o".into(),
            ..Default::default()
        };
        save_external_provider(&pool, &config).await.expect("save");

        let loaded = load_external_provider(&pool).await.expect("load");
        assert_eq!(loaded.base_url, "https://api.openai.com/v1");
        assert_eq!(loaded.api_key, "sk-test");
        assert_eq!(loaded.model, "gpt-4o");
    }

    #[tokio::test]
    async fn saving_replaces_the_previous_config() {
        let pool = test_pool().await;
        save_external_provider(
            &pool,
            &ExternalProviderConfig {
                base_url: "https://one.example/v1".into(),
                api_key: "sk-one".into(),
                model: "a".into(),
                ..Default::default()
            },
        )
        .await
        .expect("save");

        save_external_provider(
            &pool,
            &ExternalProviderConfig {
                base_url: "https://two.example/v1".into(),
                api_key: "sk-two".into(),
                model: "b".into(),
                ..Default::default()
            },
        )
        .await
        .expect("save");

        let loaded = load_external_provider(&pool).await.expect("load");
        assert_eq!(loaded.base_url, "https://two.example/v1");
        assert_eq!(loaded.api_key, "sk-two");
    }

    #[tokio::test]
    async fn an_empty_base_url_clears_the_config() {
        let pool = test_pool().await;
        save_external_provider(
            &pool,
            &ExternalProviderConfig {
                base_url: "https://api.openai.com/v1".into(),
                api_key: "sk-test".into(),
                model: "gpt-4o".into(),
                ..Default::default()
            },
        )
        .await
        .expect("save");

        save_external_provider(&pool, &ExternalProviderConfig::default())
            .await
            .expect("save");

        let loaded = load_external_provider(&pool).await.expect("load");
        assert!(!loaded.is_configured());
        assert!(loaded.api_key.is_empty());
    }

    #[tokio::test]
    async fn a_trailing_slash_is_trimmed() {
        let pool = test_pool().await;
        save_external_provider(
            &pool,
            &ExternalProviderConfig {
                base_url: "https://api.openai.com/v1/".into(),
                api_key: "sk-test".into(),
                model: "gpt-4o".into(),
                ..Default::default()
            },
        )
        .await
        .expect("save");

        let loaded = load_external_provider(&pool).await.expect("load");
        assert_eq!(loaded.base_url, "https://api.openai.com/v1");
    }

    #[tokio::test]
    async fn the_public_config_never_carries_the_key() {
        let config = ExternalProviderConfig {
            base_url: "https://api.openai.com/v1".into(),
            api_key: "sk-secret".into(),
            model: "gpt-4o".into(),
            ..Default::default()
        };

        let public = PublicExternalProviderConfig::from(&config);
        assert!(public.has_api_key);
        assert_eq!(public.base_url, "https://api.openai.com/v1");

        // The key must not survive into what the frontend receives.
        let json = serde_json::to_string(&public).expect("serialize");
        assert!(!json.contains("sk-secret"), "{json}");
    }

    #[tokio::test]
    async fn clearing_removes_the_config() {
        let pool = test_pool().await;
        save_external_provider(
            &pool,
            &ExternalProviderConfig {
                base_url: "https://api.openai.com/v1".into(),
                api_key: "sk-test".into(),
                model: "gpt-4o".into(),
                ..Default::default()
            },
        )
        .await
        .expect("save");

        clear_external_provider(&pool).await.expect("clear");

        let loaded = load_external_provider(&pool).await.expect("load");
        assert!(!loaded.is_configured());
    }
}
