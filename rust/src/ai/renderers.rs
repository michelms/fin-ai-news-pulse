//! Deterministic editorial sections and exact market scorecard rendering.

use super::editorial::{EditionType, EditorialPlan};
use crate::{
    domain::{
        models::{EnrichedArticle, SentimentLabel},
        text::take_chars,
        themes::{Theme, theme_for_key},
    },
    market::{MarketMood, Quote, market_mood},
};

fn fmt_num(value: Option<f64>) -> String {
    let Some(value) = value else {
        return "n/d".to_owned();
    };
    if value.abs() >= 1000.0 {
        let rounded = format!("{value:.0}");
        let (sign, digits) = rounded
            .strip_prefix('-')
            .map_or(("", rounded.as_str()), |digits| ("-", digits));
        let mut groups = Vec::new();
        let mut remaining = digits;
        while remaining.len() > 3 {
            let split = remaining.len() - 3;
            groups.push(&remaining[split..]);
            remaining = &remaining[..split];
        }
        groups.push(remaining);
        groups.reverse();
        format!("{sign}{}", groups.join("."))
    } else {
        // This intentionally matches the Python desk formatter: decimal points
        // remain dots; only thousands separators become Brazilian dots.
        format!("{value:.2}")
    }
}

#[must_use]
pub fn render_market_block(quotes: &[Quote]) -> String {
    let priced: Vec<_> = quotes
        .iter()
        .filter(|quote| quote.price.is_some())
        .collect();
    if priced.is_empty() {
        return "_Sem dados de mercado disponíveis no momento._".to_owned();
    }

    let mut lines = vec![
        "| Ativo | Último | Var. | Var. % |".to_owned(),
        "| --- | ---: | ---: | ---: |".to_owned(),
    ];
    for quote in priced {
        let pct = quote
            .change_pct
            .map_or_else(|| "n/d".to_owned(), |value| format!("{value:+.2}%"));
        lines.push(format!(
            "| {} ({}) | {} | {} | {} |",
            quote.symbol,
            quote.label,
            fmt_num(quote.price),
            fmt_num(quote.change),
            pct
        ));
    }

    let mood = market_mood(quotes);
    let mut output = lines.join("\n");
    output.push_str(&format!(
        "\n\n**Tom de mercado: {}** — média {:+.2}% ({} em alta / {} em baixa).",
        mood.tone, mood.avg_change_pct, mood.advancers, mood.decliners
    ));
    if let (Some(best), Some(worst)) = (&mood.best, &mood.worst) {
        output.push_str(&format!(
            " Melhor: {} ({:+.2}%). Pior: {} ({:+.2}%).",
            best.label,
            best.change_pct.unwrap_or(0.0),
            worst.label,
            worst.change_pct.unwrap_or(0.0)
        ));
    }
    output
}

#[must_use]
pub fn bullet_for(article: &EnrichedArticle) -> String {
    let summary = if article.bullet_summary.trim().is_empty() {
        &article.executive_summary
    } else {
        &article.bullet_summary
    };
    let tags = if article.entities.is_empty() {
        String::new()
    } else {
        format!(
            " _[{}]_",
            article
                .entities
                .iter()
                .take(3)
                .cloned()
                .collect::<Vec<_>>()
                .join(", ")
        )
    };
    let confirmation = if article.corroboration_count > 1 {
        format!(
            " _(confirmado por {} veículos)_",
            article.corroboration_count
        )
    } else {
        String::new()
    };
    format!(
        "- **{}** · _{}_ · **{}** — {}{}{}",
        article.source_name, article.sentiment, article.title, summary, tags, confirmation
    )
}

#[must_use]
pub fn bullets(articles: &[&EnrichedArticle], empty: &str) -> String {
    if articles.is_empty() {
        return format!("_{empty}_");
    }
    articles
        .iter()
        .map(|article| bullet_for(article))
        .collect::<Vec<_>>()
        .join("\n")
}

