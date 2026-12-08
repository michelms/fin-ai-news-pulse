"""Dependency-free text utilities: normalisation, stemming, similarity.

The intelligence layer needs to compare headlines across different outlets in two
languages. Rather than pulling in a heavy NLP stack, this module implements a small,
fast and deterministic pipeline: accent folding -> tokenisation -> light stemming ->
IDF-weighted cosine similarity.
"""

from __future__ import annotations

import math
import re
import unicodedata
from collections import Counter

_HTML_TAG_RE = re.compile(r"<[^>]+>")
_NON_ALNUM_RE = re.compile(r"[^0-9a-z]+")
_WS_RE = re.compile(r"\s+")

STOPWORDS: frozenset[str] = frozenset(
    {
        # --- Portuguese ---
        "a", "ao", "aos", "as", "com", "como", "da", "das", "de", "do", "dos", "e",
        "ela", "ele", "em", "entre", "essa", "esse", "esta", "este", "eu", "foi",
        "ha", "isso", "isto", "ja", "lhe", "mais", "mas", "me", "mesmo", "meu",
        "minha", "muito", "na", "nao", "nas", "nem", "no", "nos", "nossa", "nosso",
        "num", "numa", "o", "os", "ou", "para", "pela", "pelo", "por", "qual",
        "quando", "que", "quem", "se", "sem", "ser", "seu", "seus", "so", "sob",
        "sobre", "sua", "suas", "tambem", "te", "tem", "um", "uma", "vai", "voce",
        "vez", "the", "and", "of",
        # --- English ---
        "about", "after", "all", "also", "an", "any", "are", "at", "be",
        "been", "before", "being", "but", "by", "can", "could", "did", "does",
        "for", "from", "had", "has", "have", "he", "her", "here", "his", "how",
        "if", "in", "into", "is", "it", "its", "may", "more", "most", "new", "not", "on", "or", "our", "out", "over", "said", "says", "she",
        "some", "such", "than", "that", "their", "them", "then", "there",
        "these", "they", "this", "those", "to", "up", "us", "use", "was", "we",
        "were", "what", "when", "where", "which", "while", "who", "will", "with",
        "would", "you", "your", "vs", "via",
    }
)

# Ordered longest-first so that greedy stripping prefers the most specific rule.
_SUFFIXES: tuple[str, ...] = (
    "amente", "mente", "acoes", "amento", "encias", "ancia", "encia", "icao",
    "coes", "cao", "adora", "ador", "ario", "aria", "indo", "ando", "endo",
    "adas", "ados", "idas", "idos", "iva", "ivo",
)


def normalize(text: str) -> str:
    """Lowercase, strip HTML and remove diacritics (Selic -> selic, inflacao)."""
    if not text:
        return ""
    text = _HTML_TAG_RE.sub(" ", text)
    text = unicodedata.normalize("NFKD", text)
    text = "".join(ch for ch in text if not unicodedata.combining(ch))
    return _WS_RE.sub(" ", text).strip().lower()


def strip_html(text: str) -> str:
    """Remove tags and collapse whitespace without touching the characters."""
    if not text:
        return ""
    return _WS_RE.sub(" ", _HTML_TAG_RE.sub(" ", text)).strip()


def stem(token: str) -> str:
    """Very conservative suffix stripper (Portuguese + English plurals)."""
    if len(token) <= 4:
        return token
    if token.endswith("oes") and len(token) >= 5:
        return token[:-3] + "ao"
    for suffix in _SUFFIXES:
        if token.endswith(suffix) and len(token) - len(suffix) >= 4:
            return token[: -len(suffix)]
    if token.endswith("ies") and len(token) > 5:
        return token[:-3] + "y"
    if token.endswith("es") and len(token) > 5:
        return token[:-2]
    if token.endswith("s") and len(token) > 4 and not token.endswith("ss"):
        return token[:-1]
    return token


def tokenize(text: str) -> list[str]:
    """Normalise -> split -> drop stopwords/numbers -> stem."""
    tokens: list[str] = []
    for raw in _NON_ALNUM_RE.split(normalize(text)):
        if len(raw) < 3 or raw.isdigit() or raw in STOPWORDS:
            continue
        tokens.append(stem(raw))
    return tokens


def build_idf(documents: list[list[str]]) -> dict[str, float]:
    """Smoothed inverse document frequency over a corpus of token lists."""
    total = max(1, len(documents))
    df: Counter[str] = Counter()
    for doc in documents:
        df.update(set(doc))
    return {
        term: math.log((total + 1) / (count + 0.5)) + 1.0
        for term, count in df.items()
    }


def weighted_vector(tokens: list[str], idf: dict[str, float]) -> dict[str, float]:
    """Sub-linear term frequency multiplied by IDF."""
    if not tokens:
        return {}
    counts = Counter(tokens)
    return {
        term: (1.0 + math.log(count)) * idf.get(term, 1.0)
        for term, count in counts.items()
    }


def cosine(a: dict[str, float], b: dict[str, float]) -> float:
    """Cosine similarity between two weighted vectors."""
    if not a or not b:
        return 0.0
    if len(a) > len(b):
        a, b = b, a
    dot = sum(weight * b.get(term, 0.0) for term, weight in a.items())
    if dot <= 0.0:
        return 0.0
    norm_a = math.sqrt(sum(w * w for w in a.values()))
    norm_b = math.sqrt(sum(w * w for w in b.values()))
    if norm_a <= 0.0 or norm_b <= 0.0:
        return 0.0
    return dot / (norm_a * norm_b)


def jaccard(a: set[str], b: set[str]) -> float:
    """Jaccard similarity of two token sets."""
    if not a or not b:
        return 0.0
    intersection = len(a & b)
    if not intersection:
        return 0.0
    return intersection / len(set(a) | set(b))


def smart_truncate(text: str, max_len: int = 180, ellipsis: str = "…") -> str:
    """Cut text at a word boundary and mark the cut.

    Used for bullet summaries: an RSS summary chopped mid-word ("a estátu")
    looks broken in the UI.
    """
    text = (text or "").strip()
    if len(text) <= max_len:
        return text
    cut = text[:max_len]
    space = cut.rfind(" ")
    if space > max_len * 0.6:
        cut = cut[:space]
    return cut.rstrip(" ,;:-—") + ellipsis


def first_sentence(text: str, max_len: int = 180) -> str:
    """Return the first complete sentence, truncated safely."""
    text = (text or "").strip()
    if not text:
        return ""
    match = re.search(r"[.!?](\s|$)", text)
    if match and match.end() <= max_len:
        return text[: match.end()].strip()
    return smart_truncate(text, max_len)


def title_case_pt(text: str) -> str:
    """Title-case that keeps short connectors lowercase (pt-BR friendly)."""
    if not text:
        return ""
    small = {"a", "de", "da", "do", "e", "em", "no", "na", "os", "as", "para", "com"}
    words = text.split()
    out: list[str] = []
    for idx, word in enumerate(words):
        stripped = word.strip(",.;:!?()[]")
        if idx > 0 and stripped.lower() in small:
            out.append(word.lower())
        elif stripped.isupper() and len(stripped) > 1:
            out.append(word)  # keep intentional acronyms (IA, IA, US, B3)
        else:
            out.append(word[:1].upper() + word[1:])
    return " ".join(out)
