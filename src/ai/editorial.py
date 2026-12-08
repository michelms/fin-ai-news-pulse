"""Authorial Morning Call & Closing Bell engine.

What changed in v1.0
--------------------
The original generator handed a flat list of headlines to the model and pasted
whatever came back. That produced plausible but shapeless columns. The new
engine is *plan-driven*:

1. **Plan** - stories are selected against per-section quotas so Brazil macro
   cannot be drowned out by global AI news.
2. **Ground** - the live Market Board is injected as exact numbers, and the
   scorecard section is always rendered deterministically, so a price can never
   be hallucinated.
3. **Compose** - the LLM writes the narrative sections; any section it omits
   is filled by a data-driven renderer instead of being silently lost.
4. **Validate** - tickers that do not exist in the source material are stripped,
   and thin drafts fall back to the deterministic renderer.

The result is a well-formed column whether or not an LLM is available.
"""

from __future__ import annotations

import re
from collections.abc import Sequence
from dataclasses import dataclass, field
from datetime import datetime
from typing import Any, Literal
from zoneinfo import ZoneInfo

from pydantic import BaseModel

from src.ai.analyzer import EnrichedArticle
from src.ai.llm import get_client
from src.ai.renderers import (
    bullets as _bullets,
)
from src.ai.renderers import (
    dominant_theme as _dominant_theme,
)
from src.ai.renderers import (
    render_agenda,
    render_market_block,
    render_precified,
    render_radar,
    render_scenario,
    render_takeaway,
)
from src.core.entities import UNIVERSE, detect_entities
from src.core.market_data import Quote, market_mood
from src.core.text import normalize

EditionType = Literal["Morning Call", "Closing Bell"]
SAO_PAULO_TZ = ZoneInfo("America/Sao_Paulo")

BASE_EDITORIAL_STYLE = """
Voce e o Estrategista-Chefe de Mercado escrevendo uma coluna autoral de alta conviccao
para investidores brasileiros e globais. Escreva em português do Brasil (pt-BR),
mantendo termos financeiros e de IA em ingles quando for natural.

Escopo e peso (~55% Brasil, ~25% EUA/Global, ~20% IA):
1. Brasil Macro & Mercados (Selic, IPCA, Fiscal, Ibovespa, USD/BRL, B3) - peso primario.
2. US Macro & Wall Street (Fed, Treasuries, S&P 500, Nasdaq, resultados).
3. Inteligencia Artificial & Tecnologia (modelos, chips/infraestrutura, adoção corporativa,
   tech brasileira).

Como escrever:
- Titulo original e especifico. Nunca generico, nunca clickbait.
- Abertura assertiva: diga o que importa e por que importa, em 2 a 3 paragrafos.
- Bullets curtos e factuais, com a fonte entre parenteses.
- Conecte os fatos: macro -> ativo -> posição. Explique o mecanismo, nao so o número.
- Use números do PLACAR DE MERCADO exatamente como fornecidos. Nunca invente precos,
  percentuais, datas ou números de indicadores.
- Cite apenas ativos que aparecem na lista de historias ou no placar. Nao mencione
 ?tickers que nao estejam no material fornecido.
- Termine com uma recomendação de posição e o principal risco a monitorar.
- Sem cliches de mercado. Sem "vibrando". Sem "o mercado esta nervoso".
""".strip()

STYLE_EN = (
    "Rules and numbers from the PLACAR DE MERCADO block are ground truth. "
    "If you need a number that is not provided, describe the direction instead."
)


@dataclass(frozen=True)
class SectionSpec:
    key: str
    title: str
    kind: str  # narrative | bullets | auto


MORNING_SECTIONS: tuple[SectionSpec, ...] = (
    SectionSpec("radar", "O Radar do Dia", "narrative"),
    SectionSpec("placar", "Placar do Mercado", "auto"),
    SectionSpec("brasil", "Brasil em Foco", "bullets"),
    SectionSpec("global", "EUA & Global", "bullets"),
    SectionSpec("ia", "Fronteira de Inteligência Artificial", "bullets"),
    SectionSpec("cenario", "Cenário Base vs. Cenário de Risco", "narrative"),
    SectionSpec("agenda", "Agenda do Dia", "bullets"),
    SectionSpec("takeaway", "Takeaway Estratégico", "narrative"),
)

