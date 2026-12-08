"""Theme taxonomy.

Two headlines about "juros" and "Copom" are not the same story for an investor:
one belongs to monetary policy, the other to the sovereign risk premium. Themes
give the feed its editorial spine and let the columns be organised by driver
rather than by wire order.
"""

from __future__ import annotations

import re
from dataclasses import dataclass

from src.core.text import normalize


@dataclass(frozen=True)
class Theme:
    key: str
    label: str
    short: str
    accent: str
    importance: float  # 1.0-1.5 weight for Brazilian investors
    keywords: tuple[str, ...]


THEMES: tuple[Theme, ...] = (
    Theme(
        key="monetary",
        label="Política Monetária & Juros",
        short="Monetária",
        accent="#f0b429",
        importance=1.45,
        keywords=(
            "selic", "copom", "bcb", "banco central", "juros", "juro", "rate",
            "rates", "fed", "fomc", "powell", "inflation", "inflação",
            "pce", "cpi", "yield", "yields", "treasury", "treasuries",
            "cut", "cuts", "hike", "hikes", "dot plot", "monetary",
            "policy", "aperto", "easing", "tightening", "cdi", "di", "curva di",
            "di futuro", "forward", "ipca", "igp-m", "inflacionário",
            "desinflação", "reflation", "pce", "payroll", "payrolls",
            "desemprego", "unemployment", "price index", "core",
        ),
    ),
    Theme(
        key="fiscal",
        label="Fiscal & Dívida Pública",
        short="Fiscal",
        accent="#e05263",
        importance=1.35,
        keywords=(
            "orcamento", "orçamento", "budget", "divida", "dívida", "debt",
            "deficit", "déficit", "primario", "primário", "superavit",
            "superávit", "arcabouco", "contingencia", "contingência",
            "orçamentária", "orçamento", "tcu", "stf", "haddad", "gasto",
            "spending", "tax", "imposto", "tributaria", "tributário",
            "credito", "crédito", "issuance", "emissao", "emissão", "tesouro",
            "treasury", "juro alto", "risk premium", "risco-pais", "risco brasil",
            "insolvencia", "renegociação", "corte de despesas", "austeridade",
        ),
    ),
    Theme(
        key="equities",
        label="Bolsas & Resultados",
        short="Bolsas",
        accent="#2e9e6b",
        importance=1.30,
        keywords=(
            "ibovespa", "bovespa", "b3", "ações", "ações", "bolsa", "bolsas",
            "earnings", "resultado", "resultados", "balanco", "balanço",
            "lucro", "lucros", "prejuizo", "dividend", "dividendos", "jcp",
            "guidance", "projeccao", "projeção", "s&p", "nasdaq", "dow",
            "wall street", "small caps", "ipo", "offering", "follow-on",
            "valuation", "multiple", "p/l", "ebitda", "receita", "revenue",
            "margem", "margin", "buyback", "split", "capital raise",
            "rebalanceamento", "fluxo estrangeiro", "investidor estrangeiro",
        ),
    ),
    Theme(
        key="fx_rates",
        label="Câmbio & Taxas Globais",
        short="Câmbio",
        accent="#3d8bfd",
        importance=1.30,
        keywords=(
            "cambio", "câmbio", "dolar", "dólar", "real", "euro", "iene",
            "yen", "forex", "dxy", "euro/dolar", "usd/brl", "pTAX", "ptax",
            "exchange rate", "currency", "apreciação", "apreciação",
            "depreciação", "depreciação", "hedge", "swap de dolar",
            "bRL", "spot", "forward", "basis", "juros globais", "global rates",
        ),
    ),
    Theme(
        key="ai_infra",
        label="Infraestrutura de IA",
        short="IA Infra",
        accent="#8b5cf6",
        importance=1.25,
        keywords=(
            "gpu", "gpus", "nvidia", "amd", "tsmc", "asml", "chip", "chips",
            "semiconductor", "semicondutor", "semicondutores", "datacenter",
            "data center", "hbm", "asic", "accelerator", "supercomputador",
            "capex", "cluster", "clusters", "inferencia", "inferência",
            "treinamento", "training run", "cloud", "aws", "azure",
            "google cloud", "nvidia", "blackwell", "hopper", "foundry",
            "energia para data center", "power demand", "grid", "eletrica",
            "eletrobras", "nucleo", "nuclear", "supply chain", "export control",
            "controle de exportacao", "tarifa de chip",
        ),
    ),
    Theme(
        key="ai_models",
        label="Modelos & Aplicações de IA",
        short="IA Modelos",
        accent="#a855f7",
        importance=1.20,
        keywords=(
            "llm", "large language model", "modelo de linguagem", "openai",
            "anthropic", "claude", "gpt", "chatgpt", "gemini", "deepseek",
            "mistral", "llama", "xai", "grok", "copilot", "agente", "agentes",
            "agentic", "agent", "multimodal", "fine-tuning", "rag",
            "benchmark", "open-weight", "open weights", "inference-time",
            "reasoning", "chatbot", "assistant", "copilotos", "sora",
            "midjourney", "stable diffusion", "embedding", "fine tuning",
            "agi", "superinteligencia", "prompts", "aplicacao de ia",
            "ai adoption", "adoção de ia",
        ),
    ),
    Theme(
        key="regulation",
        label="Regulação & Política Tech",
        short="Regulação",
        accent="#0ea5e9",
        importance=1.10,
        keywords=(
            "lei", "leis", "regulacao", "regulação", "regulator", "anpd",
            "lgpd", "ai act", "sb ia", "sbia", "politica de ia", "ai policy",
            "sanctions", "sancoes", "antitrust", "competition authority",
            "cADE", " Cade", "regulators", "compliance", "privacidade",
            "copyright", "direito autoral", "deepfake", "votacao", "votação",
            "aprovacao de lei", "veto", "plenario", "plenário", "camara",
            "senado", "congresso", "tribunal", "stf", "direito regulatorio",
        ),
    ),
    Theme(
        key="commodities",
        label="Energia & Commodities",
        short="Commodities",
        accent="#f97316",
        importance=1.15,
        keywords=(
            "petroleo", "petróleo", "oleo", "óleo", "brent", "wti", "opep",
            "opec", "gas natural", "gnl", "refino", "refinaria", "combustivel",
            "combustível", "gasolina", "diesel", "ouro", "gold", "prata",
            "silver", "ferro", "minério", "soja", "milho", "cafe", "café",
            "carne", "acucar", "açúcar", "etanol", "energia", "energy",
            "solar", "eolica", "eólica", "hidreletrica", "hidrelétrica",
            "renovavel", "renovável", "transicao energetica", "transição energética",
        ),
    ),
    Theme(
        key="tech",
        label="Tecnologia & Plataformas",
        short="Tecnologia",
        importance=1.05,
        accent="#64748b",
        keywords=(
            "big tech", "apple", "google", "microsoft", "amazon", "meta",
            "tiktok", "uber", "shopify", "saas", "startup", "startup",
            "unicornio", "unicórnio", "venture capital", "vc", "levy",
            "layoff", "demissao", "demissão", "acquisition", "aquisicao",
            "aquisição", "merger", "fusão", "ipo", "aplicativo", "app",
            "smartphone", "smartphone", "internet", "banda larga", "5g",
            "cloud saas", "plataforma", "software", "hardware", "celular",
            "aplicacao", "aplicativo de ia", "assistente virtual",
        ),
    ),
    Theme(
        key="global_macro",
        label="Crescimento Global & Geopolítica",
        short="Global",
        accent="#94a3b8",
        importance=1.10,
        keywords=(
            "pib global", "global growth", "recessão global", "geopolitica",
            "geopolítica", "guerra", "war", "conflito", "conflict", "sancoes",
            "china", "chines", "europa", "europe", "japao", "japão", "india",
            "ind ia", "tarifas", "trade war", "guerra comercial", "oecd",
            "imf", "fmi", "omc", "wto", "om", "brics", "global supply chain",
            "cadeia global", "ceasefire", "cessar-fogo", "eleicoes", "eleições",
        ),
    ),
)

