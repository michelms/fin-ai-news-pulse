"""Deterministic section renderers for the editorial engine.

These produce the parts of a column that must be *exact*: the market scorecard
and the story bullets. Everything here is derived from real data - never
generated - so a price or a ticker can never be invented.

The narrative sections (radar, scenario, takeaway) are also rendered here as a
deterministic fallback, so a column is complete even with no LLM available.
"""

from __future__ import annotations

from collections.abc import Sequence

from src.core.market_data import Quote, market_mood
from src.core.themes import theme_for_key


def _fmt_num(value: float | None) -> str:
    """Format a number the way a Brazilian desk writes it."""
    if value is None:
        return "n/d"
    if abs(value) >= 1000:
        return f"{value:,.0f}".replace(",", ".")
    return f"{value:,.2f}".replace(",", ".")


def render_market_block(
    quotes: Sequence[Quote], title: str = "Placar do Mercado"
) -> str:
    """Render the Market Board as an exact, non-hallucinatable table."""
    if not quotes:
        return "_Sem dados de mercado disponíveis no momento._"

    priced = [q for q in quotes if q.price is not None]
    if not priced:
        return "_Sem dados de mercado disponíveis no momento._"

    lines = [
        "| Ativo | Último | Var. | Var. % |",
        "| --- | ---: | ---: | ---: |",
    ]
    for quote in priced:
        change = _fmt_num(quote.change)
        pct = f"{quote.change_pct:+.2f}%" if quote.change_pct is not None else "n/d"
        lines.append(
            f"| {quote.symbol} ({quote.label}) | {_fmt_num(quote.price)} | {change} | {pct} |"
        )

    mood = market_mood(list(quotes))
    summary = (
        f"**Tom de mercado: {mood['tone']}** — média {mood['avg_change_pct']:+.2f}% "
        f"({mood['advancers']} em alta / {mood['decliners']} em baixa). "
        f"Melhor: {mood['best']['label']} ({mood['best']['change_pct']:+.2f}%). "
        f"Pior: {mood['worst']['label']} ({mood['worst']['change_pct']:+.2f}%)."
    )
    return "\n".join(lines) + "\n\n" + summary


def bullet_for(article) -> str:
    """One tight, self-contained bullet."""
    summary = getattr(article, "bullet_summary", "") or article.executive_summary
    tags = f" _[{', '.join(article.entities[:3])}]_" if article.entities else ""
    confirm = (
        f" _(confirmado por {article.corroboration_count} veículos)_"
        if article.corroboration_count > 1
        else ""
    )
    return (
        f"- **{article.source_name}** · _{article.sentiment}_ · "
        f"**{article.title}** — {summary}{tags}{confirm}"
    )


def bullets(articles: Sequence, empty: str) -> str:
    """Render a bullet list, or a graceful empty-state line."""
    if not articles:
        return f"_{empty}_"
    return "\n".join(bullet_for(a) for a in articles)


def dominant_theme(articles: Sequence):
    """Return `(theme, count)` for the most represented theme."""
    counts: dict[str, int] = {}
    for article in articles:
        counts[article.theme] = counts.get(article.theme, 0) + 1
    if not counts:
        return None
    key = max(counts, key=lambda k: counts[k])
    return theme_for_key(key), counts[key]


def _entities_of(articles: Sequence, limit: int = 6) -> list[str]:
    out: list[str] = []
    for article in articles:
        for symbol in article.entities:
            if symbol not in out:
                out.append(symbol)
            if len(out) >= limit:
                return out
    return out


