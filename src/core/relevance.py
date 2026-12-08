"""Market relevance gate.

A general-news feed will happily publish "Dia 8 de dezembro e feriado?" next to
"Copom mantem a Selic". Without a relevance gate the feed fills with noise and
the columns lose credibility - the Havan/Maranhao statue story is exactly the
kind of headline that must never lead a Morning Call.

The gate scores how strongly a story is about markets, macro, companies or AI,
and the feed excludes anything below the threshold.
"""

from __future__ import annotations

import re
from dataclasses import dataclass

from src.core.text import normalize

# Strong anchors: mentioning these is a strong signal the story is market-facing.
STRONG_MARKET_TERMS: dict[str, float] = {
    # --- Brazil macro ---
    "selic": 2.0, "copom": 2.0, "banco central": 2.0, "bcb": 1.8,
    "ipca": 2.0, "igp-m": 1.8, "cdi": 1.6, "curva di": 1.8, "di ": 1.2,
    "pib": 1.6, "ibovespa": 2.2, "bovespa": 2.2, "b3 ": 1.4, "dolar": 1.6,
    "cambio": 1.5, "real": 0.7, "renda fixa": 1.8, "tesouro nacional": 1.8,
    "fiscal": 1.6, "orcamento": 1.4, "divida publica": 1.8, "deficit": 1.6,
    "tributaria": 1.4, "metodo de prioridade": 1.2, "arcabouco": 1.4,
    "b3 sa": 1.4, "b3sa": 1.6, "c6 bank": 1.6, "btg": 1.0, "itaucasa": 0.8,
    # --- Global macro ---
    "federal reserve": 2.0, "fed ": 1.4, "fomc": 2.0, "powell": 1.8,
    "inflation": 1.6, "cpi": 1.6, "pce": 1.6, "gdp": 1.6, "payroll": 1.6,
    "treasury": 1.4, "yield": 1.3, "yields": 1.3, "tariff": 1.5,
    "recession": 1.6, "stimulus": 1.2, "rate cut": 1.8, "rate hike": 1.8,
    "wall street": 1.6, "nasdaq": 1.6, "s&p 500": 1.8, "dow jones": 1.5,
    "vix": 1.5, "ecb": 1.6, "boj": 1.4, "pboc": 1.4,
    # --- Companies & markets ---
    "earnings": 1.8, "results": 0.9, "revenue": 1.4, "profit": 1.3,
    "guidance": 1.5, "dividend": 1.4, "buyback": 1.3, "valuation": 1.4,
    "ipo": 1.4, "shareholder": 1.2, "quarter": 0.8, "ebitda": 1.4,
    "capex": 1.4, "merger": 1.4, "acquisition": 1.3, "fundraise": 1.3,
    "investor": 1.2, "investment": 1.0, "stocks": 1.5, "share": 0.7,
    "market": 0.9, "markets": 0.9, "equity": 1.4, "exchange": 0.9,
    # --- Commodities & FX ---
    "petroleo": 1.6, "brent": 1.6, "oil price": 1.6, "gold": 1.2,
    "soja": 1.4, "cafe": 1.2, "feijao": 1.2, "milho": 1.2, "carne": 1.0,
    "energia": 0.9, "minerio": 1.2, "ferro": 0.9, "acucar": 1.2,
    "foreign exchange": 1.6, "forex": 1.6, "currency": 1.2, "euro": 1.0,
    "yen": 1.2, "sterling": 1.2,
    # --- AI & technology ---
    "llm": 2.0, "openai": 2.0, "anthropic": 2.0, "gemini": 1.6,
    "chatgpt": 1.8, "deepseek": 1.8, "claude": 1.4, "copilot": 1.6,
    "nvidia": 1.8, "gpu": 1.8, "chip": 1.2, "chips": 1.2,
    "semiconductor": 1.6, "data center": 1.6, "modelo de linguagem": 1.8,
    "fintech": 1.2,
    # --- Industry & commodities that drive Brazilian assets ---
    "energy": 1.3, "steel": 1.4, "aluminio": 1.3, "aluminium": 1.3,
    "cobre": 1.3, "copper": 1.3, "zinco": 1.2, "nique l": 0.1, "lítio": 1.3,
    "lithium": 1.3, "minio de ferro": 1.3, "labor market": 1.4,
    "mercado de trabalho": 1.4, "emprego": 1.2, "desemprego": 1.3,
    "private equity": 1.5, "equity privado": 1.5, "blackstone": 1.3,
    "buyout": 1.4, "kkr": 1.2, "fundo de investimento": 1.3,
    "fundos de investimento": 1.3, "fluxo estrangeiro": 1.5,
    "investidor estrangeiro": 1.5,
}

