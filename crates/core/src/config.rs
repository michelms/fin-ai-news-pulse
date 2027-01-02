use chrono_tz::Tz;
use serde::Deserialize;

pub use crate::domain::models::{RegionCode, TopicCode};
use std::{
    collections::BTreeMap,
    env, fmt, fs,
    path::{Path, PathBuf},
    str::FromStr,
    time::Duration,
};
use thiserror::Error;

const DEFAULT_OPENAI_BASE_URL: &str = "https://api.openai.com/v1";
const DEFAULT_USER_AGENT: &str =
    "FinAINewsPulse/1.0 (+https://github.com/michelms/fin-ai-news-pulse)";

#[derive(Debug, Error)]
pub enum ConfigError {
    #[error("invalid value for {name}: {value:?} ({reason})")]
    InvalidValue {
        name: &'static str,
        value: String,
        reason: String,
    },
    #[error("LLM provider {provider} requires {variable}")]
    MissingCredential {
        provider: &'static str,
        variable: &'static str,
    },
    #[error("OPENAI_BASE_URL must be an absolute HTTP(S) URL with a host: {value:?} ({reason})")]
    InvalidOpenAiBaseUrl { value: String, reason: String },
    #[error("failed to read source configuration {path}: {source}")]
    ReadSources {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error("failed to parse source configuration {path}: {source}")]
    ParseSources {
        path: PathBuf,
        #[source]
        source: serde_yaml::Error,
    },
    #[error("invalid source configuration: {0}")]
    InvalidSources(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LlmProvider {
    Gemini,
    OpenAi,
    None,
}

impl LlmProvider {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Gemini => "gemini",
            Self::OpenAi => "openai",
            Self::None => "none",
        }
    }

    fn parse(value: Option<String>) -> Result<Self, ConfigError> {
        let normalized = value.unwrap_or_else(|| "none".to_owned()).to_lowercase();
        match normalized.as_str() {
            "gemini" => Ok(Self::Gemini),
            "openai" => Ok(Self::OpenAi),
            "none" => Ok(Self::None),
            _ => Err(ConfigError::InvalidValue {
                name: "LLM_PROVIDER",
                value: normalized,
                reason: "expected gemini, openai, or none".to_owned(),
            }),
        }
    }
}

impl fmt::Display for LlmProvider {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.as_str())
    }
}

#[derive(Debug, Clone)]
pub struct Settings {
    pub root_dir: PathBuf,
    pub data_dir: PathBuf,
    pub cache_dir: PathBuf,
    pub db_path: PathBuf,
    pub sources_path: PathBuf,
    pub app_name: String,
    pub app_version: String,
    pub market_tz: Tz,
    pub max_items_per_feed: usize,
    pub request_timeout: Duration,
    pub user_agent: String,
    pub window_days: u8,
    pub market_enabled: bool,
    pub market_cache_ttl: Duration,
    pub market_timeout: Duration,
    pub market_max_assets: usize,
    pub llm_provider: LlmProvider,
    pub llm_model: String,
    pub llm_max_articles: usize,
    pub llm_temperature: f64,
    pub llm_max_tokens: u32,
    pub gemini_api_key: Option<String>,
    pub openai_api_key: Option<String>,
    pub openai_base_url: String,
    pub recency_half_life_hours: f64,
    pub cluster_similarity_threshold: f64,
    pub auto_ingest: bool,
    pub auto_ingest_stale_minutes: u64,
}

impl Settings {
    /// Read settings exclusively from process environment variables.
    ///
    /// No `.env` file is loaded implicitly. Provider selection is explicit;
    /// omitting `LLM_PROVIDER` selects `none` rather than probing credentials.
    pub fn from_env() -> Result<Self, ConfigError> {
        Self::from_lookup(|name| env::var(name).ok())
    }