#[must_use]
pub fn dominant_theme(articles: &[&EnrichedArticle]) -> Option<(&'static Theme, usize)> {
    let mut counts: Vec<(&str, usize)> = Vec::new();
    for article in articles {
        if let Some((_, count)) = counts.iter_mut().find(|(theme, _)| *theme == article.theme) {
            *count += 1;
        } else {
            counts.push((&article.theme, 1));
        }
    }
    let mut dominant = None;
    for item in counts {
        if dominant
            .as_ref()
            .is_none_or(|(_, count): &(&str, usize)| item.1 > *count)
        {
            dominant = Some(item);
        }
    }
    dominant.map(|(theme, count)| (theme_for_key(theme), count))
}

fn entities_of(articles: &[&EnrichedArticle], limit: usize) -> Vec<String> {
    let mut output = Vec::new();
    for article in articles {
        for symbol in &article.entities {
            if !output.contains(symbol) {
                output.push(symbol.clone());
            }
            if output.len() >= limit {
                return output;
            }
        }
    }
    output
}

fn usable_mood(mood: Option<&MarketMood>) -> Option<&MarketMood> {
    mood.filter(|mood| mood.tone != "Sem dados")
}

#[must_use]
pub fn render_radar(plan: &EditorialPlan<'_>) -> String {
    let articles = plan.all_articles();
    if articles.is_empty() {
        return "Nenhuma notícia relevante foi ingerida na janela de três dias. Sem material consistente para um radar hoje.".to_owned();
    }
    let lead = articles[0];
    let bulls = articles
        .iter()
        .filter(|article| article.sentiment == SentimentLabel::Bullish)
        .count();
    let bears = articles
        .iter()
        .filter(|article| article.sentiment == SentimentLabel::Bearish)
        .count();
    let neutral = articles.len() - bulls - bears;
    let skew = if bulls > bears {
        "apetite por risco"
    } else if bears > bulls {
        "defensividade"
    } else {
        "indecisão"
    };
    let mut paragraphs = Vec::new();

    if let Some((theme, count)) = dominant_theme(&articles) {
        if plan.edition_type == EditionType::MorningCall {
            paragraphs.push(format!(
                "O radar de hoje aponta para **{}**, responsável por {} das {} histórias da janela. O ponto de partida para a abertura é **{}** ({}), que reúne o maior pulso da janela e deve comandar o humor de B3.",
                theme.label, count, articles.len(), lead.title, lead.source_name
            ));
        } else {
            paragraphs.push(format!(
                "O fechamento foi marcado por **{}**, responsável por {} das {} histórias da janela. A história que comandou o dia foi **{}** ({}).",
                theme.label, count, articles.len(), lead.title, lead.source_name
            ));
        }
    } else {
        paragraphs.push(format!(
            "O ponto de partida de hoje é **{}** ({}).",
            lead.title, lead.source_name
        ));
    }
    paragraphs.push(format!(
        "A leitura cruzada mostra {} histórias de macro Brasil, {} do Exterior e {} na fronteira de IA. O fluxo de sentimento aponta para {} ({} otimistas, {} pessimistas e {} neutros), sinalizando {} no curto prazo.",
        plan.brazil.len(),
        plan.global_stories.len(),
        plan.ai.len(),
        skew,
        bulls,
        bears,
        neutral,
        if bears > bulls { "defensividade" } else { "demanda por risco" }
    ));

    if let Some(mood) = usable_mood(plan.mood.as_ref()) {
        let best_label = mood.best.as_ref().map_or("n/d", |best| best.label.as_str());
        let worst_label = mood
            .worst
            .as_ref()
            .map_or("n/d", |worst| worst.label.as_str());
        let best_pct = mood
            .best
            .as_ref()
            .map_or(0.0, |best| best.change_pct.unwrap_or(0.0));
        let worst_pct = mood
            .worst
            .as_ref()
            .map_or(0.0, |worst| worst.change_pct.unwrap_or(0.0));
        if plan.edition_type == EditionType::MorningCall {
            paragraphs.push(format!(
                "O pregão entrega um tom **{}**, com média de {:+.2}% nos ativos monitorados. A liderança fica com {} ({:+.2}%) e a maior pressão com {} ({:+.2}%). Leia esse movimento como virada pontual, e não como tendência.",
                mood.tone, mood.avg_change_pct, best_label, best_pct, worst_label, worst_pct
            ));
        } else {
            paragraphs.push(format!(
                "O dia fechou em **{}**, com média de {:+.2}% nos ativos monitorados. {} liderou ({:+.2}%) e {} sofreu a maior queda ({:+.2}%).",
                mood.tone, mood.avg_change_pct, best_label, best_pct, worst_label, worst_pct
            ));
        }
    }
    paragraphs.join(" ")
}

