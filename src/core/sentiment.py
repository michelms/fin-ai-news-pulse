"""Market sentiment engine for Portuguese (pt-BR) and English headlines.

Design notes
------------
* **Phrases win over words.** "queda da selic" is bullish (a rate cut easing
  funding costs) while a bare "queda" is bearish. The scanner therefore matches
  the longest phrases first and consumes their character span, so a word inside a
  matched phrase is never scored twice.
* **Negation is handled.** Portuguese and English negators flip polarity and dampen
  magnitude, so "nao ha alta" does not read as bullish.
* **Intensifiers and softeners scale magnitude**, and the engine reports a
  confidence value so weak signals can be down-weighted downstream.
"""

from __future__ import annotations

import re
from dataclasses import dataclass

from src.core.text import normalize

SentimentLabel = "Bullish"  # re-exported for backward compatibility
LABELS = ("Bullish", "Bearish", "Neutral")


@dataclass(frozen=True)
class LexiconEntry:
    phrase: str
    polarity: float
    weight: float = 1.0
    tags: tuple[str, ...] = ()


def _lex(entries: dict[str, float], tags: tuple[str, ...] = ()) -> list[LexiconEntry]:
    return [LexiconEntry(phrase=k, polarity=v, tags=tags) for k, v in entries.items()]


BULLISH_PHRASES = {
    "corte de juros": 1.0, "queda da selic": 0.95, "queda dos juros": 0.9,
    "corte da selic": 1.0, "juros mais baixos": 0.9, "juros menores": 0.85,
    "jurosHistorically lows": 0.9, "minimo historico": 0.85,
    "record historico": 0.9, "maxima historica": 0.9, "nova maxima": 0.8,
    "superávit": 0.9, "superavit primario": 0.8, "resultado acima": 0.9,
    "acima das estimativas": 0.9, "acima do esperado": 0.85,
    "aumenta o lucro": 0.85, "lucro recorde": 1.0, "lucro acima": 0.85,
    "aprovacao do regulador": 0.8, "aprovado pelo regulador": 0.85,
    "aceleracao da economia": 0.9, "aceleracao economica": 0.9,
    "tendencia de alta": 0.85, "sentimento otimista": 0.9, "otimismo": 0.75,
    "investimento recorde": 0.9, "expansao da demanda": 0.85,
    "boom de investimento": 0.95, "capital record": 0.9,
    "ganho de mercado": 0.8, "market share gain": 0.8,
    "strong beat": 0.95, "beats estimates": 0.95, "record high": 0.9,
    "record revenue": 0.95, "record profit": 1.0, "raises guidance": 0.95,
    "raises forecast": 0.9, "upbeat": 0.8, "soars": 0.95, "surges": 0.9,
    "jump": 0.75, "jumps": 0.75, "rally": 0.9, "rallies": 0.9,
    "boost": 0.75, "boosts": 0.75, "upgrade": 0.8, "upgrades": 0.8,
    "expansion": 0.75, "approval": 0.8, "approved": 0.8, "greenlight": 0.8,
    "breakthrough": 0.9, "wins": 0.7, "secures": 0.7, "partnership": 0.6,
    "robust": 0.8, "stronger than expected": 0.9, "profit": 0.5,
    "growth": 0.65, "rebound": 0.8, "recovery": 0.75, "optimism": 0.75,
}

