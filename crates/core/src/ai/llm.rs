//! Async, provider-explicit LLM access with bounded prompts and graceful fallback.
//!
//! Provider failures are deliberately contained: callers can use [`LlmClient::generate`]
//! when `None` should select the deterministic editorial renderer, or
//! [`LlmClient::generate_detailed`] when they need the upstream error for diagnostics.

use crate::config::{LlmProvider, Settings};
use backon::{ExponentialBuilder, Retryable};
use reqwest::{StatusCode, header};
use serde::Serialize;
use serde_json::{Value, json};
use std::{env, time::Duration};
use thiserror::Error;

const DEFAULT_MAX_INPUT_TOKENS: usize = 12_000;
const CHARS_PER_TOKEN: usize = 4;
const PROVIDER_TIMEOUT: Duration = Duration::from_secs(90);
const GEMINI_ENDPOINT: &str = "https://generativelanguage.googleapis.com/v1beta/models";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PromptBudget {
    /// Conservative input-token ceiling. Tokens are estimated at four Unicode
    /// scalar values each; provider-side tokenizers may still be denser.
    pub max_input_tokens: usize,
}

impl Default for PromptBudget {
    fn default() -> Self {
        Self {
            max_input_tokens: DEFAULT_MAX_INPUT_TOKENS,
        }
    }
}

impl PromptBudget {
    #[must_use]
    pub const fn new(max_input_tokens: usize) -> Self {
        Self { max_input_tokens }
    }

    #[must_use]
    pub const fn max_chars(self) -> usize {
        self.max_input_tokens.saturating_mul(CHARS_PER_TOKEN)
    }
}

#[must_use]
pub fn estimated_tokens(text: &str) -> usize {
    text.chars().count().div_ceil(CHARS_PER_TOKEN)
}

fn take_chars(text: &str, limit: usize) -> String {
    text.chars().take(limit).collect()
}

fn tail_chars(text: &str, limit: usize) -> String {
    let count = text.chars().count();
    text.chars().skip(count.saturating_sub(limit)).collect()
}

/// Bound a prompt without splitting UTF-8 or discarding the final instructions.
///
/// Large story digests are removed from the middle, preserving both the editorial
/// rules at the beginning and the output contract at the end. The returned text
/// always fits the same conservative character/token budget.
#[must_use]
pub fn budget_prompt(prompt: &str, budget: PromptBudget) -> String {
    budget_prompt_chars(prompt, budget.max_chars())
}

fn budget_prompt_chars(prompt: &str, max_chars: usize) -> String {
    let prompt = prompt.trim();
    let char_count = prompt.chars().count();
    if char_count <= max_chars {
        return prompt.to_owned();
    }
    if max_chars == 0 {
        return String::new();
    }

    let marker = "\n\n[... material excedente removido pelo limite de prompt ...]\n\n";
    let marker_chars = marker.chars().count();
    if max_chars <= marker_chars {
        return take_chars(prompt, max_chars);
    }

    let available = max_chars - marker_chars;
    let head_len = available * 3 / 5;
    let tail_len = available - head_len;
    let result = format!(
        "{}{}{}",
        take_chars(prompt, head_len),
        marker,
        tail_chars(prompt, tail_len)
    );
    debug_assert!(result.chars().count() <= max_chars);
    result
}