    /// Build settings from an explicit lookup function.
    ///
    /// Native binaries pass process environment variables via [`Settings::from_env`];
    /// the Cloudflare Worker passes Cloudflare `[vars]` and secrets instead.
    pub fn from_lookup<F>(lookup: F) -> Result<Self, ConfigError>
    where
        F: Fn(&str) -> Option<String>,
    {
        let root_dir = optional_string(&lookup, "FIN_AI_ROOT_DIR")
            .map(PathBuf::from)
            .unwrap_or_else(default_root_dir);
        let data_dir = optional_string(&lookup, "DATA_DIR")
            .map(PathBuf::from)
            .unwrap_or_else(|| root_dir.join("data"));
        let cache_dir = optional_string(&lookup, "CACHE_DIR")
            .map(PathBuf::from)
            .unwrap_or_else(|| data_dir.join("cache"));
        let db_path = optional_string(&lookup, "DB_PATH")
            .map(PathBuf::from)
            .unwrap_or_else(|| data_dir.join("news_pulse.db"));
        let sources_path = optional_string(&lookup, "SOURCES_CONFIG_PATH")
            .map(PathBuf::from)
            .unwrap_or_else(|| root_dir.join("config").join("sources.yaml"));

        let llm_provider = LlmProvider::parse(optional_string(&lookup, "LLM_PROVIDER"))?;
        let gemini_api_key = optional_string(&lookup, "GEMINI_API_KEY");
        let openai_api_key = optional_string(&lookup, "OPENAI_API_KEY");
        let openai_base_url = openai_base_url(optional_string(&lookup, "OPENAI_BASE_URL"))?;

        match llm_provider {
            LlmProvider::Gemini if gemini_api_key.is_none() => {
                return Err(ConfigError::MissingCredential {
                    provider: "gemini",
                    variable: "GEMINI_API_KEY",
                });
            }
            LlmProvider::OpenAi if openai_api_key.is_none() => {
                return Err(ConfigError::MissingCredential {
                    provider: "openai",
                    variable: "OPENAI_API_KEY",
                });
            }
            _ => {}
        }

        let settings = Self {
            root_dir,
            data_dir,
            cache_dir,
            db_path,
            sources_path,
            app_name: "Fin-AI News Pulse".to_owned(),
            app_version: "1.0.0".to_owned(),
            market_tz: chrono_tz::America::Sao_Paulo,
            max_items_per_feed: parse_env(&lookup, "MAX_ITEMS_PER_FEED", 30_usize)?,
            request_timeout: duration_env(&lookup, "REQUEST_TIMEOUT", 20.0)?,
            user_agent: DEFAULT_USER_AGENT.to_owned(),
            window_days: parse_env(&lookup, "WINDOW_DAYS", 3_u8)?,
            market_enabled: bool_env(&lookup, "MARKET_DATA_ENABLED", true)?,
            market_cache_ttl: Duration::from_secs(parse_env(&lookup, "MARKET_CACHE_TTL", 900_u64)?),
            market_timeout: duration_env(&lookup, "MARKET_TIMEOUT", 12.0)?,
            market_max_assets: parse_env(&lookup, "MARKET_MAX_ASSETS", 14_usize)?,
            llm_provider,
            llm_model: optional_string(&lookup, "LLM_MODEL")
                .unwrap_or_else(|| "gemini-2.5-flash".to_owned()),
            llm_max_articles: parse_env(&lookup, "LLM_MAX_ARTICLES", 24_usize)?,
            llm_temperature: parse_env(&lookup, "LLM_TEMPERATURE", 0.65_f64)?,
            llm_max_tokens: parse_env(&lookup, "LLM_MAX_TOKENS", 4096_u32)?,
            gemini_api_key,
            openai_api_key,
            openai_base_url,
            recency_half_life_hours: parse_env(&lookup, "RECENCY_HALF_LIFE_HOURS", 18.0_f64)?,
            cluster_similarity_threshold: parse_env(
                &lookup,
                "CLUSTER_SIMILARITY_THRESHOLD",
                0.22_f64,
            )?,
            auto_ingest: bool_env(&lookup, "AUTO_INGEST", true)?,
            auto_ingest_stale_minutes: parse_env(&lookup, "AUTO_INGEST_STALE_MINUTES", 45_u64)?,
        };

        validate_finite_range(
            "LLM_TEMPERATURE",
            settings.llm_temperature,
            0.0,
            f64::INFINITY,
        )?;
        validate_finite_range(
            "RECENCY_HALF_LIFE_HOURS",
            settings.recency_half_life_hours,
            f64::MIN_POSITIVE,
            f64::INFINITY,
        )?;
        validate_finite_range(
            "CLUSTER_SIMILARITY_THRESHOLD",
            settings.cluster_similarity_threshold,
            0.0,
            1.0,
        )?;

        tracing::info!(
            provider = settings.llm_provider.as_str(),
            model = %settings.llm_model,
            "LLM provider resolved"
        );
        Ok(settings)
    }
}

fn default_root_dir() -> PathBuf {
    let manifest = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    // The core crate lives in `<repo>/crates/core`; native binaries and the
    // repository `config/`, `data/` and `static/` directories are rooted at the
    // workspace parent.
    let is_core_crate = manifest.file_name().is_some_and(|name| name == "core")
        && manifest
            .parent()
            .and_then(Path::file_name)
            .is_some_and(|name| name == "crates");
    if is_core_crate && let Some(root) = manifest.parent().and_then(Path::parent) {
        return root.to_path_buf();
    }
    manifest
}

