//! Explainable market-relevance gate for general-news RSS feeds.

use super::text::{find_word_span, normalize, round_to};
use serde::{Deserialize, Serialize};
use std::{collections::BTreeSet, sync::LazyLock};

pub const DEFAULT_RELEVANCE_THRESHOLD: f64 = 0.18;

const STRONG_MARKET_TERMS: &[(&str, f64)] = &[
    ("selic", 2.0),
    ("copom", 2.0),
    ("banco central", 2.0),
    ("bcb", 1.8),
    ("ipca", 2.0),
    ("igp-m", 1.8),
    ("cdi", 1.6),
    ("curva di", 1.8),
    ("di ", 1.2),
    ("pib", 1.6),
    ("ibovespa", 2.2),
    ("bovespa", 2.2),
    ("b3 ", 1.4),
    ("dolar", 1.6),
    ("cambio", 1.5),
    ("real", 0.7),
    ("renda fixa", 1.8),
    ("tesouro nacional", 1.8),
    ("fiscal", 1.6),
    ("orcamento", 1.4),
    ("divida publica", 1.8),
    ("deficit", 1.6),
    ("tributaria", 1.4),
    ("metodo de prioridade", 1.2),
    ("arcabouco", 1.4),
    ("b3 sa", 1.4),
    ("b3sa", 1.6),
    ("c6 bank", 1.6),
    ("btg", 1.0),
    ("itaucasa", 0.8),
    ("federal reserve", 2.0),
    ("fed ", 1.4),
    ("fomc", 2.0),
    ("powell", 1.8),
    ("inflation", 1.6),
    ("cpi", 1.6),
    ("pce", 1.6),
    ("gdp", 1.6),
    ("payroll", 1.6),
    ("treasury", 1.4),
    ("yield", 1.3),
    ("yields", 1.3),
    ("tariff", 1.5),
    ("recession", 1.6),
    ("stimulus", 1.2),
    ("rate cut", 1.8),
    ("rate hike", 1.8),
    ("wall street", 1.6),
    ("nasdaq", 1.6),
    ("s&p 500", 1.8),
    ("dow jones", 1.5),
    ("vix", 1.5),
    ("ecb", 1.6),
    ("boj", 1.4),
    ("pboc", 1.4),
    ("earnings", 1.8),
    ("results", 0.9),
    ("revenue", 1.4),
    ("profit", 1.3),
    ("guidance", 1.5),
    ("dividend", 1.4),
    ("buyback", 1.3),
    ("valuation", 1.4),
    ("ipo", 1.4),
    ("shareholder", 1.2),
    ("quarter", 0.8),
    ("ebitda", 1.4),
    ("capex", 1.4),
    ("merger", 1.4),
    ("acquisition", 1.3),
    ("fundraise", 1.3),
    ("investor", 1.2),
    ("investment", 1.0),
    ("stocks", 1.5),
    ("share", 0.7),
    ("market", 0.9),
    ("markets", 0.9),
    ("equity", 1.4),
    ("exchange", 0.9),
    ("petroleo", 1.6),
    ("brent", 1.6),
    ("oil price", 1.6),
    ("gold", 1.2),
    ("soja", 1.4),
    ("cafe", 1.2),
    ("feijao", 1.2),
    ("milho", 1.2),
    ("carne", 1.0),
    ("energia", 0.9),
    ("minerio", 1.2),
    ("ferro", 0.9),
    ("acucar", 1.2),
    ("foreign exchange", 1.6),
    ("forex", 1.6),
    ("currency", 1.2),
    ("euro", 1.0),
    ("yen", 1.2),
    ("sterling", 1.2),
    ("llm", 2.0),
    ("openai", 2.0),
    ("anthropic", 2.0),
    ("gemini", 1.6),
    ("chatgpt", 1.8),
    ("deepseek", 1.8),
    ("claude", 1.4),
    ("copilot", 1.6),
    ("nvidia", 1.8),
    ("gpu", 1.8),
    ("chip", 1.2),
    ("chips", 1.2),
    ("semiconductor", 1.6),
    ("data center", 1.6),
    ("modelo de linguagem", 1.8),
    ("fintech", 1.2),
    ("energy", 1.3),
    ("steel", 1.4),
    ("aluminio", 1.3),
    ("aluminium", 1.3),
    ("cobre", 1.3),
    ("copper", 1.3),
    ("zinco", 1.2),
    ("nique l", 0.1),
    ("lítio", 1.3),
    ("lithium", 1.3),
    ("minio de ferro", 1.3),
    ("labor market", 1.4),
    ("mercado de trabalho", 1.4),
    ("emprego", 1.2),
    ("desemprego", 1.3),
    ("private equity", 1.5),
    ("equity privado", 1.5),
    ("blackstone", 1.3),
    ("buyout", 1.4),
    ("kkr", 1.2),
    ("fundo de investimento", 1.3),
    ("fundos de investimento", 1.3),
    ("fluxo estrangeiro", 1.5),
    ("investidor estrangeiro", 1.5),
];

