"""Central, environment-driven configuration for Fin-AI News Pulse.

Every tunable lives here so behaviour can be changed without touching business logic.
Values are overridable through environment variables, which keeps the deployment
story simple (a `.env` file, a container env block, or a CI secret).
"""

from __future__ import annotations

import os
from dataclasses import dataclass
from pathlib import Path

ROOT_DIR = Path(__file__).resolve().parents[2]
DATA_DIR = ROOT_DIR / "data"
CACHE_DIR = DATA_DIR / "cache"
DB_PATH = DATA_DIR / "news_pulse.db"
MARKET_TZ = "America/Sao_Paulo"

APP_NAME = "Fin-AI News Pulse"
APP_VERSION = "1.0.0"


def _env_int(name: str, default: int) -> int:
    raw = os.getenv(name, "").strip()
    if not raw:
        return default
    try:
        return int(raw)
    except ValueError:
        return default


def _env_float(name: str, default: float) -> float:
    raw = os.getenv(name, "").strip()
    if not raw:
        return default
    try:
        return float(raw)
    except ValueError:
        return default


def _env_bool(name: str, default: bool) -> bool:
    raw = os.getenv(name, "").strip().lower()
    if not raw:
        return default
    return raw not in ("0", "false", "no", "off")


@dataclass(frozen=True)
class Settings:
    """Immutable snapshot of the runtime settings."""

    root_dir: Path = ROOT_DIR
    data_dir: Path = DATA_DIR
    cache_dir: Path = CACHE_DIR
    db_path: Path = DB_PATH
    market_tz: str = MARKET_TZ
    app_name: str = APP_NAME
    app_version: str = APP_VERSION

    # --- Ingestion -------------------------------------------------------
    max_items_per_feed: int = 30
    request_timeout: float = 20.0
    user_agent: str = (
        "FinAINewsPulse/1.0 (+https://github.com/michelms/fin-ai-news-pulse)"
    )
    window_days: int = 3

    # --- Market data -----------------------------------------------------
    market_enabled: bool = True
    market_cache_ttl: int = 900
    market_timeout: float = 12.0
    market_max_assets: int = 14

    # --- Editorial -------------------------------------------------------
    llm_model: str = "gemini-2.5-flash"
    llm_max_articles: int = 24
    llm_temperature: float = 0.65
    llm_max_tokens: int = 4096

    # --- Scoring ---------------------------------------------------------
    recency_half_life_hours: float = 18.0
    cluster_similarity_threshold: float = 0.22

    # --- Behaviour -------------------------------------------------------
    auto_ingest: bool = True
    auto_ingest_stale_minutes: int = 45

    @property
    def gemini_api_key(self) -> str:
        return os.getenv("GEMINI_API_KEY", "").strip()

    @property
    def openai_api_key(self) -> str:
        return os.getenv("OPENAI_API_KEY", "").strip()

    @property
    def openai_base_url(self) -> str:
        # An unset *or empty* OPENAI_BASE_URL means "use OpenAI": returning ""
        # here would let callers build relative URLs such as "/chat/completions"
        # (or a models-discovery path), which resolve against whatever origin
        # is serving the page -- this FastAPI app on :8000.
        raw = os.getenv("OPENAI_BASE_URL", "").strip().rstrip("/")
        return raw or "https://api.openai.com/v1"

    @property
    def llm_provider(self) -> str:
        """One of: auto, gemini, openai, none."""
        return os.getenv("LLM_PROVIDER", "auto").strip().lower() or "auto"


def get_settings() -> Settings:
    """Build a `Settings` instance from the current environment."""
    return Settings(
        max_items_per_feed=_env_int("MAX_ITEMS_PER_FEED", 30),
        market_enabled=_env_bool("MARKET_DATA_ENABLED", True),
        market_cache_ttl=_env_int("MARKET_CACHE_TTL", 900),
        market_timeout=_env_float("MARKET_TIMEOUT", 12.0),
        llm_model=os.getenv("LLM_MODEL", "gemini-2.5-flash").strip(),
        llm_max_articles=_env_int("LLM_MAX_ARTICLES", 24),
        llm_temperature=_env_float("LLM_TEMPERATURE", 0.65),
        recency_half_life_hours=_env_float("RECENCY_HALF_LIFE_HOURS", 18.0),
        cluster_similarity_threshold=_env_float("CLUSTER_SIMILARITY_THRESHOLD", 0.22),
        auto_ingest=_env_bool("AUTO_INGEST", True),
        auto_ingest_stale_minutes=_env_int("AUTO_INGEST_STALE_MINUTES", 45),
    )


SETTINGS = get_settings()