#[must_use]
pub fn render_scenario(plan: &EditorialPlan<'_>) -> String {
    let articles = plan.all_articles();
    if articles.is_empty() {
        return "_Sem histórias para montar cenários._".to_owned();
    }
    let theme_label =
        dominant_theme(&articles).map_or("o tema dominante", |(theme, _)| theme.label);
    let entities = entities_of(&articles, 4);
    let anchors = if entities.is_empty() {
        "os ativos de referência".to_owned()
    } else {
        entities.join(", ")
    };
    let base = format!(
        "**Cenário base:** o fluxo de **{theme_label}** segue dominante e o mercado continua precificando melhora marginal em {anchors}. A leitura é de consolidação: os catalisadores seguem presentes, mas sem aceleração suficiente para um movimento de ruptura."
    );
    let bearish: Vec<_> = articles
        .iter()
        .filter(|article| article.sentiment == SentimentLabel::Bearish)
        .collect();
    let bullish: Vec<_> = articles
        .iter()
        .filter(|article| article.sentiment == SentimentLabel::Bullish)
        .collect();
    let mut risk = if let Some(article) = bearish.first() {
        format!(
            "**Cenário de risco:** a notícia mais relevante do bloco negativo — **{}** ({}) — pode interromper o fluxo e reprecificar {} na direção oposta. Este é o ponto de maior fragilidade do dia.",
            article.title, article.source_name, anchors
        )
    } else {
        format!(
            "**Cenário de risco:** um desencontro de guidance ou uma leitura macro mais dura no Exterior pode interromper o fluxo e reprecificar {anchors} na direção oposta."
        )
    };
    if let Some(article) = bullish.first() {
        risk.push_str(&format!(
            " O contra-ponto é que {} mantém o tom construtivo em \"{}\", o que limita o cenário de risco.",
            article.source_name,
            take_chars(&article.title, 70)
        ));
    }
    format!("{base}\n\n{risk}")
}

#[must_use]
pub fn render_agenda(plan: &EditorialPlan<'_>) -> String {
    let articles = plan.all_articles();
    let mut watch = Vec::new();
    let mut seen_themes = Vec::new();
    for article in &articles {
        if seen_themes.contains(&article.theme.as_str()) {
            continue;
        }
        seen_themes.push(article.theme.as_str());
        watch.push(format!(
            "- **{}:** {} ({}).",
            theme_for_key(&article.theme).label,
            article.title,
            article.source_name
        ));
        if watch.len() >= 5 {
            break;
        }
    }
    let entities = entities_of(&articles, 6);
    if !entities.is_empty() {
        watch.push(format!(
            "- **Ativos a monitorar:** {}.",
            entities.join(", ")
        ));
    }
    let confirmed = articles
        .iter()
        .filter(|article| article.corroboration_count > 1)
        .count();
    if confirmed > 0 {
        watch.push(format!(
            "- **Confirmação entre agências:** {confirmed} histórias foram reportadas por mais de um veículo — maior peso para a leitura de consenso."
        ));
    }
    if watch.is_empty() {
        "_Sem agenda para a janela atual._".to_owned()
    } else {
        watch.join("\n")
    }
}

