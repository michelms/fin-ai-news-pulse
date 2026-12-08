"""Shared test configuration.

Network access is disabled during the test suite: the ingestion and market
layers are exercised through their pure functions and through injected
fixtures, so the suite stays fast and deterministic.
"""

from __future__ import annotations

import os

os.environ.setdefault("AUTO_INGEST", "0")
os.environ.setdefault("MARKET_DATA_ENABLED", "0")