BEARISH_PHRASES = {
    "alta da selic": -1.0, "alta dos juros": -0.9, "aumento de juros": -0.95,
    "aumento da selic": -0.95, "juros mais altos": -0.9, "juros historicos altos": -0.9,
    "pior resultado": -0.95, "abaixo das estimativas": -0.95,
    "abaixo do esperado": -0.85, "despenca para baixo": -0.85,
    "queda de lucro": -0.95, "prejuizo": -0.9, "prejuízo": -0.9,
    "risco fiscal": -0.95, "desequilibrio fiscal": -0.95,
    "buraco fiscal": -1.0, "dificuldade orcamentaria": -0.9,
    "recessao": -1.0, "recessão": -1.0, "contracao economica": -0.95,
    "estagflacao": -0.95, "inflacao acelera": -0.95, "inflacao acima": -0.9,
    "pressao inflacionaria": -0.8,
    "alta inflacionaria": -0.85, "temor de inflacao": -0.85,
    "corte de orcamento": -0.85, "contingencia": -0.7,
    "queda forte": -0.9, "tomba": -0.9, "despenca": -0.95, "desaba": -0.85,
    "dispara para baixo": -0.9, "perde forca": -0.7, "caipora": -0.9,
    "sell-off": -0.9, "selloff": -0.9, "plunge": -0.95, "plunges": -0.95,
    "slump": -0.9, "tumbles": -0.9, "tumble": -0.9, "miss": -0.85,
    "misses estimates": -0.9, "downgrade": -0.85, "downgrades": -0.85,
    "cuts guidance": -0.95, "lowers guidance": -0.95, "profit warning": -1.0,
    "lawsuit": -0.8, "investigation": -0.75, "ban": -0.85, "bans": -0.85,
    "crackdown": -0.85, "sanctions": -0.85, "export controls": -0.85,
    "tariff": -0.7, "tariffs": -0.7, "trade war": -0.95, "war": -0.8,
    "layoffs": -0.8, "shutdown": -0.85, "default": -0.95, "bankruptcy": -1.0,
    "downturn": -0.9, "bearish": -0.85, "weakness": -0.7, "slowdown": -0.85,
    "risks": -0.6, "concern": -0.6, "concerns": -0.6, "uncertainty": -0.7,
}

BULLISH_WORDS = {
    "alta": 0.6, "sobe": 0.6, "sobem": 0.6, "subida": 0.55, "subiu": 0.55,
    "avanca": 0.6, "avançam": 0.6, "ganha": 0.55, "ganho": 0.55, "ganhos": 0.55,
    "lucro": 0.55, "lucros": 0.55, "lucrativo": 0.7, "lucrativa": 0.7,
    "crescimento": 0.6, "cresce": 0.55, "expande": 0.6, "expansao": 0.6,
    "recorde": 0.75, "melhora": 0.55, "melhor": 0.5, "melhoria": 0.55,
    "recuperacao": 0.6, "recupera": 0.55, "reforca": 0.55, "otimista": 0.65,
    "valoriza": 0.55, "valorizacao": 0.55, "supera": 0.6, "superou": 0.6,
    "aumenta": 0.45, "aumento": 0.4, "investimento": 0.45, "investe": 0.5,
    "aprovado": 0.55, "aprovacao": 0.55, "acelera": 0.6, "aceleracao": 0.6,
    "excedente": 0.6, "boom": 0.8, "otimismo": 0.6,
    "surge": 0.7, "rally": 0.75, "soars": 0.8,
    "beats": 0.75, "beat": 0.7, "growth": 0.55, "rate cut": 0.9,
    "approval": 0.65, "expansion": 0.55, "upgrade": 0.6, "strong": 0.5,
    "jump": 0.6, "profit": 0.45, "rebound": 0.6, "upbeat": 0.6,
    "gains": 0.6, "rose": 0.55, "climbs": 0.55, "breakthrough": 0.75,
    "efficiency": 0.5, "partnership": 0.45, "acquisition": 0.4,
}

