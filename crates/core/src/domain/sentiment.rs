//! Rule-based financial sentiment for Portuguese and English headlines.
//!
//! Longer phrases win over individual words, and nearby negators, intensifiers,
//! and softeners modify each matched signal deterministically.

use super::{
    models::SentimentLabel,
    text::{has_word_boundaries, normalize, round_to},
};
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, sync::LazyLock};

const BULLISH_PHRASES: &[(&str, f64)] = &[
    ("corte de juros", 1.0),
    ("queda da selic", 0.95),
    ("queda dos juros", 0.9),
    ("corte da selic", 1.0),
    ("juros mais baixos", 0.9),
    ("juros menores", 0.85),
    ("jurosHistorically lows", 0.9),
    ("minimo historico", 0.85),
    ("record historico", 0.9),
    ("maxima historica", 0.9),
    ("nova maxima", 0.8),
    ("superávit", 0.9),
    ("superavit primario", 0.8),
    ("resultado acima", 0.9),
    ("acima das estimativas", 0.9),
    ("acima do esperado", 0.85),
    ("aumenta o lucro", 0.85),
    ("lucro recorde", 1.0),
    ("lucro acima", 0.85),
    ("aprovacao do regulador", 0.8),
    ("aprovado pelo regulador", 0.85),
    ("aceleracao da economia", 0.9),
    ("aceleracao economica", 0.9),
    ("tendencia de alta", 0.85),
    ("sentimento otimista", 0.9),
    ("otimismo", 0.75),
    ("investimento recorde", 0.9),
    ("expansao da demanda", 0.85),
    ("boom de investimento", 0.95),
    ("capital record", 0.9),
    ("ganho de mercado", 0.8),
    ("market share gain", 0.8),
    ("strong beat", 0.95),
    ("beats estimates", 0.95),
    ("record high", 0.9),
    ("record revenue", 0.95),
    ("record profit", 1.0),
    ("raises guidance", 0.95),
    ("raises forecast", 0.9),
    ("upbeat", 0.8),
    ("soars", 0.95),
    ("surges", 0.9),
    ("jump", 0.75),
    ("jumps", 0.75),
    ("rally", 0.9),
    ("rallies", 0.9),
    ("boost", 0.75),
    ("boosts", 0.75),
    ("upgrade", 0.8),
    ("upgrades", 0.8),
    ("expansion", 0.75),
    ("approval", 0.8),
    ("approved", 0.8),
    ("greenlight", 0.8),
    ("breakthrough", 0.9),
    ("wins", 0.7),
    ("secures", 0.7),
    ("partnership", 0.6),
    ("robust", 0.8),
    ("stronger than expected", 0.9),
    ("profit", 0.5),
    ("growth", 0.65),
    ("rebound", 0.8),
    ("recovery", 0.75),
    ("optimism", 0.75),
];

const BEARISH_PHRASES: &[(&str, f64)] = &[
    ("alta da selic", -1.0),
    ("alta dos juros", -0.9),
    ("aumento de juros", -0.95),
    ("aumento da selic", -0.95),
    ("juros mais altos", -0.9),
    ("juros historicos altos", -0.9),
    ("pior resultado", -0.95),
    ("abaixo das estimativas", -0.95),
    ("abaixo do esperado", -0.85),
    ("despenca para baixo", -0.85),
    ("queda de lucro", -0.95),
    ("prejuizo", -0.9),
    ("prejuízo", -0.9),
    ("risco fiscal", -0.95),
    ("desequilibrio fiscal", -0.95),
    ("buraco fiscal", -1.0),
    ("dificuldade orcamentaria", -0.9),
    ("recessao", -1.0),
    ("recessão", -1.0),
    ("contracao economica", -0.95),
    ("estagflacao", -0.95),
    ("inflacao acelera", -0.95),
    ("inflacao acima", -0.9),
    ("pressao inflacionaria", -0.8),
    ("alta inflacionaria", -0.85),
    ("temor de inflacao", -0.85),
    ("corte de orcamento", -0.85),
    ("contingencia", -0.7),
    ("queda forte", -0.9),
    ("tomba", -0.9),
    ("despenca", -0.95),
    ("desaba", -0.85),
    ("dispara para baixo", -0.9),
    ("perde forca", -0.7),
    ("caipora", -0.9),
    ("sell-off", -0.9),
    ("selloff", -0.9),
    ("plunge", -0.95),
    ("plunges", -0.95),
    ("slump", -0.9),
    ("tumbles", -0.9),
    ("tumble", -0.9),
    ("miss", -0.85),
    ("misses estimates", -0.9),
    ("downgrade", -0.85),
    ("downgrades", -0.85),
    ("cuts guidance", -0.95),
    ("lowers guidance", -0.95),
    ("profit warning", -1.0),
    ("lawsuit", -0.8),
    ("investigation", -0.75),
    ("ban", -0.85),
    ("bans", -0.85),
    ("crackdown", -0.85),
    ("sanctions", -0.85),
    ("export controls", -0.85),
    ("tariff", -0.7),
    ("tariffs", -0.7),
    ("trade war", -0.95),
    ("war", -0.8),
    ("layoffs", -0.8),
    ("shutdown", -0.85),
    ("default", -0.95),
    ("bankruptcy", -1.0),
    ("downturn", -0.9),
    ("bearish", -0.85),
    ("weakness", -0.7),
    ("slowdown", -0.85),
    ("risks", -0.6),
    ("concern", -0.6),
    ("concerns", -0.6),
    ("uncertainty", -0.7),
];