# Medium-signal terms: generic enough to need corroboration.
WEAK_MARKET_TERMS: dict[str, float] = {
    "economia": 1.0, "economic": 1.0, "economy": 1.0, "mercado": 0.6,
    "mercado de": 1.0, "bolsa": 1.2, "bolsas": 1.2, "acoes": 1.2,
    "juros": 1.0, "rate": 0.8, "rates": 0.8, "banco": 0.9, "bank": 0.9,
    "banking": 1.0, "credito": 0.9, "credit": 0.8, "debt": 1.0,
    "debt ": 1.0, "investimento": 0.9, "investment": 0.9, "business": 0.8,
    "company": 0.7, "companies": 0.8, "sector": 0.8, "setor": 0.8,
    "consumers": 0.8, "consumo": 0.9, "production": 0.7, "industria": 0.8,
    "industry": 0.8, "industry ": 0.8, "technology": 0.9, "tech": 0.8,
    "oil": 0.9, "commodity": 1.2, "commodities": 1.2,
    "currency": 0.9, "trade": 0.8, "trading": 0.9, "exchange rate": 1.2,
    # Generic technology language - weak on its own, strong next to a named
    # company or an infrastructure anchor.
    "artificial intelligence": 0.9, "inteligencia artificial": 0.9,
    "machine learning": 0.9, "modelo de linguagem": 0.9,
    "software": 0.5, "premium": 0.5, "plataforma": 0.5, "cloud": 0.7,
    "saas": 0.7, "startup": 0.8, "market share": 0.9,
    "crypto": 1.2, "bitcoin": 1.2, "ethereum": 1.2, "finance": 1.2,
    "guerra": 0.9, "war": 0.9, "conflito": 0.9, "conflict": 0.9,
    "sancoes": 1.1, "sanctions": 1.1, "geopolitica": 0.9,
    "houthi": 1.0, "saudi": 1.0, "arabia saudita": 1.0, "russia": 0.9,
    "ucrania": 0.9, "petrobr": 0.9, "crude": 1.0, "opec": 1.2,
    "financial": 1.2, "mercado financeiro": 1.4, "wall street": 1.4,
    "stocks": 1.3, "shareholders": 1.2, "holdings": 0.9, "fund": 0.7,
}

# Terms that signal the story is NOT market-facing.
# Only terms that are unambiguously outside the editorial scope. Anything
# remotely financial (feriado/prisao, for example) is left to the score gate.
NEGATIVE_TERMS: tuple[str, ...] = (
    "receita de bolo", "novela das nove", "celebridade", "famoso",
    "esporte", "futebol", "campeonato", "sismo", "terremoto",
    "policial", "delegacia", "traficante", "videogame",
)


# Consumer buying guides, product reviews and explainers. On their own they are
# not market news - but a story that also carries strong market anchors (a bank
# comparison, a chip export story) must survive, so the filter only bites when
# the overall relevance is weak.
CONSUMER_PATTERNS: tuple[str, ...] = (
    "qual o melhor", "qual a melhor", "quais os melhores", "quais sao os melhores",
    "confira", "vale a pena", "passo a passo", "guia de", "guia completo",
    "como agendar", "como transformar", "como configurar", "como fazer",
    "como instalar", "significa a sigla", "o que significam", "top 5", "top 10",
    "nos testamos", "testamos", "onde comprar", "promo", "desconto", "cupom",
    "cupons", "entrega", "frete", "comparativo", "ranking", "tutorial",
    "saiba como", "entenda", "explicamos", "o que e", "como funciona",
    "dicas para", "dicas de", "qual a diferenca", "diferenca entre",
    "how to", "step by step", "step-by-step", "buying guide", "worth it",
    "we tested", "explained", "what is", "what are", "signs of",
    "meaning of", "roundup", "deals of the", "coupon", "shipping",
    "compare the", "compared to the", "quanto custa", "quanto custa o",
    "veja o que muda", "o que muda para", "confira como fica", "saiba como fica",
    "vale a pena comprar", "comprar online", "onde encontrar",
)

# Entertainment and pop-culture coverage: interesting, but not market news.
ENTERTAINMENT_PATTERNS: tuple[str, ...] = (
    "serie", "filme", "filmes", "cinema", "marvel", "mcu", "documentario",
    "podcast", "reality show", "trailer", "episodio", "temporada",
    "personagem", "heroi", "vilao", "netflix serie", "hbo", "disney",
    "animes", "anime", "videogame", "gameplay", "gta",
)

def _compile_patterns(terms: tuple[str, ...]) -> list[tuple[str, re.Pattern[str]]]:
    compiled: list[tuple[str, re.Pattern[str]]] = []
    for term in terms:
        norm = normalize(term).strip()
        if len(norm) < 4:
            continue
        compiled.append(
            (norm, re.compile(rf"(?<![a-z0-9]){re.escape(norm)}(?![a-z0-9])"))
        )
    return compiled