fn optional_string<F>(lookup: &F, name: &str) -> Option<String>
where
    F: Fn(&str) -> Option<String>,
{
    lookup(name)
        .map(|value| value.trim().to_owned())
        .filter(|value| !value.is_empty())
}

fn parse_env<T, F>(lookup: &F, name: &'static str, default: T) -> Result<T, ConfigError>
where
    T: FromStr,
    T::Err: fmt::Display,
    F: Fn(&str) -> Option<String>,
{
    match optional_string(lookup, name) {
        Some(value) => value
            .parse::<T>()
            .map_err(|error| ConfigError::InvalidValue {
                name,
                value,
                reason: error.to_string(),
            }),
        None => Ok(default),
    }
}

fn bool_env<F>(lookup: &F, name: &'static str, default: bool) -> Result<bool, ConfigError>
where
    F: Fn(&str) -> Option<String>,
{
    let Some(value) = optional_string(lookup, name) else {
        return Ok(default);
    };
    match value.to_lowercase().as_str() {
        "1" | "true" | "yes" | "on" => Ok(true),
        "0" | "false" | "no" | "off" => Ok(false),
        _ => Err(ConfigError::InvalidValue {
            name,
            value,
            reason: "expected 1/0, true/false, yes/no, or on/off".to_owned(),
        }),
    }
}

fn duration_env<F>(lookup: &F, name: &'static str, default: f64) -> Result<Duration, ConfigError>
where
    F: Fn(&str) -> Option<String>,
{
    let seconds = parse_env(lookup, name, default)?;
    Duration::try_from_secs_f64(seconds).map_err(|error| ConfigError::InvalidValue {
        name,
        value: seconds.to_string(),
        reason: error.to_string(),
    })
}

fn validate_finite_range(
    name: &'static str,
    value: f64,
    minimum: f64,
    maximum: f64,
) -> Result<(), ConfigError> {
    if value.is_finite() && (minimum..=maximum).contains(&value) {
        return Ok(());
    }
    Err(ConfigError::InvalidValue {
        name,
        value: value.to_string(),
        reason: format!("expected a finite value in {minimum}..={maximum}"),
    })
}

fn openai_base_url(value: Option<String>) -> Result<String, ConfigError> {
    let value = value.unwrap_or_else(|| DEFAULT_OPENAI_BASE_URL.to_owned());
    let normalized = value.trim_end_matches('/').to_owned();
    let parsed =
        reqwest::Url::parse(&normalized).map_err(|error| ConfigError::InvalidOpenAiBaseUrl {
            value: normalized.clone(),
            reason: error.to_string(),
        })?;

    if !matches!(parsed.scheme(), "http" | "https") || parsed.host_str().is_none() {
        return Err(ConfigError::InvalidOpenAiBaseUrl {
            value: normalized,
            reason: "scheme must be http or https and a host is required".to_owned(),
        });
    }
    Ok(normalized)
}

#[derive(Debug, Clone, Deserialize)]
pub struct RegionConfig {
    pub label: String,
    pub base_weight: f64,
}

#[derive(Debug, Clone, Deserialize)]
pub struct FeedSource {
    pub name: String,
    pub url: String,
    pub region: RegionCode,
    pub default_topic: TopicCode,
    #[serde(default = "default_priority")]
    pub priority: f64,
}

const fn default_priority() -> f64 {
    1.0
}

#[derive(Debug, Clone, Deserialize)]
pub struct SourcesConfig {
    pub regions: BTreeMap<RegionCode, RegionConfig>,
    pub feeds: Vec<FeedSource>,
}

impl SourcesConfig {
    pub fn load(path: impl AsRef<Path>) -> Result<Self, ConfigError> {
        let path = path.as_ref();
        let yaml = fs::read_to_string(path).map_err(|source| ConfigError::ReadSources {
            path: path.to_path_buf(),
            source,
        })?;
        let config: Self =
            serde_yaml::from_str(&yaml).map_err(|source| ConfigError::ParseSources {
                path: path.to_path_buf(),
                source,
            })?;
        config.validate()?;
        Ok(config)
    }

    /// Parse and validate source configuration from an in-memory YAML string.
    ///
    /// Used by the Cloudflare Worker, which embeds `config/sources.yaml` at
    /// compile time because the edge runtime has no filesystem.
    pub fn from_yaml_str(yaml: &str) -> Result<Self, ConfigError> {
        let config: Self = serde_yaml::from_str(yaml).map_err(|source| {
            ConfigError::InvalidSources(format!("failed to parse YAML: {source}"))
        })?;
        config.validate()?;
        Ok(config)
    }

    fn validate(&self) -> Result<(), ConfigError> {
        if self.feeds.is_empty() {
            return Err(ConfigError::InvalidSources(
                "at least one feed is required".to_owned(),
            ));
        }
        for (region, config) in &self.regions {
            if !config.base_weight.is_finite() || config.base_weight <= 0.0 {
                return Err(ConfigError::InvalidSources(format!(
                    "region {region:?} must have a positive finite base_weight"
                )));
            }
        }
        for feed in &self.feeds {
            if feed.name.trim().is_empty() || feed.url.trim().is_empty() {
                return Err(ConfigError::InvalidSources(
                    "feed name and URL must not be empty".to_owned(),
                ));
            }
            if !feed.priority.is_finite() || !(0.1..=3.0).contains(&feed.priority) {
                return Err(ConfigError::InvalidSources(format!(
                    "feed {:?} priority must be in 0.1..=3.0",
                    feed.name
                )));
            }
            if !self.regions.contains_key(&feed.region) {
                return Err(ConfigError::InvalidSources(format!(
                    "feed {:?} references undefined region {:?}",
                    feed.name, feed.region
                )));
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    fn settings(values: HashMap<&str, &str>) -> Result<Settings, ConfigError> {
        Settings::from_lookup(|name| values.get(name).map(|value| (*value).to_owned()))
    }

    #[test]
    fn defaults_are_offline_and_match_product_windows() {
        let settings = settings(HashMap::new()).expect("default settings must be valid");

        assert_eq!(settings.llm_provider, LlmProvider::None);
        assert_eq!(settings.window_days, 3);
        assert_eq!(settings.cluster_similarity_threshold, 0.22);
        assert_eq!(settings.openai_base_url, DEFAULT_OPENAI_BASE_URL);
        assert!(settings.sources_path.ends_with("config/sources.yaml"));
    }

    #[test]
    fn clustering_threshold_is_read_from_environment() {
        let settings = settings(HashMap::from([("CLUSTER_SIMILARITY_THRESHOLD", "0.31")]))
            .expect("valid threshold");
        assert_eq!(settings.cluster_similarity_threshold, 0.31);
    }

    #[test]
    fn explicit_gemini_provider_requires_credentials() {
        let error = settings(HashMap::from([("LLM_PROVIDER", "gemini")]))
            .expect_err("Gemini without a key must fail");
        assert!(matches!(
            error,
            ConfigError::MissingCredential {
                provider: "gemini",
                variable: "GEMINI_API_KEY"
            }
        ));

        let settings = settings(HashMap::from([
            ("LLM_PROVIDER", "gemini"),
            ("GEMINI_API_KEY", "secret"),
        ]))
        .expect("explicit Gemini configuration must be valid");
        assert_eq!(settings.llm_provider, LlmProvider::Gemini);
    }

    #[test]
    fn openai_requires_an_absolute_http_base_url() {
        for invalid in ["/v1", "v1", "ftp://example.com/v1", "https://"] {
            let error = settings(HashMap::from([
                ("LLM_PROVIDER", "openai"),
                ("OPENAI_API_KEY", "secret"),
                ("OPENAI_BASE_URL", invalid),
            ]))
            .expect_err("invalid OpenAI base URL must fail");
            assert!(matches!(error, ConfigError::InvalidOpenAiBaseUrl { .. }));
        }

        let settings = settings(HashMap::from([
            ("LLM_PROVIDER", "openai"),
            ("OPENAI_API_KEY", "secret"),
            ("OPENAI_BASE_URL", "http://127.0.0.1:11434/v1/"),
        ]))
        .expect("absolute local HTTP endpoint must be valid");
        assert_eq!(settings.llm_provider, LlmProvider::OpenAi);
        assert_eq!(settings.openai_base_url, "http://127.0.0.1:11434/v1");
    }

    #[test]
    fn repository_sources_yaml_loads_with_region_weights() {
        let path = default_root_dir().join("config").join("sources.yaml");
        let sources = SourcesConfig::load(path).expect("repository sources YAML must load");

        let embedded = SourcesConfig::from_yaml_str(include_str!("../../../config/sources.yaml"))
            .expect("embedded sources YAML must load");
        assert_eq!(embedded.feeds.len(), sources.feeds.len());

        assert_eq!(sources.feeds.len(), 13);
        assert_eq!(
            sources.regions.get(&RegionCode::Br).map(|r| r.base_weight),
            Some(1.5)
        );
        assert!(
            sources
                .feeds
                .iter()
                .all(|feed| sources.regions.contains_key(&feed.region))
        );
    }
}