const BULLISH_WORDS: &[(&str, f64)] = &[
    ("alta", 0.6),
    ("sobe", 0.6),
    ("sobem", 0.6),
    ("subida", 0.55),
    ("subiu", 0.55),
    ("avanca", 0.6),
    ("avançam", 0.6),
    ("ganha", 0.55),
    ("ganho", 0.55),
    ("ganhos", 0.55),
    ("lucro", 0.55),
    ("lucros", 0.55),
    ("lucrativo", 0.7),
    ("lucrativa", 0.7),
    ("crescimento", 0.6),
    ("cresce", 0.55),
    ("expande", 0.6),
    ("expansao", 0.6),
    ("recorde", 0.75),
    ("melhora", 0.55),
    ("melhor", 0.5),
    ("melhoria", 0.55),
    ("recuperacao", 0.6),
    ("recupera", 0.55),
    ("reforca", 0.55),
    ("otimista", 0.65),
    ("valoriza", 0.55),
    ("valorizacao", 0.55),
    ("supera", 0.6),
    ("superou", 0.6),
    ("aumenta", 0.45),
    ("aumento", 0.4),
    ("investimento", 0.45),
    ("investe", 0.5),
    ("aprovado", 0.55),
    ("aprovacao", 0.55),
    ("acelera", 0.6),
    ("aceleracao", 0.6),
    ("excedente", 0.6),
    ("boom", 0.8),
    ("otimismo", 0.6),
    ("surge", 0.7),
    ("rally", 0.75),
    ("soars", 0.8),
    ("beats", 0.75),
    ("beat", 0.7),
    ("growth", 0.55),
    ("rate cut", 0.9),
    ("approval", 0.65),
    ("expansion", 0.55),
    ("upgrade", 0.6),
    ("strong", 0.5),
    ("jump", 0.6),
    ("profit", 0.45),
    ("rebound", 0.6),
    ("upbeat", 0.6),
    ("gains", 0.6),
    ("rose", 0.55),
    ("climbs", 0.55),
    ("breakthrough", 0.75),
    ("efficiency", 0.5),
    ("partnership", 0.45),
    ("acquisition", 0.4),
];

const BEARISH_WORDS: &[(&str, f64)] = &[
    ("queda", -0.6),
    ("cai", -0.6),
    ("caem", -0.6),
    ("caiu", -0.55),
    ("tombo", -0.7),
    ("tomba", -0.7),
    ("despenca", -0.8),
    ("desaba", -0.7),
    ("perde", -0.5),
    ("perdas", -0.6),
    ("prejuizo", -0.85),
    ("dificuldade", -0.6),
    ("dificuldades", -0.6),
    ("risco", -0.6),
    ("riscos", -0.6),
    ("risco fiscal", -0.95),
    ("incerteza", -0.65),
    ("crise", -0.9),
    ("deficit", -0.8),
    ("déficit", -0.8),
    ("recessao", -0.95),
    ("inflacao", -0.45),
    ("inflacao acelera", -0.95),
    ("desinflacao", -0.3),
    ("corrida", -0.5),
    ("pressiona", -0.6),
    ("pressionado", -0.6),
    ("travado", -0.7),
    ("travamento", -0.7),
    ("atraso", -0.55),
    ("atrasos", -0.55),
    ("corte de producao", -0.8),
    ("demissao", -0.7),
    ("demissoes", -0.7),
    ("rebaixamento", -0.8),
    ("desaceleracao", -0.75),
    ("estagnacao", -0.8),
    ("contencao", -0.7),
    ("calmar", -0.4),
    ("cauteloso", -0.35),
    ("cautela", -0.35),
    ("plunge", -0.9),
    ("slump", -0.85),
    ("miss", -0.7),
    ("recession", -0.95),
    ("rate hike", -0.9),
    ("default", -0.9),
    ("downgrade", -0.8),
    ("tariff", -0.6),
    ("warns", -0.7),
    ("warning", -0.8),
    ("fears", -0.75),
    ("fear", -0.6),
    ("weak", -0.6),
    ("weakness", -0.65),
    ("slowdown", -0.75),
    ("loss", -0.6),
    ("losses", -0.65),
    ("decline", -0.6),
    ("falls", -0.6),
    ("fall", -0.55),
    ("drops", -0.6),
    ("drops sharply", -0.85),
    ("softer", -0.5),
    ("below", -0.4),
    ("lawsuit", -0.7),
    ("probe", -0.6),
    ("ban", -0.8),
    ("layoffs", -0.75),
    ("sanctions", -0.8),
    ("crackdown", -0.8),
    ("slowed", -0.65),
    ("stale", -0.4),
];