def render_radar(plan) -> str:
    """Narrative opener, framed for the edition being written.

    A Morning Call looks forward at the session; a Closing Bell looks back at
    what the session priced. The two must not read the same.
    """
    all_articles = plan.all_articles
    if not all_articles:
        return (
            "Nenhuma notícia relevante foi ingerida na janela de três dias. "
            "Sem material consistente para um radar hoje."
        )

    lead = all_articles[0]
    theme_info = dominant_theme(all_articles)
    mood = plan.mood or {}
    bulls = sum(1 for a in all_articles if a.sentiment == "Bullish")
    bears = sum(1 for a in all_articles if a.sentiment == "Bearish")
    neutral = len(all_articles) - bulls - bears
    skew = (
        "apetite por risco"
        if bulls > bears
        else ("defensividade" if bears > bulls else "indecisão")
    )

    paragraphs: list[str] = []

    if theme_info:
        theme, count = theme_info
        if plan.edition_type == "Morning Call":
            paragraphs.append(
                f"O radar de hoje aponta para **{theme.label}**, responsável por "
                f"{count} das {len(all_articles)} histórias da janela. O ponto de "
                f"partida para a abertura é **{lead.title}** ({lead.source_name}), "
                f"que reúne o maior pulso da janela e deve comandar o humor de B3."
            )
        else:
            paragraphs.append(
                f"O fechamento foi marcado por **{theme.label}**, responsável por "
                f"{count} das {len(all_articles)} histórias da janela. A história "
                f"que comandou o dia foi **{lead.title}** ({lead.source_name})."
            )
    else:
        paragraphs.append(
            f"O ponto de partida de hoje é **{lead.title}** ({lead.source_name})."
        )

    paragraphs.append(
        f"A leitura cruzada mostra {len(plan.brazil)} histórias de macro Brasil, "
        f"{len(plan.global_stories)} do Exterior e {len(plan.ai)} na fronteira de IA. "
        f"O fluxo de sentimento aponta para {skew} ({bulls} otimistas, "
        f"{bears} pessimistas e {neutral} neutros), sinalizando "
        f"{'defensividade' if bears > bulls else 'demanda por risco'} no curto prazo."
    )

    if mood.get("tone") and mood.get("tone") != "Sem dados":
        best = mood.get("best") or {}
        worst = mood.get("worst") or {}
        if plan.edition_type == "Morning Call":
            paragraphs.append(
                f"O prega entrega um tom **{mood['tone']}**, com "
                f"média de {mood.get('avg_change_pct', 0):+.2f}% nos ativos "
                f"monitorados. A liderança fica com {best.get('label', 'n/d')} "
                f"({best.get('change_pct', 0):+.2f}%) e a maior pressão com "
                f"{worst.get('label', 'n/d')} ({worst.get('change_pct', 0):+.2f}%). "
                f"Leia esse movimento como virada pontual, e não como tendência."
            )
        else:
            paragraphs.append(
                f"O dia fechou em **{mood['tone']}**, com média de "
                f"{mood.get('avg_change_pct', 0):+.2f}% nos ativos monitorados. "
                f"{best.get('label', 'n/d')} liderou "
                f"({best.get('change_pct', 0):+.2f}%) e {worst.get('label', 'n/d')} "
                f"sofreu a maior queda ({worst.get('change_pct', 0):+.2f}%)."
            )

    return " ".join(paragraphs)


def render_scenario(plan) -> str:
    """Base-case vs risk-case box."""
    all_articles = plan.all_articles
    if not all_articles:
        return "_Sem histórias para montar cenários._"

    theme_info = dominant_theme(all_articles)
    theme_label = theme_info[0].label if theme_info else "o tema dominante"
    top_entities = _entities_of(all_articles, 4)
    bearish = [a for a in all_articles if a.sentiment == "Bearish"]
    bullish = [a for a in all_articles if a.sentiment == "Bullish"]
    anchors = ", ".join(top_entities) if top_entities else "os ativos de referência"

    base = (
        f"**Cenário base:** o fluxo de **{theme_label}** segue dominante e o mercado "
        f"continua precificando melhora marginal em {anchors}. A leitura é de "
        f"consolidação: os catalisadores seguem presentes, mas sem aceleração "
        f"suficiente para um movimento de ruptura."
    )

    if bearish:
        risk = (
            f"**Cenário de risco:** a notícia mais relevante do bloco negativo — "
            f"**{bearish[0].title}** ({bearish[0].source_name}) — pode interromper "
            f"o fluxo e reprecificar {anchors} na direção oposta. Este é o ponto "
            f"de maior fragilidade do dia."
        )
    else:
        risk = (
            f"**Cenário de risco:** um desencontro de guidance ou uma leitura macro "
            f"mais dura no Exterior pode interromper o fluxo e reprecificar "
            f"{anchors} na direção oposta."
        )

    if bullish:
        risk += (
            f" O contra-ponto é que {bullish[0].source_name} mantém o tom "
            f"construtivo em \"{bullish[0].title[:70]}\", o que limita o "
            f"cenário de risco."
        )

    return base + "\n\n" + risk


