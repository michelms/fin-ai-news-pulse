from __future__ import annotations

from datetime import datetime, timezone
import hashlib
from typing import Literal

from pydantic import BaseModel, Field, computed_field

RegionCode = Literal["BR", "US", "GLOBAL"]
TopicCode = Literal["Economics and Finance", "AI"]
DayBucket = Literal["Today", "Yesterday", "2 Days Ago"]


class FeedSource(BaseModel):
    name: str
    url: str
    region: RegionCode
    default_topic: TopicCode
    priority: float = Field(default=1.0, ge=0.1, le=3.0)


class NewsArticle(BaseModel):
    title: str
    url: str
    source_name: str
    region: RegionCode
    topic: TopicCode
    summary_raw: str = ""
    published_at: datetime = Field(default_factory=lambda: datetime.now(timezone.utc))
    relevance_score: float = 1.0
    day_bucket: DayBucket = "Today"

    @computed_field
    @property
    def article_id(self) -> str:
        normalized_url = self.url.strip().rstrip("/").lower()
        return hashlib.sha256(normalized_url.encode("utf-8")).hexdigest()[:16]