fn budget_messages(
    prompt: &str,
    system: Option<&str>,
    budget: PromptBudget,
) -> (String, Option<String>) {
    let system = system.map(str::trim).filter(|text| !text.is_empty());
    let separator_chars = if system.is_some() { 7 } else { 0 };
    let system_chars = system.map_or(0, |text| text.chars().count());
    if prompt.trim().chars().count() + system_chars + separator_chars <= budget.max_chars() {
        return (prompt.trim().to_owned(), system.map(str::to_owned));
    }

    // Keep a small system prompt intact. An unusually large system prompt receives
    // at most one third of the total budget, leaving room for source material.
    let max_chars = budget.max_chars();
    let system_limit = system_chars.min(max_chars / 3);
    let budgeted_system = system.map(|text| budget_prompt_chars(text, system_limit));
    let actual_system_chars = budgeted_system
        .as_ref()
        .map_or(0, |text| text.chars().count());
    let remaining = max_chars.saturating_sub(actual_system_chars + separator_chars);
    (budget_prompt_chars(prompt, remaining), budgeted_system)
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct LlmResult {
    pub text: String,
    pub provider: String,
    pub model: String,
}

impl LlmResult {
    #[must_use]
    pub fn metadata(&self) -> Value {
        json!({
            "provider": self.provider,
            "model": self.model,
            "chars": self.text.chars().count(),
        })
    }
}

#[derive(Debug, Clone, Copy, Default)]
pub struct GenerateOptions {
    pub temperature: Option<f64>,
    pub max_tokens: Option<u32>,
    pub prompt_budget: PromptBudget,
}

#[derive(Debug, Error)]
pub enum LlmError {
    #[error("invalid LLM provider configuration: {0}")]
    Configuration(String),
    #[error("LLM transport error: {0}")]
    Transport(#[from] reqwest::Error),
    #[error("LLM provider returned HTTP {status}: {body}")]
    HttpStatus { status: StatusCode, body: String },
    #[error("LLM provider returned an invalid response: {0}")]
    InvalidResponse(String),
}

impl LlmError {
    #[must_use]
    pub fn is_transient(&self) -> bool {
        match self {
            Self::Transport(error) => {
                #[cfg(not(target_arch = "wasm32"))]
                {
                    error.is_timeout()
                        || error.is_connect()
                        || error.is_request()
                        || error.is_body()
                }
                #[cfg(target_arch = "wasm32")]
                {
                    error.is_timeout() || error.is_request() || error.is_body()
                }
            }
            Self::HttpStatus { status, .. } => {
                *status == StatusCode::TOO_MANY_REQUESTS || status.is_server_error()
            }
            Self::Configuration(_) | Self::InvalidResponse(_) => false,
        }
    }
}

#[derive(Debug, Clone)]
pub struct LlmClient {
    client: reqwest::Client,
    provider: LlmProvider,
    model: String,
    openai_model: String,
    temperature: f64,
    max_tokens: u32,
    max_articles: usize,
    gemini_api_key: Option<String>,
    openai_api_key: Option<String>,
    openai_base_url: String,
}

impl LlmClient {
    #[must_use]
    pub fn new(settings: &Settings) -> Self {
        let openai_model = env::var("OPENAI_MODEL")
            .ok()
            .map(|value| value.trim().to_owned())
            .filter(|value| !value.is_empty())
            .unwrap_or_else(|| "gpt-4o-mini".to_owned());
        Self {
            client: reqwest::Client::new(),
            provider: settings.llm_provider,
            model: settings.llm_model.clone(),
            openai_model,
            temperature: settings.llm_temperature,
            max_tokens: settings.llm_max_tokens,
            max_articles: settings.llm_max_articles,
            gemini_api_key: settings.gemini_api_key.clone(),
            openai_api_key: settings.openai_api_key.clone(),
            openai_base_url: settings.openai_base_url.trim_end_matches('/').to_owned(),
        }
    }

    #[must_use]
    pub const fn provider(&self) -> LlmProvider {
        self.provider
    }

    #[must_use]
    pub const fn available(&self) -> bool {
        !matches!(self.provider, LlmProvider::None)
    }

    #[must_use]
    pub const fn max_articles(&self) -> usize {
        self.max_articles
    }

    #[must_use]
    pub fn model(&self) -> &str {
        match self.provider {
            LlmProvider::OpenAi => &self.openai_model,
            LlmProvider::Gemini | LlmProvider::None => &self.model,
        }
    }

    /// Generate text, returning `None` for disabled providers and every upstream
    /// failure. This is the editorial engine's deterministic-fallback contract.
    pub async fn generate(&self, prompt: &str, system: Option<&str>) -> Option<LlmResult> {
        self.generate_with_options(prompt, system, GenerateOptions::default())
            .await
            .ok()
            .flatten()
    }

    pub async fn generate_with_options(
        &self,
        prompt: &str,
        system: Option<&str>,
        options: GenerateOptions,
    ) -> Result<Option<LlmResult>, LlmError> {
        self.generate_detailed(prompt, system, options)
            .await
            .or_else(|error| {
                tracing::warn!(provider = self.provider.as_str(), %error, "LLM generation failed");
                Ok(None)
            })
    }

    /// Detailed variant for health checks and tests. `Ok(None)` means the explicit
    /// `none` provider; errors are retried only for transport failures and 429/5xx.
    pub async fn generate_detailed(
        &self,
        prompt: &str,
        system: Option<&str>,
        options: GenerateOptions,
    ) -> Result<Option<LlmResult>, LlmError> {
        if !self.available() {
            return Ok(None);
        }
        if self.provider == LlmProvider::Gemini
            && self.gemini_api_key.as_deref().is_none_or(str::is_empty)
        {
            return Err(LlmError::Configuration(
                "GEMINI_API_KEY is required".to_owned(),
            ));
        }
        if self.provider == LlmProvider::OpenAi {
            if self.openai_api_key.as_deref().is_none_or(str::is_empty) {
                return Err(LlmError::Configuration(
                    "OPENAI_API_KEY is required".to_owned(),
                ));
            }
            validate_openai_base_url(&self.openai_base_url)?;
        }

        let (prompt, system) = budget_messages(prompt, system, options.prompt_budget);
        let temperature = options.temperature.unwrap_or(self.temperature);
        let max_tokens = options.max_tokens.unwrap_or(self.max_tokens);
        let operation = || self.generate_once(&prompt, system.as_deref(), temperature, max_tokens);
        let result = operation
            .retry(
                ExponentialBuilder::default()
                    .with_min_delay(Duration::from_millis(250))
                    .with_max_delay(Duration::from_secs(4))
                    .with_max_times(2)
                    .with_jitter(),
            )
            .when(LlmError::is_transient)
            .await?;
        Ok(Some(result))
    }

    async fn generate_once(
        &self,
        prompt: &str,
        system: Option<&str>,
        temperature: f64,
        max_tokens: u32,
    ) -> Result<LlmResult, LlmError> {
        match self.provider {
            LlmProvider::Gemini => {
                self.generate_gemini(prompt, system, temperature, max_tokens)
                    .await
            }
            LlmProvider::OpenAi => {
                self.generate_openai(prompt, system, temperature, max_tokens)
                    .await
            }
            LlmProvider::None => Err(LlmError::Configuration(
                "the none provider cannot generate text".to_owned(),
            )),
        }
    }

    async fn generate_gemini(
        &self,
        prompt: &str,
        system: Option<&str>,
        temperature: f64,
        max_tokens: u32,
    ) -> Result<LlmResult, LlmError> {
        let contents = system.map_or_else(
            || prompt.to_owned(),
            |system| format!("{system}\n\n---\n\n{prompt}"),
        );
        let model = self.model.strip_prefix("models/").unwrap_or(&self.model);
        let url = format!("{GEMINI_ENDPOINT}/{model}:generateContent");
        let response = self
            .client
            .post(url)
            .timeout(PROVIDER_TIMEOUT)
            .header(
                "x-goog-api-key",
                self.gemini_api_key.as_deref().unwrap_or_default(),
            )
            .header(header::CONTENT_TYPE, "application/json")
            .json(&json!({
                "contents": [{"role": "user", "parts": [{"text": contents}]}],
                "generationConfig": {
                    "temperature": temperature,
                    "maxOutputTokens": max_tokens,
                }
            }))
            .send()
            .await?;
        let payload = checked_json(response).await?;
        let text = payload
            .pointer("/candidates/0/content/parts")
            .and_then(Value::as_array)
            .map(|parts| {
                parts
                    .iter()
                    .filter_map(|part| part.get("text").and_then(Value::as_str))
                    .collect::<Vec<_>>()
                    .join("")
            })
            .unwrap_or_default()
            .trim()
            .to_owned();
        if text.is_empty() {
            return Err(LlmError::InvalidResponse(
                "Gemini returned no candidate text".to_owned(),
            ));
        }
        Ok(LlmResult {
            text,
            provider: "gemini".to_owned(),
            model: self.model.clone(),
        })
    }

    async fn generate_openai(
        &self,
        prompt: &str,
        system: Option<&str>,
        temperature: f64,
        max_tokens: u32,
    ) -> Result<LlmResult, LlmError> {
        // Revalidate at call time, matching the Python safeguard against posting
        // to a relative path on the application server itself.
        validate_openai_base_url(&self.openai_base_url)?;
        let mut messages = Vec::new();
        if let Some(system) = system {
            messages.push(json!({"role": "system", "content": system}));
        }
        messages.push(json!({"role": "user", "content": prompt}));
        let response = self
            .client
            .post(format!("{}/chat/completions", self.openai_base_url))
            .timeout(PROVIDER_TIMEOUT)
            .bearer_auth(self.openai_api_key.as_deref().unwrap_or_default())
            .header(header::CONTENT_TYPE, "application/json")
            .json(&json!({
                "model": self.openai_model,
                "messages": messages,
                "temperature": temperature,
                "max_tokens": max_tokens,
            }))
            .send()
            .await?;
        let payload = checked_json(response).await?;
        let text = payload
            .pointer("/choices/0/message/content")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .trim()
            .to_owned();
        if text.is_empty() {
            return Err(LlmError::InvalidResponse(
                "OpenAI-compatible provider returned no message content".to_owned(),
            ));
        }
        Ok(LlmResult {
            text,
            provider: "openai".to_owned(),
            model: self.openai_model.clone(),
        })
    }
}

fn validate_openai_base_url(value: &str) -> Result<(), LlmError> {
    let parsed = reqwest::Url::parse(value)
        .map_err(|error| LlmError::Configuration(format!("invalid OPENAI_BASE_URL: {error}")))?;
    if !matches!(parsed.scheme(), "http" | "https") || parsed.host_str().is_none() {
        return Err(LlmError::Configuration(
            "OPENAI_BASE_URL must be an absolute HTTP(S) URL with a host".to_owned(),
        ));
    }
    Ok(())
}

async fn checked_json(response: reqwest::Response) -> Result<Value, LlmError> {
    let status = response.status();
    if !status.is_success() {
        let body = response
            .text()
            .await
            .map(|body| take_chars(&body, 500))
            .unwrap_or_else(|_| "unable to read response body".to_owned());
        return Err(LlmError::HttpStatus { status, body });
    }
    response.json::<Value>().await.map_err(LlmError::Transport)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prompt_budget_is_unicode_safe_and_keeps_final_instructions() {
        let prompt = format!(
            "regras iniciais\n{}\nTAREFA: preserve o contrato final",
            "história com acentuação ".repeat(500)
        );
        let budget = PromptBudget::new(100);
        let bounded = budget_prompt(&prompt, budget);

        assert!(bounded.chars().count() <= budget.max_chars());
        assert!(estimated_tokens(&bounded) <= budget.max_input_tokens);
        assert!(bounded.starts_with("regras iniciais"));
        assert!(bounded.ends_with("TAREFA: preserve o contrato final"));
        assert!(bounded.contains("material excedente removido"));
    }

    #[test]
    fn short_prompt_is_not_changed() {
        let prompt = "  material pequeno  ";
        assert_eq!(
            budget_prompt(prompt, PromptBudget::new(20)),
            "material pequeno"
        );
        assert_eq!(budget_prompt("abcdef", PromptBudget::new(0)), "");
    }

    #[test]
    fn transient_classifier_only_retries_rate_limits_server_and_transport_classes() {
        assert!(
            LlmError::HttpStatus {
                status: StatusCode::TOO_MANY_REQUESTS,
                body: String::new(),
            }
            .is_transient()
        );
        assert!(
            LlmError::HttpStatus {
                status: StatusCode::BAD_GATEWAY,
                body: String::new(),
            }
            .is_transient()
        );
        assert!(
            !LlmError::HttpStatus {
                status: StatusCode::BAD_REQUEST,
                body: String::new(),
            }
            .is_transient()
        );
    }

    #[tokio::test]
    async fn explicit_none_provider_never_makes_a_request() {
        let mut settings = Settings::from_env().expect("valid settings");
        settings.llm_provider = LlmProvider::None;
        settings.openai_base_url = "not a URL".to_owned();
        let client = LlmClient::new(&settings);

        assert!(!client.available());
        assert_eq!(client.provider().as_str(), "none");
        assert!(
            client
                .generate_detailed("prompt", None, GenerateOptions::default())
                .await
                .expect("disabled provider is not an error")
                .is_none()
        );
        assert!(client.generate("prompt", None).await.is_none());
    }
}