CLOSING_SECTIONS: tuple[SectionSpec, ...] = (
    SectionSpec("radar", "O Radar do Dia", "narrative"),
    SectionSpec("placar", "Placar do Dia", "auto"),
    SectionSpec("brasil", "Brasil em Foco", "bullets"),
    SectionSpec("global", "EUA & Global", "bullets"),
    SectionSpec("ia", "Fronteira de Inteligência Artificial", "bullets"),
    SectionSpec("precificado", "O que o Mercado Precificou", "narrative"),
    SectionSpec("amanha", "Amanhã no Radar", "bullets"),
    SectionSpec("takeaway", "Takeaway Estratégico", "narrative"),
)

SECTION_MAP: dict[str, tuple[SectionSpec, ...]] = {
    "Morning Call": MORNING_SECTIONS,
    "Closing Bell": CLOSING_SECTIONS,
}

_MACRO_THEMES = {"monetary", "fiscal", "equities", "fx_rates", "commodities", "global_macro"}


@dataclass
class EditorialPlan:
    """The editorial blueprint for one edition."""

    edition_type: EditionType
    date_str: str
    sections: tuple[SectionSpec, ...]
    brazil: list[EnrichedArticle] = field(default_factory=list)
    global_stories: list[EnrichedArticle] = field(default_factory=list)
    ai: list[EnrichedArticle] = field(default_factory=list)
    quotes: list[Quote] = field(default_factory=list)
    feedback_rules: list[str] = field(default_factory=list)
    mood: dict[str, Any] = field(default_factory=dict)

    @property
    def all_articles(self) -> list[EnrichedArticle]:
        return [*self.brazil, *self.global_stories, *self.ai]

    @property
    def allowed_symbols(self) -> set[str]:
        symbols: set[str] = set()
        for article in self.all_articles:
            symbols.update(article.entities)
            symbols.update(
                e.symbol
                for e in detect_entities(
                    f"{article.title} {article.summary_raw}", limit=8
                )
            )
        for quote in self.quotes:
            symbols.add(quote.symbol)
        symbols.update(
            {
                "IBOV", "IBOV11", "SELIC", "IPCA", "CDI", "DI", "PIB", "DXY",
                "VIX", "USD/BRL", "EUR/USD", "USD/JPY", "FED", "FOMC",
                "GDP", "CPI", "PCE", "PAYROLLS", "PMIs", "TARIFF",
                "GOLD", "OIL", "SOYBEAN", "COFFEE", "BTC", "ETH",
                "S&P 500", "NASDAQ", "DOW JONES", "NIKKEI", "STOXX 50",
                "US 10Y", "US 2Y",
            }
        )
        return symbols


class EditorialDraft(BaseModel):
    edition_type: EditionType
    edition_date: str
    headline: str
    body_markdown: str
    source_count: int
    feedback_rules_applied: list[str]

    # --- v1.0 additions ----------------------------------------------------
    sections: list[dict[str, str]] = []
    market_snapshot: dict[str, Any] = {}
    provider: str = "offline"
    quality_issues: list[str] = []
    generated_at: str = ""


# ---------------------------------------------------------------------------
# Planning
# ---------------------------------------------------------------------------
def _is_brazil_macro(article: EnrichedArticle) -> bool:
    return article.region == "BR" and article.theme in _MACRO_THEMES


def _is_global_macro(article: EnrichedArticle) -> bool:
    return article.region in ("US", "GLOBAL") and article.theme in _MACRO_THEMES


def _is_ai(article: EnrichedArticle) -> bool:
    return article.topic == "AI" or article.theme in ("ai_infra", "ai_models")