#[must_use]
pub fn render_precified(plan: &EditorialPlan<'_>) -> String {
    let articles = plan.all_articles();
    if articles.is_empty() {
        return "_Sem histórias para avaliar._".to_owned();
    }
    let mut lines = Vec::new();
    if let Some(mood) = usable_mood(plan.mood.as_ref()) {
        let best = mood.best.as_ref();
        let worst = mood.worst.as_ref();
        lines.push(format!(
            "O dia fechou em **{}**, com média de {:+.2}% nos ativos monitorados. {} liderou ({:+.2}%) e {} teve a maior queda ({:+.2}%).",
            mood.tone,
            mood.avg_change_pct,
            best.map_or("n/d", |best| best.label.as_str()),
            best.map_or(0.0, |best| best.change_pct.unwrap_or(0.0)),
            worst.map_or("n/d", |worst| worst.label.as_str()),
            worst.map_or(0.0, |worst| worst.change_pct.unwrap_or(0.0)),
        ));
    }
    if let Some((theme, count)) = dominant_theme(&articles) {
        lines.push(format!(
            "O eixo que explica o fechamento foi **{}** ({} das {} histórias da janela).",
            theme.label,
            count,
            articles.len()
        ));
    }
    let bullish = articles
        .iter()
        .filter(|article| article.sentiment == SentimentLabel::Bullish)
        .count();
    let bearish = articles
        .iter()
        .filter(|article| article.sentiment == SentimentLabel::Bearish)
        .count();
    lines.push(format!(
        "O consenso de mercado ficou em {bullish} histórias otimistas contra {bearish} pessimistas. {} A leitura do dia confirma que o mercado premiou volume sobre direção.",
        if bearish > bullish {
            "O prêmio de risco subiu."
        } else {
            "O prêmio de risco recuou."
        }
    ));
    lines.join(" ")
}

#[must_use]
pub fn render_takeaway(plan: &EditorialPlan<'_>) -> String {
    let articles = plan.all_articles();
    if articles.is_empty() {
        return "_Sem conteúdo para um takeaway._".to_owned();
    }
    let theme_label =
        dominant_theme(&articles).map_or("o macro dominante", |(theme, _)| theme.label);
    let lead = articles[0];
    let entities = entities_of(&articles, 3);
    let anchors = if entities.is_empty() {
        "os ativos de referência".to_owned()
    } else {
        entities.join(", ")
    };
    let tone = plan
        .mood
        .as_ref()
        .map_or("Neutro", |mood| mood.tone.as_str());
    format!(
        "**Posição:** manter exposição seletiva em {} enquanto **{}** seguir no driver da agenda. A leitura de hoje premia o que tem catalisador verificável — o caso de **{}** ({}) — e penaliza exposição sem gatilho. Com o pregão em **{}**, o risco não está no tamanho da posição, está na duração da tese: reduza o risco de evento antes de qualquer desvio de macro. O ponto de invalidez é uma reversão na curva local ou na política do Fed; o ponto de ganho é a confirmação do fluxo estrangeiro e a manutenção do prêmio de risco nos ativos de crescimento do Ibovespa.",
        anchors,
        theme_label.to_lowercase(),
        take_chars(&lead.title, 80),
        lead.source_name,
        tone
    )
}

#[must_use]
pub fn board_for_prompt(quotes: &[Quote]) -> String {
    let lines: Vec<_> = quotes
        .iter()
        .filter(|quote| quote.price.is_some())
        .map(|quote| {
            let pct = quote
                .change_pct
                .map_or_else(|| "n/d".to_owned(), |value| format!("{value:+.2}%"));
            format!(
                "- {} ({}): {} | {}",
                quote.symbol,
                quote.label,
                quote.price.unwrap_or_default(),
                pct
            )
        })
        .collect();
    if lines.is_empty() {
        return "(dados de mercado indisponiveis)".to_owned();
    }
    let mood = market_mood(quotes);
    format!(
        "Tom de mercado: {} (média {:+.2}%, {} em alta / {} em baixa)\n{}",
        mood.tone,
        mood.avg_change_pct,
        mood.advancers,
        mood.decliners,
        lines.join("\n")
    )
}
