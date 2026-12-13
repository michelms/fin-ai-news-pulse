"""Provider-agnostic LLM access.

Supports Gemini (the project's default) and any OpenAI-compatible endpoint, and
degrades to "no provider" rather than raising, so the editorial engine can always
fall back to its deterministic renderer.
"""

from __future__ import annotations

import os
from dataclasses import dataclass
from typing import Any
from urllib.parse import urlparse

import httpx

from src.core.config import SETTINGS


def _is_absolute_http_url(url: str) -> bool:
    """True only for an explicit external ``http(s)://host`` base URL.

    A relative value (``""``, ``"/v1"``, ``"v1"``) must never be used to build
    request URLs: it would resolve against the serving origin -- this FastAPI
    app itself -- and surface as stray models-discovery 404s in its access
    log instead of calls to the intended LLM provider.
    """
    parsed = urlparse(url or "")
    return parsed.scheme in ("http", "https") and bool(parsed.netloc)


@dataclass
class LLMResult:
    text: str
    provider: str
    model: str

    def as_dict(self) -> dict[str, Any]:
        return {"provider": self.provider, "model": self.model, "chars": len(self.text)}


class LLMClient:
    """Thin wrapper that hides provider differences behind `generate`."""

    def __init__(self) -> None:
        self._gemini_client: Any | None = None
        self._provider: str = "none"
        self._model: str = SETTINGS.llm_model
        self._resolve_provider()

    # -- provider resolution -------------------------------------------------
    def _resolve_provider(self) -> None:
        requested = SETTINGS.llm_provider
        if requested in ("none", "off", "disabled"):
            self._provider = "none"
            return

        if requested in ("auto", "gemini", "openai"):
            if requested in ("auto", "gemini") and SETTINGS.gemini_api_key:
                try:
                    from google import genai

                    self._gemini_client = genai.Client(api_key=SETTINGS.gemini_api_key)
                    self._provider = "gemini"
                    return
                except Exception:
                    self._gemini_client = None
            if (
                requested in ("auto", "openai")
                and SETTINGS.openai_api_key
                and _is_absolute_http_url(SETTINGS.openai_base_url)
            ):
                self._provider = "openai"
                return
        self._provider = "none"

    @property
    def provider(self) -> str:
        return self._provider

    @property
    def available(self) -> bool:
        return self._provider != "none"

    @property
    def model(self) -> str:
        return self._model

    # -- generation ----------------------------------------------------------
    def generate(
        self,
        prompt: str,
        system: str | None = None,
        temperature: float | None = None,
        max_tokens: int | None = None,
    ) -> LLMResult | None:
        """Generate text, returning `None` on any failure."""
        if not self.available:
            return None
        temp = SETTINGS.llm_temperature if temperature is None else temperature
        tokens = SETTINGS.llm_max_tokens if max_tokens is None else max_tokens

        if self._provider == "gemini":
            return self._generate_gemini(prompt, system, temp, tokens)
        if self._provider == "openai":
            return self._generate_openai(prompt, system, temp, tokens)
        return None

    def _generate_gemini(
        self, prompt: str, system: str | None, temperature: float, max_tokens: int
    ) -> LLMResult | None:
        if self._gemini_client is None:
            return None
        try:
            contents = f"{system.strip()}\n\n---\n\n{prompt}" if system else prompt
            config = {
                "temperature": temperature,
                "max_output_tokens": max_tokens,
            }
            response = self._gemini_client.models.generate_content(
                model=self._model,
                contents=contents,
                config=config,
            )
            text = (getattr(response, "text", "") or "").strip()
            if not text:
                return None
            return LLMResult(text=text, provider="gemini", model=self._model)
        except Exception:
            return None

    def _generate_openai(
        self, prompt: str, system: str | None, temperature: float, max_tokens: int
    ) -> LLMResult | None:
        # Re-check at call time (the env may have changed since construction):
        # only ever POST to an explicit absolute OpenAI-compatible base URL,
        # never to a relative path on this app's own origin.
        base_url = SETTINGS.openai_base_url.rstrip("/")
        if not _is_absolute_http_url(base_url):
            return None
        model = os.getenv("OPENAI_MODEL", "").strip() or "gpt-4o-mini"
        messages: list[dict[str, str]] = []
        if system:
            messages.append({"role": "system", "content": system})
        messages.append({"role": "user", "content": prompt})

        try:
            with httpx.Client(timeout=90.0) as client:
                resp = client.post(
                    f"{base_url}/chat/completions",
                    headers={
                        "Authorization": f"Bearer {SETTINGS.openai_api_key}",
                        "Content-Type": "application/json",
                    },
                    json={
                        "model": model,
                        "messages": messages,
                        "temperature": temperature,
                        "max_tokens": max_tokens,
                    },
                )
                resp.raise_for_status()
                data = resp.json()
                text = data["choices"][0]["message"]["content"].strip()
            if not text:
                return None
            return LLMResult(text=text, provider="openai", model=model)
        except Exception:
            return None


_CLIENT: LLMClient | None = None


def get_client() -> LLMClient:
    """Return the process-wide LLM client (lazily constructed)."""
    global _CLIENT
    if _CLIENT is None:
        _CLIENT = LLMClient()
    return _CLIENT


def reset_client() -> None:
    """Force the next `get_client()` call to re-read the environment."""
    global _CLIENT
    _CLIENT = None