const WEAK_MARKET_TERMS: &[(&str, f64)] = &[
    ("economia", 1.0),
    ("economic", 1.0),
    ("economy", 1.0),
    ("mercado", 0.6),
    ("mercado de", 1.0),
    ("bolsa", 1.2),
    ("bolsas", 1.2),
    ("acoes", 1.2),
    ("juros", 1.0),
    ("rate", 0.8),
    ("rates", 0.8),
    ("banco", 0.9),
    ("bank", 0.9),
    ("banking", 1.0),
    ("credito", 0.9),
    ("credit", 0.8),
    ("debt", 1.0),
    ("debt ", 1.0),
    ("investimento", 0.9),
    ("investment", 0.9),
    ("business", 0.8),
    ("company", 0.7),
    ("companies", 0.8),
    ("sector", 0.8),
    ("setor", 0.8),
    ("consumers", 0.8),
    ("consumo", 0.9),
    ("production", 0.7),
    ("industria", 0.8),
    ("industry", 0.8),
    ("industry ", 0.8),
    ("technology", 0.9),
    ("tech", 0.8),
    ("oil", 0.9),
    ("commodity", 1.2),
    ("commodities", 1.2),
    ("currency", 0.9),
    ("trade", 0.8),
    ("trading", 0.9),
    ("exchange rate", 1.2),
    ("artificial intelligence", 0.9),
    ("inteligencia artificial", 0.9),
    ("machine learning", 0.9),
    ("modelo de linguagem", 0.9),
    ("software", 0.5),
    ("premium", 0.5),
    ("plataforma", 0.5),
    ("cloud", 0.7),
    ("saas", 0.7),
    ("startup", 0.8),
    ("market share", 0.9),
    ("crypto", 1.2),
    ("bitcoin", 1.2),
    ("ethereum", 1.2),
    ("finance", 1.2),
    ("guerra", 0.9),
    ("war", 0.9),
    ("conflito", 0.9),
    ("conflict", 0.9),
    ("sancoes", 1.1),
    ("sanctions", 1.1),
    ("geopolitica", 0.9),
    ("houthi", 1.0),
    ("saudi", 1.0),
    ("arabia saudita", 1.0),
    ("russia", 0.9),
    ("ucrania", 0.9),
    ("petrobr", 0.9),
    ("crude", 1.0),
    ("opec", 1.2),
    ("financial", 1.2),
    ("mercado financeiro", 1.4),
    ("wall street", 1.4),
    ("stocks", 1.3),
    ("shareholders", 1.2),
    ("holdings", 0.9),
    ("fund", 0.7),
];

const NEGATIVE_TERMS: &[&str] = &[
    "receita de bolo",
    "novela das nove",
    "celebridade",
    "famoso",
    "esporte",
    "futebol",
    "campeonato",
    "sismo",
    "terremoto",
    "policial",
    "delegacia",
    "traficante",
    "videogame",
];

const CONSUMER_PATTERNS: &[&str] = &[
    "qual o melhor",
    "qual a melhor",
    "quais os melhores",
    "quais sao os melhores",
    "confira",
    "vale a pena",
    "passo a passo",
    "guia de",
    "guia completo",
    "como agendar",
    "como transformar",
    "como configurar",
    "como fazer",
    "como instalar",
    "significa a sigla",
    "o que significam",
    "top 5",
    "top 10",
    "nos testamos",
    "testamos",
    "onde comprar",
    "promo",
    "desconto",
    "cupom",
    "cupons",
    "entrega",
    "frete",
    "comparativo",
    "ranking",
    "tutorial",
    "saiba como",
    "entenda",
    "explicamos",
    "o que e",
    "como funciona",
    "dicas para",
    "dicas de",
    "qual a diferenca",
    "diferenca entre",
    "how to",
    "step by step",
    "step-by-step",
    "buying guide",
    "worth it",
    "we tested",
    "explained",
    "what is",
    "what are",
    "signs of",
    "meaning of",
    "roundup",
    "deals of the",
    "coupon",
    "shipping",
    "compare the",
    "compared to the",
    "quanto custa",
    "quanto custa o",
    "veja o que muda",
    "o que muda para",
    "confira como fica",
    "saiba como fica",
    "vale a pena comprar",
    "comprar online",
    "onde encontrar",
];