const NEGATORS: &[&str] = &[
    "nao",
    "nunca",
    "sem",
    "jamais",
    "nem",
    "nada",
    "nenhum",
    "nenhuma",
    "falta",
    "deixa de",
    "deixou de",
    "cede",
    "afasta",
    "distancia",
    "cessou de",
    "sem indicacao de",
    "risco de",
    "possibilidade de",
    "not",
    "never",
    "without",
    "hardly",
    "barely",
    "avoids",
    "avoid",
    "fails to",
    "stops",
    "without any",
];

const INTENSIFIERS: &[(&str, f64)] = &[
    ("muito", 1.35),
    ("muito mais", 1.45),
    ("fortemente", 1.4),
    ("significativamente", 1.4),
    ("acentuadamente", 1.4),
    ("brutalmente", 1.5),
    ("record", 1.35),
    ("supera", 1.2),
    ("sharp", 1.4),
    ("sharply", 1.45),
    ("significantly", 1.4),
    ("strongly", 1.35),
    ("massively", 1.45),
    ("hugely", 1.4),
    ("deeply", 1.3),
    ("very", 1.25),
    ("massivo", 1.45),
    ("enorme", 1.35),
    ("expressivo", 1.3),
    ("faturado", 1.3),
    ("drastically", 1.5),
    ("sobe forte", 1.4),
];

const SOFTENERS: &[(&str, f64)] = &[
    ("pode", 0.7),
    ("poderia", 0.6),
    ("deve", 0.75),
    ("deveria", 0.65),
    ("talvez", 0.55),
    ("possivel", 0.65),
    ("planeja", 0.7),
    ("planejar", 0.7),
    ("projeta", 0.75),
    ("projetado", 0.75),
    ("estimado", 0.75),
    ("pode ser", 0.65),
    ("poderá", 0.65),
    ("might", 0.6),
    ("could", 0.7),
    ("may", 0.7),
    ("expected", 0.8),
    ("plans", 0.7),
    ("reportedly", 0.65),
    ("rumor", 0.5),
    ("especula", 0.55),
    ("hipotese", 0.55),
];

#[derive(Debug, Clone)]
struct PreparedEntry {
    phrase: String,
    polarity: f64,
}

static LEXICON: LazyLock<Vec<PreparedEntry>> = LazyLock::new(|| {
    let mut lookup = BTreeMap::new();
    for (phrase, polarity) in BULLISH_PHRASES
        .iter()
        .chain(BEARISH_PHRASES)
        .chain(BULLISH_WORDS)
        .chain(BEARISH_WORDS)
    {
        let normalized = normalize(phrase);
        if !normalized.is_empty() && *polarity != 0.0 {
            lookup.insert(normalized, *polarity);
        }
    }
    let mut entries: Vec<_> = lookup
        .into_iter()
        .map(|(phrase, polarity)| PreparedEntry { phrase, polarity })
        .collect();
    entries.sort_by_key(|entry| std::cmp::Reverse(entry.phrase.len()));
    entries
});

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SentimentResult {
    pub label: SentimentLabel,
    pub score: f64,
    pub confidence: f64,
    pub hits: Vec<String>,
    pub raw_score: f64,
}

impl SentimentResult {
    fn neutral() -> Self {
        Self {
            label: SentimentLabel::Neutral,
            score: 0.0,
            confidence: 0.0,
            hits: Vec::new(),
            raw_score: 0.0,
        }
    }
}

fn modifier_weight(table: &[(&str, f64)], token: &str) -> Option<f64> {
    table
        .iter()
        .find(|(phrase, _)| normalize(phrase) == token)
        .map(|(_, weight)| *weight)
}