def build_plan(
    edition_type: EditionType,
    articles: Sequence[EnrichedArticle],
    quotes: Sequence[Quote] | None = None,
    feedback_rules: Sequence[str] | None = None,
) -> EditorialPlan:
    """Select and group the stories that will feed the column."""
    pool = [a for a in articles if getattr(a, "on_topic", True)]
    if not pool:
        pool = list(articles)
    used: set[str] = set()

    def take(predicate, quota: int) -> list[EnrichedArticle]:
        picked: list[EnrichedArticle] = []
        for article in sorted(
            pool, key=lambda a: (-a.pulse_score, -a.published_at.timestamp())
        ):
            if len(picked) >= quota:
                break
            if article.article_id in used:
                continue
            if not predicate(article):
                continue
            used.add(article.article_id)
            picked.append(article)
        return picked

    brazil = take(lambda a: _is_brazil_macro(a), 6)
    global_stories = take(lambda a: _is_global_macro(a), 5)
    ai = take(lambda a: _is_ai(a), 5)

    # Backfill with the strongest remaining stories so the column is never thin.
    remaining = take(lambda a: True, 4)

    plan = EditorialPlan(
        edition_type=edition_type,
        date_str=datetime.now(SAO_PAULO_TZ).strftime("%d/%m/%Y"),
        sections=SECTION_MAP.get(edition_type, MORNING_SECTIONS),
        brazil=brazil,
        global_stories=global_stories,
        ai=ai,
        quotes=list(quotes or []),
        feedback_rules=[r for r in (feedback_rules or []) if r and r.strip()],
    )
    if remaining:
        # Distribute leftovers into the bucket they belong to.
        for article in remaining:
            if _is_ai(article):
                plan.ai.append(article)
            elif article.region == "BR":
                plan.brazil.append(article)
            else:
                plan.global_stories.append(article)

    plan.mood = market_mood(plan.quotes) if plan.quotes else {}
    return plan


# ---------------------------------------------------------------------------
# Deterministic renderers
# ---------------------------------------------------------------------------
def _digest_block(plan: EditorialPlan) -> str:
    blocks: list[str] = []

    def section(title: str, articles: Sequence[EnrichedArticle]) -> None:
        if not articles:
            return
        lines: list[str] = []
        for article in articles:
            entities = f" | Ativos: {', '.join(article.entities)}" if article.entities else ""
            lines.append(
                f"- [{article.region} | {article.theme_label} | {article.sentiment} "
                f"| pulso {article.pulse_score:.0f}"
                + (f" | {article.corroboration_count} veículos" if article.corroboration_count > 1 else "")
                + f"] {article.title} ({article.source_name}){entities}\n"
                f"  Resumo: {article.executive_summary}"
            )
        blocks.append(f"### {title}\n" + "\n".join(lines))

    section("Brasil em Foco", plan.brazil)
    section("EUA & Global", plan.global_stories)
    section("Fronteira de IA", plan.ai)
    return "\n\n".join(blocks)


def build_prompt(
    edition_type: EditionType,
    plan: EditorialPlan,
    feedback_notes: Sequence[str] | None = None,
) -> str:
    """Build the LLM prompt for one edition."""
    specs = SECTION_MAP.get(edition_type, MORNING_SECTIONS)
    angle = (
        "Nota de pregao. Prepara o investidor para a abertura de B3 e NYSE: "
        "o que vem da Asia e da Europa overnight, o agenda macro do dia, "
        "os catalisadores de IA e o posicionamento antes do primeiro negocio."
        if edition_type == "Morning Call"
        else "Fechamento do dia. Analisa como B3, USD/BRL e Wall Street "
        "precificaram as noticias, o que ficou no preco e o que observar amanha."
    )

    feedback_block = ""
    notes = [n for n in (feedback_notes or []) if n and n.strip()]
    if notes:
        bullets = "\n".join(f"- {note}" for note in notes[-12:])
        feedback_block = (
            "\nDIRETRIZES DO AUTOR (obrigatorias, prioridade maxima):\n" + bullets
        )

    market_block = render_market_block(plan.quotes, "Placar")
    header_lines = [f"## {spec.title}" for spec in specs if spec.kind != "auto"]

    return (
        f"{BASE_EDITORIAL_STYLE}\n\n"
        f"EDICAO: {edition_type} - {plan.date_str}\n"
        f"ANGULO: {angle}\n\n"
        f"{feedback_block}\n"
        f"{STYLE_EN}\n\n"
        f"PLACAR DE MERCADO (use estes números exatos, nao invente outros):\n{market_block}\n\n"
        f"MATERIAL PARA AS SECOES:\n{_digest_block(plan)}\n\n"
        "TAREFA: escreva a coluna completa em markdown. Use exatamente estes "
        "titulos de secao, nesta ordem, com um titulo de nivel 2 (##):\n"
        + "\n".join(header_lines)
        + "\n\nComece com uma linha de titulo de nivel 1 (#) que seja a manchete "
        "da coluna. Depois as secoes. Cada secao com 2 a 4 paragrafos curtos "
        "(ou bullets, onde o titulo da secao pedir). Nao inclua a secao de "
        "placar - ela e inserida automaticamente."
    )