const ENTERTAINMENT_PATTERNS: &[&str] = &[
    "serie",
    "filme",
    "filmes",
    "cinema",
    "marvel",
    "mcu",
    "documentario",
    "podcast",
    "reality show",
    "trailer",
    "episodio",
    "temporada",
    "personagem",
    "heroi",
    "vilao",
    "netflix serie",
    "hbo",
    "disney",
    "animes",
    "anime",
    "videogame",
    "gameplay",
    "gta",
];

#[derive(Debug, Clone)]
struct CompiledTerm {
    term: String,
    weight: f64,
}

fn compile_weighted(terms: &[(&str, f64)]) -> Vec<CompiledTerm> {
    let mut compiled: Vec<_> = terms
        .iter()
        .filter_map(|(term, weight)| {
            let term = normalize(term);
            (term.chars().count() >= 2).then_some(CompiledTerm {
                term,
                weight: *weight,
            })
        })
        .collect();
    compiled.sort_by_key(|entry| std::cmp::Reverse(entry.term.len()));
    compiled
}

fn compile_patterns(terms: &[&str]) -> Vec<String> {
    terms
        .iter()
        .map(|term| normalize(term))
        .filter(|term| term.chars().count() >= 4)
        .collect()
}

static STRONG: LazyLock<Vec<CompiledTerm>> =
    LazyLock::new(|| compile_weighted(STRONG_MARKET_TERMS));
static WEAK: LazyLock<Vec<CompiledTerm>> = LazyLock::new(|| compile_weighted(WEAK_MARKET_TERMS));
static CONSUMER: LazyLock<Vec<String>> = LazyLock::new(|| compile_patterns(CONSUMER_PATTERNS));
static ENTERTAINMENT: LazyLock<Vec<String>> =
    LazyLock::new(|| compile_patterns(ENTERTAINMENT_PATTERNS));

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RelevanceVerdict {
    pub score: f64,
    pub on_topic: bool,
    pub hits: Vec<String>,
    pub reason: String,
}

impl RelevanceVerdict {
    fn rejected(score: f64, hits: Vec<String>, reason: String) -> Self {
        Self {
            score: round_to(score, 3),
            on_topic: false,
            hits,
            reason,
        }
    }
}

fn collect_terms(
    compiled: &[CompiledTerm],
    blob: &str,
    consumed: &mut Vec<(usize, usize)>,
) -> Vec<(String, f64)> {
    let mut found = Vec::new();
    let mut seen = BTreeSet::new();
    for entry in compiled {
        if seen.contains(&entry.term) {
            continue;
        }
        let mut from = 0;
        while let Some((start, end)) = find_word_span(blob, &entry.term, from, false) {
            from = end;
            if consumed
                .iter()
                .any(|(used_start, used_end)| start >= *used_start && end <= *used_end)
            {
                continue;
            }
            consumed.push((start, end));
            seen.insert(entry.term.clone());
            found.push((entry.term.clone(), entry.weight));
            break;
        }
    }
    let terms: Vec<String> = found.iter().map(|(term, _)| term.clone()).collect();
    found
        .into_iter()
        .filter(|(term, _)| {
            !terms
                .iter()
                .any(|other| other != term && other.starts_with(term))
        })
        .collect()
}

fn contains_uppercase_ai(text: &str) -> bool {
    text.match_indices("AI").any(|(start, _)| {
        let end = start + 2;
        let before = text[..start].chars().next_back();
        let after = text[end..].chars().next();
        !before.is_some_and(|character| character.is_ascii_alphabetic())
            && !after.is_some_and(|character| character.is_ascii_alphabetic())
    })
}

/// Assess relevance with the product default threshold of `0.18`.
#[must_use]
pub fn market_relevance(title: &str, summary: &str) -> RelevanceVerdict {
    market_relevance_with_threshold(title, summary, DEFAULT_RELEVANCE_THRESHOLD)
}

