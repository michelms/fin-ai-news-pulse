from __future__ import annotations

from datetime import datetime
import os
from typing import Literal
from zoneinfo import ZoneInfo

from google import genai
from pydantic import BaseModel

from src.ai.analyzer import EnrichedArticle

EditionType = Literal["Morning Call", "Closing Bell"]
SAO_PAULO_TZ = ZoneInfo("America/Sao_Paulo")

BASE_EDITORIAL_STYLE = """
You are the Chief Market Strategist writing an authorial, high-conviction daily column for Brazilian and global investors.
Focus areas:
1. Brazil Macro & Markets (Selic, IPCA, Fiscal, Ibovespa, USD/BRL, B3 corporate news) — primary weight (~55%).
2. US Macro & Wall Street (Fed, Treasuries, S&P 500, Nasdaq, earnings).
3. Artificial Intelligence & Tech (frontier models, AI infrastructure/chips, enterprise adoption, Brazilian tech/AI).

Structure:
- Punchy, original headline (no generic clickbait).
- **O Radar do Dia / Market Pulse** (2–3 crisp paragraphs connecting Brazil, US, and AI catalysts).
- **Brasil em Foco** (bullet points on key local drivers).
- **EUA, Global & Inteligência Artificial** (bullet points on international macro & AI breakthroughs).
- **Takeaway Estratégico** (1 sharp closing paragraph on positioning/risk).

Tone: Authoritative, analytical, direct, institutional yet accessible (blend of Brazil Journal and Bloomberg Opinion). Write in Portuguese (pt-BR) with standard English financial/AI terms where natural.
""".strip()


class EditorialDraft(BaseModel):
    edition_type: EditionType
    edition_date: str
    headline: str
    body_markdown: str
    source_count: int
    feedback_rules_applied: list[str]


def _build_prompt(
    edition_type: EditionType,
    articles: list[EnrichedArticle],
    feedback_notes: list[str],
    date_str: str,
) -> str:
    angle = (
        "Pre-market opening note preparing investors for B3 & NYSE sessions, overnight Asia/Europe moves, and key economic/AI triggers today."
        if edition_type == "Morning Call"
        else "End-of-day market wrap analyzing how B3, USD/BRL, Wall Street, and AI headlines played out today and what to watch tomorrow."
    )

    feedback_block = ""
    if feedback_notes:
        bullets = "\n".join(f"- {note}" for note in feedback_notes[-10:])
        feedback_block = f"\nMANDATORY AUTHOR STYLE & FEEDBACK REFINEMENTS (follow strictly):\n{bullets}\n"

    digest_lines = []
    for idx, art in enumerate(articles[:18], start=1):
        ents = f" | Tickers: {', '.join(art.entities)}" if art.entities else ""
        digest_lines.append(
            f"{idx}. [{art.region} | {art.topic} | {art.sentiment}] {art.title} ({art.source_name}){ents}\n"
            f"   Takeaway: {art.executive_summary}"
        )

    return (
        f"{BASE_EDITORIAL_STYLE}\n"
        f"{feedback_block}\n"
        f"EDITION: {edition_type} — {date_str}\n"
        f"ANGLE: {angle}\n\n"
        f"TOP CURATED STORIES:\n" + "\n".join(digest_lines)
    )


def _fallback_editorial(
    edition_type: EditionType,
    articles: list[EnrichedArticle],
    feedback_notes: list[str],
    date_str: str,
) -> EditorialDraft:
    br_econ = [a for a in articles if a.region == "BR" and a.topic == "Economics and Finance"][:4]
    intl_econ = [a for a in articles if a.region != "BR" and a.topic == "Economics and Finance"][:3]
    ai_stories = [a for a in articles if a.topic == "AI"][:4]

    lead = br_econ[0].title if br_econ else (articles[0].title if articles else "Mercados & IA em foco")
    headline = f"{edition_type} ({date_str}): {lead}"

    br_bullets = "\n".join(
        f"- **{a.source_name} ({a.sentiment}):** {a.title} — {a.executive_summary}" for a in br_econ
    ) or "- Sem destaques locais adicionais na janela atual."

    intl_bullets = "\n".join(
        f"- **[{a.region}] {a.source_name} ({a.sentiment}):** {a.title} — {a.executive_summary}"
        for a in intl_econ
    ) or "- Acompanhando abertura/fechamento externo."

    ai_bullets = "\n".join(
        f"- **[{a.region}] {a.source_name}:** {a.title} — {a.executive_summary}" for a in ai_stories
    ) or "- Sem novos anúncios relevantes de IA nas últimas horas."

    style_footer = ""
    if feedback_notes:
        style_footer = "\n\n---\n*Diretrizes editoriais aplicadas:* " + " | ".join(feedback_notes[-3:])

    body = (
        f"### {headline}\n\n"
        f"**O Radar do Dia**\n"
        f"A agenda de {'abertura' if edition_type == 'Morning Call' else 'fechamento'} combina a leitura dos vetores "
        f"macroeconômicos domésticos com o fluxo global de tecnologia e inteligência artificial.\n\n"
        f"**Brasil em Foco (Economia & Finanças)**\n{br_bullets}\n\n"
        f"**EUA & Global (Economia & Finanças)**\n{intl_bullets}\n\n"
        f"**Fronteira de Inteligência Artificial**\n{ai_bullets}\n\n"
        f"**Takeaway Estratégico**\n"
        f"Monitore o cruzamento entre juros/câmbio locais e a tração de investimentos em infraestrutura de IA nos EUA."
        f"{style_footer}"
    )

    return EditorialDraft(
        edition_type=edition_type,
        edition_date=date_str,
        headline=headline,
        body_markdown=body,
        source_count=len(articles[:18]),
        feedback_rules_applied=feedback_notes[-10:],
    )


def generate_editorial_post(
    edition_type: EditionType,
    articles: list[EnrichedArticle],
    feedback_notes: list[str] | None = None,
) -> EditorialDraft:
    """Generate an authorial Morning Call or Closing Bell column using Gemini (or structured fallback)."""
    notes = [n.strip() for n in (feedback_notes or []) if n.strip()]
    date_str = datetime.now(SAO_PAULO_TZ).strftime("%d/%m/%Y")

    api_key = os.getenv("GEMINI_API_KEY", "").strip()
    if api_key:
        try:
            client = genai.Client(api_key=api_key)
            prompt = _build_prompt(edition_type, articles, notes, date_str)
            response = client.models.generate_content(
                model="gemini-2.5-flash",
                contents=prompt,
            )
            text = (response.text or "").strip()
            if text:
                first_line = text.splitlines()[0].lstrip("# ").strip()
                return EditorialDraft(
                    edition_type=edition_type,
                    edition_date=date_str,
                    headline=first_line[:180] or f"{edition_type} — {date_str}",
                    body_markdown=text,
                    source_count=len(articles[:18]),
                    feedback_rules_applied=notes[-10:],
                )
        except Exception:
            pass

    return _fallback_editorial(edition_type, articles, notes, date_str)