fn modifier_for(leading: &str) -> f64 {
    let tokens: Vec<_> = leading
        .split(|character: char| !(character.is_ascii_lowercase() || character.is_ascii_digit()))
        .filter(|token| !token.is_empty())
        .collect();
    let mut multiplier = 1.0;
    for token in tokens.iter().rev().take(4).rev() {
        if NEGATORS.iter().any(|negator| normalize(negator) == *token) {
            multiplier *= -0.85;
        }
        if let Some(weight) = modifier_weight(INTENSIFIERS, token) {
            multiplier *= weight;
        }
        if let Some(weight) = modifier_weight(SOFTENERS, token) {
            multiplier *= weight;
        }
    }
    multiplier
}

fn next_match(text: &str, from: usize) -> Option<(usize, usize, String, f64)> {
    let positions = text[from..]
        .char_indices()
        .map(|(offset, _)| from + offset)
        .chain(std::iter::once(text.len()));
    for start in positions {
        for entry in LEXICON.iter() {
            let end = start + entry.phrase.len();
            if end <= text.len()
                && text[start..].starts_with(&entry.phrase)
                && has_word_boundaries(text, start, end, true)
            {
                return Some((start, end, entry.phrase.clone(), entry.polarity));
            }
        }
    }
    None
}

/// Analyze market direction, returning a bounded score, confidence, and evidence.
#[must_use]
pub fn analyze(text: &str) -> SentimentResult {
    if text.trim().is_empty() {
        return SentimentResult::neutral();
    }
    let normalized = normalize(text);
    let mut total = 0.0;
    let mut weight_total = 0.0;
    let mut hits = Vec::new();
    let mut cursor = 0;

    while cursor < normalized.len() {
        let Some((start, end, phrase, polarity)) = next_match(&normalized, cursor) else {
            break;
        };
        let leading_start = normalized[..start]
            .char_indices()
            .rev()
            .nth(39)
            .map_or(0, |(index, _)| index);
        let multiplier = modifier_for(&normalized[leading_start..start]);
        let contribution = polarity * multiplier;
        total += contribution;
        weight_total += contribution.abs();
        hits.push(phrase);
        cursor = end;
    }

    if hits.is_empty() {
        return SentimentResult::neutral();
    }
    let net = total / (hits.len() as f64 * 0.75).max(1.0);
    let score = round_to(net, 3).clamp(-1.0, 1.0);
    let label = if score > 0.18 {
        SentimentLabel::Bullish
    } else if score < -0.18 {
        SentimentLabel::Bearish
    } else {
        SentimentLabel::Neutral
    };
    let mut confidence = round_to(
        (0.35 + 0.2 * hits.len() as f64 + 0.25 * (weight_total / 1.8).min(1.0)).min(1.0),
        3,
    );
    if label == SentimentLabel::Neutral {
        confidence = round_to(confidence * 0.6, 3);
    }
    SentimentResult {
        label,
        score,
        confidence,
        hits,
        raw_score: round_to(total, 3),
    }
}

#[must_use]
pub fn score_text(text: &str) -> (SentimentLabel, f64) {
    let result = analyze(text);
    (result.label, result.score)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sentiment_detects_financial_direction_and_neutral_text() {
        assert_eq!(
            analyze("Ibovespa sobe com corte de juros do Copom").label,
            SentimentLabel::Bullish
        );
        assert_eq!(
            analyze("Mercado desaba com risco fiscal e alta da Selic").label,
            SentimentLabel::Bearish
        );
        assert_eq!(
            analyze("Empresa publica relatorio anual de governanca").label,
            SentimentLabel::Neutral
        );
        assert_eq!(analyze("  ").confidence, 0.0);
    }

    #[test]
    fn phrases_beat_words_and_negation_flips_polarity() {
        assert!(analyze("Copom sinaliza queda da Selic").score > 0.0);
        assert!(analyze("Bovespa registra queda forte").score < 0.0);
        assert!(analyze("Ibovespa sobe em Nova York").score > 0.0);
        assert!(analyze("Ibovespa nao sobe").score < 0.0);
    }

    #[test]
    fn scores_are_bounded_and_confidence_grows_with_evidence() {
        let strong = analyze(
            "Ibovespa sobe muito com corte de juros, lucro recorde e forte alta \
             com aprovacao do regulador e expansao da demanda",
        );
        assert!(strong.confidence > analyze("Relatorio anual da companhia").confidence);
        assert!((0.0..=1.0).contains(&strong.confidence));
        assert!((-1.0..=1.0).contains(&strong.score));
        assert!(
            !analyze("O banco anuncia novidades")
                .hits
                .contains(&"ban".to_owned())
        );
    }
}