def render_agenda(plan) -> str:
    """What to watch, derived from the material actually ingested."""
    watch: list[str] = []
    seen_themes: set[str] = set()

    for article in plan.all_articles:
        if article.theme in seen_themes:
            continue
        seen_themes.add(article.theme)
        theme = theme_for_key(article.theme)
        watch.append(
            f"- **{theme.label}:** {article.title} ({article.source_name})."
        )
        if len(watch) >= 5:
            break

    entities = _entities_of(plan.all_articles, 6)
    if entities:
        watch.append(f"- **Ativos a monitorar:** {', '.join(entities)}.")

    confirmed = [a for a in plan.all_articles if a.corroboration_count > 1]
    if confirmed:
        watch.append(
            f"- **Confirmação entre agências:** {len(confirmed)} histórias foram "
            f"reportadas por mais de um veículo — maior peso para a leitura de "
            f"consenso."
        )

    if not watch:
        return "_Sem agenda para a janela atual._"
    return "\n".join(watch)


def render_precified(plan) -> str:
    """Closing Bell: what the market actually priced in."""
    all_articles = plan.all_articles
    if not all_articles:
        return "_Sem histórias para avaliar._"
    mood = plan.mood or {}
    theme_info = dominant_theme(all_articles)

    lines: list[str] = []
    if mood.get("tone") and mood["tone"] != "Sem dados":
        best = mood.get("best") or {}
        worst = mood.get("worst") or {}
        lines.append(
            f"O dia fechou em **{mood['tone']}**, com média de "
            f"{mood.get('avg_change_pct', 0):+.2f}% nos ativos monitorados. "
            f"{best.get('label', 'n/d')} liderou ({best.get('change_pct', 0):+.2f}%) "
            f"e {worst.get('label', 'n/d')} teve a maior queda "
            f"({worst.get('change_pct', 0):+.2f}%)."
        )
    if theme_info:
        theme, count = theme_info
        lines.append(
            f"O eixo que explica o fechamento foi **{theme.label}** "
            f"({count} das {len(all_articles)} histórias da janela)."
        )
    bullish = [a for a in all_articles if a.sentiment == "Bullish"]
    bearish = [a for a in all_articles if a.sentiment == "Bearish"]
    lines.append(
        f"O consenso de mercado ficou em {len(bullish)} histórias otimistas contra "
        f"{len(bearish)} pessimistas. "
        + (
            "O prêmio de risco subiu."
            if len(bearish) > len(bullish)
            else "O prêmio de risco recuou."
        )
        + " A leitura do dia confirma que o mercado premiou volume sobre direção."
    )
    return " ".join(lines)


def render_takeaway(plan) -> str:
    """Closing positioning paragraph."""
    all_articles = plan.all_articles
    if not all_articles:
        return "_Sem conteúdo para um takeaway._"
    theme_info = dominant_theme(all_articles)
    theme_label = theme_info[0].label if theme_info else "o macro dominante"
    lead = all_articles[0]
    entities = _entities_of(all_articles, 3)
    anchors = ", ".join(entities) if entities else "os ativos de referência"
    tone = (plan.mood or {}).get("tone", "Neutro")

    return (
        f"**Posição:** manter exposição seletiva em {anchors} enquanto "
        f"**{theme_label.lower()}** seguir no driver da agenda. A leitura de hoje "
        f"premia o que tem catalisador verificável — o caso de "
        f"**{lead.title[:80]}** ({lead.source_name}) — e penaliza exposição sem "
        f"gatilho. Com o prega em **{tone}**, o risco não está no tamanho da "
        f"posição, está na duração da tese: reduza o risco de evento antes de "
        f"qualquer desvio de macro. O ponto de invalidez é uma reversão na curva "
        f"local ou na política do Fed; o ponto de ganho é a confirmação do fluxo "
        f"estrangeiro e a manutenção do prêmio de risco nos ativos de crescimento "
        f"do Ibovespa."
    )