BEARISH_WORDS = {
    "queda": -0.6, "cai": -0.6, "caem": -0.6, "caiu": -0.55, "tombo": -0.7,
    "tomba": -0.7, "despenca": -0.8, "desaba": -0.7, "perde": -0.5,
    "perdas": -0.6, "prejuizo": -0.85, "dificuldade": -0.6, "dificuldades": -0.6,
    "risco": -0.6, "riscos": -0.6, "risco fiscal": -0.95, "incerteza": -0.65,
    "crise": -0.9, "deficit": -0.8, "déficit": -0.8, "recessao": -0.95,
    "inflacao": -0.45, "inflacao acelera": -0.95, "desinflacao": -0.3,
    "corrida": -0.5, "pressiona": -0.6, "pressionado": -0.6,
    "travado": -0.7, "travamento": -0.7, "atraso": -0.55, "atrasos": -0.55,
    "corte de producao": -0.8, "demissao": -0.7, "demissoes": -0.7,
    "rebaixamento": -0.8, "desaceleracao": -0.75, "estagnacao": -0.8,
    "contencao": -0.7, "calmar": -0.4, "cauteloso": -0.35, "cautela": -0.35,
    "plunge": -0.9, "slump": -0.85, "miss": -0.7, "recession": -0.95,
    "rate hike": -0.9, "default": -0.9, "downgrade": -0.8, "tariff": -0.6,
    "warns": -0.7, "warning": -0.8, "fears": -0.75, "fear": -0.6,
    "weak": -0.6, "weakness": -0.65, "slowdown": -0.75, "loss": -0.6,
    "losses": -0.65, "decline": -0.6, "falls": -0.6, "fall": -0.55,
    "drops": -0.6, "drops sharply": -0.85, "softer": -0.5, "below": -0.4,
    "lawsuit": -0.7, "probe": -0.6, "ban": -0.8, "layoffs": -0.75,
    "sanctions": -0.8, "crackdown": -0.8, "slowed": -0.65, "stale": -0.4,
}

NEGATORS = {
    # Portuguese
    "nao", "nunca", "sem", "jamais", "nem", "nada", "nenhum", "nenhuma",
    "falta", "deixa de", "deixou de", "cede", "afasta", "distancia",
    "cessou de", "sem indicacao de", "risco de", "possibilidade de",
    # English
    "not", "never", "without", "hardly", "barely", "avoids", "avoid",
    "fails to", "stops", "without any",
}

INTENSIFIERS = {
    "muito": 1.35, "muito mais": 1.45, "fortemente": 1.4, "significativamente": 1.4,
    "acentuadamente": 1.4, "brutalmente": 1.5, "record": 1.35, "supera": 1.2,
    "sharp": 1.4, "sharply": 1.45, "significantly": 1.4, "strongly": 1.35,
    "massively": 1.45, "hugely": 1.4, "deeply": 1.3, "very": 1.25,
    "massivo": 1.45, "enorme": 1.35, "expressivo": 1.3, "faturado": 1.3,
    "drastically": 1.5, "sobe forte": 1.4,
}

SOFTENERS = {
    "pode": 0.7, "poderia": 0.6, "deve": 0.75, "deveria": 0.65, "talvez": 0.55,
    "possivel": 0.65, "planeja": 0.7, "planejar": 0.7, "projeta": 0.75,
    "projetado": 0.75, "estimado": 0.75, "pode ser": 0.65, "poderá": 0.65,
    "might": 0.6, "could": 0.7, "may": 0.7, "expected": 0.8, "plans": 0.7,
    "reportedly": 0.65, "rumor": 0.5, "especula": 0.55, "hipotese": 0.55,
}

# Multi-word entries dominate single words.
_ALL_ENTRIES: list[LexiconEntry] = []
for _phrase, _pol in BULLISH_PHRASES.items():
    if _pol:
        _ALL_ENTRIES.append(LexiconEntry(_phrase, _pol))
for _phrase, _pol in BEARISH_PHRASES.items():
    if _pol:
        _ALL_ENTRIES.append(LexiconEntry(_phrase, _pol))
for _word, _pol in BULLISH_WORDS.items():
    if _pol:
        _ALL_ENTRIES.append(LexiconEntry(_word, _pol))
for _word, _pol in BEARISH_WORDS.items():
    if _pol:
        _ALL_ENTRIES.append(LexiconEntry(_word, _pol))