THEME_BY_KEY: dict[str, Theme] = {t.key: t for t in THEMES}

# Pre-compiled matchers, longest phrase first so specific phrases win.
_MATCHERS: list[tuple[str, Theme, re.Pattern[str]]] = []
for _theme in THEMES:
    for _kw in _theme.keywords:
        _norm = normalize(_kw)
        if len(_norm) < 3:
            continue
        _MATCHERS.append(
            (_kw, _theme, re.compile(rf"(?<!w){re.escape(_norm)}(?!w)"))
        )
_MATCHERS.sort(key=lambda item: -len(item[0]))


def classify_theme(title: str, summary: str = "", topic: str = "Economics and Finance") -> Theme:
    """Assign the dominant theme to an article.

    Ties are broken by `importance`, so a monetary-policy story outranks a
    generic tech story when both match equally.
    """
    blob = normalize(f"{title} {summary}")
    if not blob:
        return THEME_BY_KEY["global_macro"] if topic == "AI" else THEME_BY_KEY["equities"]

    scores: dict[str, float] = {}
    matched: dict[str, set[str]] = {}
    for keyword, theme, pattern in _MATCHERS:
        if pattern.search(blob):
            scores[theme.key] = scores.get(theme.key, 0.0) + (
                1.0 + 0.25 * len(keyword.split())
            )
            matched.setdefault(theme.key, set()).add(keyword)

    if not scores:
        return THEME_BY_KEY["ai_models"] if topic == "AI" else THEME_BY_KEY["equities"]

    best_key = max(scores, key=lambda k: (scores[k] * THEME_BY_KEY[k].importance, scores[k]))
    return THEME_BY_KEY[best_key]


def theme_for_key(key: str) -> Theme:
    return THEME_BY_KEY.get(key, THEME_BY_KEY["equities"])


def theme_breakdown(articles: list) -> dict[str, int]:
    """Count articles per theme key."""
    counts: dict[str, int] = {}
    for article in articles:
        key = getattr(article, "theme", None) or "equities"
        counts[key] = counts.get(key, 0) + 1
    return counts