_CONSUMER_RES = _compile_patterns(CONSUMER_PATTERNS)
_ENTERTAINMENT_RES = _compile_patterns(ENTERTAINMENT_PATTERNS)


@dataclass(frozen=True)
class RelevanceVerdict:
    score: float
    on_topic: bool
    hits: tuple[str, ...]
    reason: str


def _compile(terms: dict[str, float]) -> list[tuple[str, re.Pattern[str], float]]:
    compiled: list[tuple[str, re.Pattern[str], float]] = []
    for term, weight in terms.items():
        norm = normalize(term).strip()
        if len(norm) < 2:
            continue
        # Terms are matched on word boundaries; the trailing-space trick used
        # before silently broke multi-word anchors such as "ai " and "fed ".
        pattern = re.compile(rf"(?<![a-z0-9]){re.escape(norm)}(?![a-z0-9])")
        compiled.append((norm, pattern, weight))
    compiled.sort(key=lambda item: -len(item[0]))
    return compiled


# Terms matched case-sensitively: "ai" would otherwise match the Portuguese
# word "aí" once the text is lowercased.
CASE_SENSITIVE_TERMS = frozenset({"ai"})

_STRONG = [t for t in _compile(STRONG_MARKET_TERMS) if t[0] not in CASE_SENSITIVE_TERMS]
_WEAK = [t for t in _compile(WEAK_MARKET_TERMS) if t[0] not in CASE_SENSITIVE_TERMS]
_AI_RE = re.compile(r"(?<![A-Za-z])AI(?![A-Za-z])")
_NEGATIVE = [(t, re.compile(rf"(?<![a-z0-9]){re.escape(normalize(t))}(?![a-z0-9])")) for t in NEGATIVE_TERMS]


def market_relevance(
    title: str,
    summary: str = "",
    threshold: float = 0.18,
) -> RelevanceVerdict:
    """Score how market-relevant a story is.

    Returns a score in `[0, 1]` plus the matched terms, so the decision is
    explainable in the UI rather than a silent filter.
    """
    blob = normalize(f"{title} {summary}")

    for term, pattern in _NEGATIVE:
        if pattern.search(blob):
            return RelevanceVerdict(0.0, False, (term,), f"termo fora do escopo: {term}")

    # Each distinct term counts once: repeating "mercado" in one summary must
    # not make a consumer-tech review look like market news.
    def _collect(compiled: list[tuple[str, re.Pattern[str], float]]):
        """Match terms once each, collapsing prefix duplicates.

        "chip" and "chips" are the same signal; counting both would let a
        product review look like a strong market anchor.
        """
        found: list[tuple[str, float]] = []
        seen: set[str] = set()
        for term, pattern, weight in compiled:
            if term in seen:
                continue
            for match in pattern.finditer(blob):
                start, end = match.span()
                if any(start >= s and end <= e for s, e in consumed):
                    continue
                consumed.append((start, end))
                seen.add(term)
                found.append((term, weight))
                break
        terms = [t for t, _ in found]
        effective = [
            (t, w)
            for t, w in found
            if not any(t != other and other.startswith(t) for other in terms)
        ]
        return effective

    consumed: list[tuple[int, int]] = []
    strong_pairs: list[tuple[str, float]] = []
    if _AI_RE.search(f"{title} {summary}"):
        strong_pairs.append(("ai", 1.2))
    strong_pairs.extend(_collect(_STRONG))
    weak_pairs = _collect(_WEAK)

    strong = [t for t, _ in strong_pairs]
    strong_weight = sum(w for _, w in strong_pairs)
    weak = [t for t, _ in weak_pairs]
    weak_weight = sum(w for _, w in weak_pairs)

    raw = strong_weight + 0.6 * weak_weight
    # 6 weighted points ~= fully relevant.
    score = min(1.0, raw / 5.0)

    hits = tuple((strong + weak)[:6])
    if strong_weight >= 2.0:
        reason = f"ancora de mercado: {', '.join(strong[:3])}"
    elif weak_weight >= 1.5:
        reason = f"sinais de mercado: {', '.join(weak[:3])}"
    else:
        reason = "poucos sinais de mercado"

    # Consumer guides and entertainment only disqualify a story that is weak on
    # market signals to begin with - a strong anchor always wins.
    if strong_weight < 1.5:
        for term, pattern in _CONSUMER_RES:
            if pattern.search(blob):
                return RelevanceVerdict(
                    round(score, 3),
                    False,
                    hits,
                    f"conteudo de consumo ({term}) sem ancora de mercado",
                )
        for term, pattern in _ENTERTAINMENT_RES:
            if pattern.search(blob):
                return RelevanceVerdict(
                    round(score, 3),
                    False,
                    hits,
                    f"conteudo de entretenimento ({term}) sem ancora de mercado",
                )

    return RelevanceVerdict(round(score, 3), score >= threshold, hits, reason)