_HEADING_RE = re.compile(r"^#{1,6}\s*(.+?)\s*$", re.MULTILINE)


def _parse_sections(text: str) -> dict[str, str]:
    """Split an LLM response into `{normalised title: body}`."""
    matches = list(_HEADING_RE.finditer(text or ""))
    sections: dict[str, str] = {}
    for index, match in enumerate(matches):
        title = normalize(match.group(1))
        start = match.end()
        end = matches[index + 1].start() if index + 1 < len(matches) else len(text)
        body = (text[start:end] or "").strip()
        sections[title] = body
    return sections


def _match_section(sections: dict[str, str], spec: SectionSpec) -> str:
    """Find the LLM section matching a spec, tolerating small title drift."""
    target = normalize(spec.title)
    if target in sections:
        return sections[target]
    for title, body in sections.items():
        if target in title or title in target:
            return body
    # "Cenário Base vs. Cenário de Risco" -> try the first two words.
    head = " ".join(target.split()[:2])
    for title, body in sections.items():
        if title.startswith(head):
            return body
    return ""


_UNKNOWN_TICKER_RE = re.compile(r"\b[A-Z]{2,5}[0-9]{0,2}\b")


def strip_unknown_tickers(body: str, allowed: set[str]) -> tuple[str, list[str]]:
    """Remove ticker-like tokens that do not exist in the source material.

    Only symbols known to the entity universe are stripped, so ordinary
    acronyms (CEO, IA, PIB) survive untouched.
    """
    stripped: list[str] = []

    def replace(match: re.Match[str]) -> str:
        token = match.group(0)
        if token in allowed:
            return token
        if token in UNIVERSE or token in {
            "OPENAI", "ANTHROPIC", "DEEPSEEK", "GEMINI", "CLAUDE", "XAI", "MISTRAL"
        }:
            stripped.append(token)
            return ""
        return token

    cleaned = _UNKNOWN_TICKER_RE.sub(replace, body or "")
    cleaned = re.sub(r"[ \t]{2,}", " ", cleaned)
    cleaned = re.sub(r"\(\s*\)", "", cleaned)
    cleaned = re.sub(r"\n{3,}", "\n\n", cleaned)
    return cleaned.strip(), stripped


def validate_draft(
    body: str, plan: EditorialPlan, min_chars: int = 700
) -> list[str]:
    """Return a list of quality issues found in a generated column."""
    issues: list[str] = []
    if not body or len(body) < min_chars:
        issues.append(f"texto curto demais ({len(body or '')} caracteres)")
    for spec in plan.sections:
        if spec.kind == "auto":
            continue
        if normalize(spec.title) not in normalize(body):
            issues.append(f"secao ausente: {spec.title}")
    _, stripped = strip_unknown_tickers(body, plan.allowed_symbols)
    if stripped:
        issues.append("tickers nao confirmados removidos: " + ", ".join(stripped))
    return issues


def _compose(
    plan: EditorialPlan,
    llm_sections: dict[str, str],
    headline: str,
) -> tuple[str, list[str]]:
    """Assemble the final markdown, filling gaps deterministically."""
    parts: list[str] = [f"# {headline}", f"_{plan.edition_type} - {plan.date_str}_", ""]
    issues: list[str] = []

    for spec in plan.sections:
        body = ""
        if spec.kind == "narrative":
            body = _match_section(llm_sections, spec)
            if not body:
                issues.append(f"secao narrativa preenchida pelo gerador local: {spec.title}")
                body = {
                    "radar": render_radar,
                    "cenario": render_scenario,
                    "precificado": render_precified,
                    "takeaway": render_takeaway,
                }.get(spec.key, lambda p: "")(plan)
        elif spec.kind == "bullets":
            body = _match_section(llm_sections, spec)
            if not body or len(body) < 80:
                issues.append(f"secao de bullets preenchida pelo gerador local: {spec.title}")
                body = {
                    "brasil": lambda p: _bullets(p.brazil, "Sem destaques locais adicionais na janela atual."),
                    "global": lambda p: _bullets(
                        p.global_stories, "Sem destaques externos na janela atual."
                    ),
                    "ia": lambda p: _bullets(
                        p.ai, "Sem anuncios relevantes de IA nas últimas horas."
                    ),
                    "agenda": render_agenda,
                    "amanha": render_agenda,
                }.get(spec.key, lambda p: "")(plan)
        elif spec.kind == "auto":
            body = render_market_block(plan.quotes, spec.title)

        parts.append(f"## {spec.title}")
        parts.append(body.strip() or "_Sem conteudo._")
        parts.append("")

    return "\n".join(parts).strip() + "\n", issues