_ALL_ENTRIES.sort(key=lambda e: -len(e.phrase.split()))
_LEXICON: list[tuple[str, float]] = [
    (normalize(e.phrase), e.polarity)
    for e in _ALL_ENTRIES
    if normalize(e.phrase) and e.polarity
]
_LEXICON.sort(key=lambda pv: -len(pv[0]))

# Word boundaries matter: without them "ban" would match inside "banco"
# and "no" would match inside "novo".
_PATTERN = re.compile(
    r"\b(?:" + "|".join(re.escape(p) for p, _ in _LEXICON) + r")\b",
    flags=re.IGNORECASE,
)
_LOOKUP = dict(_LEXICON)

_NEGATORS_N = tuple(normalize(n) for n in NEGATORS)
_INTENSIFIERS_N = {normalize(k): v for k, v in INTENSIFIERS.items()}
_SOFTENERS_N = {normalize(k): v for k, v in SOFTENERS.items()}


@dataclass(frozen=True)
class SentimentResult:
    label: str
    score: float          # -1.0 .. 1.0
    confidence: float     # 0.0 .. 1.0
    hits: tuple[str, ...]
    raw_score: float


def _modifier_for(leading: str) -> tuple[float, str]:
    """Inspect the text immediately before a match for negation/intensity."""
    multiplier = 1.0
    kind = "neutral"
    if not leading:
        return multiplier, kind
    tokens = re.findall(r"[a-z0-9]+", leading)
    window = tokens[-4:]
    for token in window:
        if token in _NEGATORS_N:
            multiplier *= -0.85
            kind = "negated"
        if token in _INTENSIFIERS_N:
            multiplier *= _INTENSIFIERS_N[token]
            kind = "intensified" if multiplier >= 0 else kind
        if token in _SOFTENERS_N:
            multiplier *= _SOFTENERS_N[token]
            kind = "softened" if multiplier >= 0 else kind
    return multiplier, kind


def analyze(text: str) -> SentimentResult:
    """Score the sentiment of `text` for market direction."""
    if not text or not text.strip():
        return SentimentResult("Neutral", 0.0, 0.0, (), 0.0)

    norm = normalize(text)
    matches = list(_PATTERN.finditer(norm))

    total = 0.0
    weight_total = 0.0
    hits: list[str] = []
    consumed: list[tuple[int, int]] = []

    for match in matches:
        start, end = match.span()
        if any(start >= s and end <= e for s, e in consumed):
            continue  # already scored as part of a longer phrase
        phrase = match.group(0)
        polarity = _LOOKUP.get(phrase)
        if polarity is None:
            polarity = _LOOKUP.get(phrase.rstrip())
        if polarity is None:
            continue
        leading = norm[max(0, start - 40) : start]
        multiplier, _kind = _modifier_for(leading)
        contribution = polarity * multiplier
        total += contribution
        weight_total += abs(contribution)
        hits.append(phrase)
        consumed.append((start, end))

    if not hits:
        return SentimentResult("Neutral", 0.0, 0.0, (), 0.0)

    # Average the matched signals, then damp by how much evidence we had.
    net = total / max(1.0, len(hits) * 0.75)
    score = max(-1.0, min(1.0, round(net, 3)))

    if score > 0.18:
        label = "Bullish"
    elif score < -0.18:
        label = "Bearish"
    else:
        label = "Neutral"

    confidence = min(1.0, round(0.35 + 0.2 * len(hits) + 0.25 * min(1.0, weight_total / 1.8), 3))
    if label == "Neutral":
        confidence = round(confidence * 0.6, 3)

    return SentimentResult(label, score, confidence, tuple(hits), round(total, 3))


def score_text(text: str) -> tuple[str, float]:
    """Backward-compatible helper returning `(label, score)`."""
    result = analyze(text)
    return result.label, result.score