/// Score a story in `[0, 1]`, retaining matched terms and a Portuguese reason.
#[must_use]
pub fn market_relevance_with_threshold(
    title: &str,
    summary: &str,
    threshold: f64,
) -> RelevanceVerdict {
    let raw_blob = format!("{title} {summary}");
    let blob = normalize(&raw_blob);

    for term in NEGATIVE_TERMS {
        let normalized = normalize(term);
        if find_word_span(&blob, &normalized, 0, false).is_some() {
            return RelevanceVerdict {
                score: 0.0,
                on_topic: false,
                hits: vec![(*term).to_owned()],
                reason: format!("termo fora do escopo: {term}"),
            };
        }
    }

    let mut consumed = Vec::new();
    let mut strong_pairs = Vec::new();
    if contains_uppercase_ai(&raw_blob) {
        strong_pairs.push(("ai".to_owned(), 1.2));
    }
    strong_pairs.extend(collect_terms(&STRONG, &blob, &mut consumed));
    let weak_pairs = collect_terms(&WEAK, &blob, &mut consumed);

    let strong: Vec<_> = strong_pairs.iter().map(|(term, _)| term.clone()).collect();
    let weak: Vec<_> = weak_pairs.iter().map(|(term, _)| term.clone()).collect();
    let strong_weight: f64 = strong_pairs.iter().map(|(_, weight)| weight).sum();
    let weak_weight: f64 = weak_pairs.iter().map(|(_, weight)| weight).sum();
    let score = ((strong_weight + 0.6 * weak_weight) / 5.0).min(1.0);
    let hits: Vec<_> = strong.iter().chain(&weak).take(6).cloned().collect();

    let reason = if strong_weight >= 2.0 {
        format!(
            "ancora de mercado: {}",
            strong
                .iter()
                .take(3)
                .cloned()
                .collect::<Vec<_>>()
                .join(", ")
        )
    } else if weak_weight >= 1.5 {
        format!(
            "sinais de mercado: {}",
            weak.iter().take(3).cloned().collect::<Vec<_>>().join(", ")
        )
    } else {
        "poucos sinais de mercado".to_owned()
    };

    if strong_weight < 1.5 {
        for term in CONSUMER.iter() {
            if find_word_span(&blob, term, 0, false).is_some() {
                return RelevanceVerdict::rejected(
                    score,
                    hits,
                    format!("conteudo de consumo ({term}) sem ancora de mercado"),
                );
            }
        }
        for term in ENTERTAINMENT.iter() {
            if find_word_span(&blob, term, 0, false).is_some() {
                return RelevanceVerdict::rejected(
                    score,
                    hits,
                    format!("conteudo de entretenimento ({term}) sem ancora de mercado"),
                );
            }
        }
    }

    RelevanceVerdict {
        score: round_to(score, 3),
        on_topic: score >= threshold,
        hits,
        reason,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn market_story_is_on_topic_and_word_boundaries_prevent_false_anchors() {
        let verdict = market_relevance("Copom mantém a Selic e avalia juros", "");
        assert!(verdict.on_topic);
        assert!(verdict.score >= 0.4);
        assert!(verdict.reason.contains("ancora de mercado"));

        let false_anchor = market_relevance("Os conjuros de um novo romance", "");
        assert!(!false_anchor.on_topic);
        assert_eq!(false_anchor.score, 0.0);
    }

    #[test]
    fn negative_consumer_and_entertainment_stories_are_rejected() {
        let celebrity = market_relevance("Celebridade movimenta o mercado financeiro", "");
        assert!(!celebrity.on_topic);
        assert_eq!(celebrity.score, 0.0);

        let consumer = market_relevance(
            "Qual o melhor primeiro carro para comprar? Confira opcoes",
            "Preco, manutencao e consumo.",
        );
        assert!(!consumer.on_topic);
        assert!(consumer.reason.contains("conteudo de consumo"));

        let entertainment = market_relevance("Novo episodio da serie da Marvel no MCU", "");
        assert!(!entertainment.on_topic);
        assert!(entertainment.reason.contains("entretenimento"));
    }

    #[test]
    fn strong_market_anchor_overrides_a_consumer_pattern() {
        let verdict = market_relevance(
            "Qual o melhor banco para investir? Confira a comparacao",
            "Banco do Brasil e Itau disputam mercado com a Selic em alta.",
        );
        assert!(verdict.on_topic);
        assert!(verdict.score > 0.18);
    }

    #[test]
    fn repeated_and_prefix_terms_count_once_and_threshold_is_configurable() {
        let plural = market_relevance("A nova CPU AMD traz chips de sobra", "");
        let singular = market_relevance("A nova CPU AMD traz chip de sobra", "");
        assert_eq!(plural.score, singular.score);

        let weak =
            market_relevance_with_threshold("Empresa de tecnologia anuncia software", "", 0.01);
        assert!(weak.on_topic);
        let strict =
            market_relevance_with_threshold("Empresa de tecnologia anuncia software", "", 0.9);
        assert!(!strict.on_topic);
    }
}