def _fallback_editorial(
    edition_type: EditionType,
    articles: Sequence[EnrichedArticle],
    feedback_notes: Sequence[str] | None,
    date_str: str,
    quotes: Sequence[Quote] | None = None,
    plan: EditorialPlan | None = None,
) -> EditorialDraft:
    """Deterministic column - used when no LLM is available."""
    if plan is None:
        plan = build_plan(edition_type, articles, quotes, feedback_notes)
    plan.date_str = date_str

    all_articles = plan.all_articles
    if all_articles:
        lead = all_articles[0]
        theme_info = _dominant_theme(all_articles)
        theme_word = theme_info[0].short if theme_info else "Mercado"
        headline = f"{lead.title} - {theme_word} no radar"
    else:
        headline = f"{edition_type} - {date_str}: mercados em espera"

    body, issues = _compose(plan, {}, headline)
    body, stripped = strip_unknown_tickers(body, plan.allowed_symbols)
    if stripped:
        issues.append("tickers nao confirmados removidos: " + ", ".join(stripped))

    return EditorialDraft(
        edition_type=edition_type,
        edition_date=date_str,
        headline=headline,
        body_markdown=body,
        source_count=len(all_articles),
        feedback_rules_applied=list(feedback_notes or [])[-12:],
        sections=[
            {"key": spec.key, "title": spec.title}
            for spec in plan.sections
        ],
        market_snapshot=plan.mood,
        provider="offline",
        quality_issues=issues,
        generated_at=datetime.now(SAO_PAULO_TZ).isoformat(),
    )


def generate_editorial_post(
    edition_type: EditionType,
    articles: Sequence[EnrichedArticle],
    feedback_notes: Sequence[str] | None = None,
    market_quotes: Sequence[Quote] | None = None,
    learned_rules: Sequence[str] | None = None,
) -> EditorialDraft:
    """Generate an authorial Morning Call or Closing Bell column.

    Uses the configured LLM provider when available and always falls back to a
    deterministic, data-driven renderer.
    """
    notes = [n.strip() for n in (feedback_notes or []) if n and n.strip()]
    all_rules = notes + [r for r in (learned_rules or []) if r and r.strip()]
    date_str = datetime.now(SAO_PAULO_TZ).strftime("%d/%m/%Y")

    plan = build_plan(edition_type, articles, market_quotes, all_rules)
    plan.date_str = date_str

    if not plan.all_articles:
        return _fallback_editorial(
            edition_type, articles, all_rules, date_str, market_quotes, plan
        )

    client = get_client()
    if client.available:
        prompt = build_prompt(edition_type, plan, all_rules)
        result = client.generate(prompt)
        if result and result.text:
            text = result.text.strip()
            sections = _parse_sections(text)
            headline = ""
            for match in _HEADING_RE.finditer(text):
                if match.group(0).startswith("# "):
                    headline = match.group(1).strip()
                    break
            if not headline:
                first_line = next((line for line in text.splitlines() if line.strip()), "")
                headline = first_line.lstrip("# ").strip()[:180]
            headline = headline or f"{edition_type} - {date_str}"

            body, issues = _compose(plan, sections, headline)
            body, stripped = strip_unknown_tickers(body, plan.allowed_symbols)
            if stripped:
                issues.append("tickers nao confirmados removidos: " + ", ".join(stripped))
            issues.extend(validate_draft(body, plan))

            return EditorialDraft(
                edition_type=edition_type,
                edition_date=date_str,
                headline=headline[:220],
                body_markdown=body,
                source_count=len(plan.all_articles),
                feedback_rules_applied=all_rules[-12:],
                sections=[{"key": s.key, "title": s.title} for s in plan.sections],
                market_snapshot=plan.mood,
                provider=result.provider,
                quality_issues=sorted(set(issues)),
                generated_at=datetime.now(SAO_PAULO_TZ).isoformat(),
            )

    return _fallback_editorial(
        edition_type, articles, all_rules, date_str, market_quotes, plan
    )
