//! Editorial theme taxonomy, classification, and aggregate briefing summaries.

use super::{
    models::{EnrichedArticle, SentimentLabel, TopicCode},
    text::{find_word_span, normalize, round_to},
};
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, sync::LazyLock};

#[derive(Debug, Clone, Copy)]
pub struct Theme {
    pub key: &'static str,
    pub label: &'static str,
    pub short: &'static str,
    pub accent: &'static str,
    pub importance: f64,
    pub keywords: &'static [&'static str],
}

pub const THEMES: &[Theme] = &[
    Theme {
        key: "monetary",
        label: "Política Monetária & Juros",
        short: "Monetária",
        accent: "#f0b429",
        importance: 1.45,
        keywords: &[
            "selic",
            "copom",
            "bcb",
            "banco central",
            "juros",
            "juro",
            "rate",
            "rates",
            "fed",
            "fomc",
            "powell",
            "inflation",
            "inflação",
            "pce",
            "cpi",
            "yield",
            "yields",
            "treasury",
            "treasuries",
            "cut",
            "cuts",
            "hike",
            "hikes",
            "dot plot",
            "monetary",
            "policy",
            "aperto",
            "easing",
            "tightening",
            "cdi",
            "di",
            "curva di",
            "di futuro",
            "forward",
            "ipca",
            "igp-m",
            "inflacionário",
            "desinflação",
            "reflation",
            "pce",
            "payroll",
            "payrolls",
            "desemprego",
            "unemployment",
            "price index",
            "core",
        ],
    },
    Theme {
        key: "fiscal",
        label: "Fiscal & Dívida Pública",
        short: "Fiscal",
        accent: "#e05263",
        importance: 1.35,
        keywords: &[
            "orcamento",
            "orçamento",
            "budget",
            "divida",
            "dívida",
            "debt",
            "deficit",
            "déficit",
            "primario",
            "primário",
            "superavit",
            "superávit",
            "arcabouco",
            "contingencia",
            "contingência",
            "orçamentária",
            "orçamento",
            "tcu",
            "stf",
            "haddad",
            "gasto",
            "spending",
            "tax",
            "imposto",
            "tributaria",
            "tributário",
            "credito",
            "crédito",
            "issuance",
            "emissao",
            "emissão",
            "tesouro",
            "treasury",
            "juro alto",
            "risk premium",
            "risco-pais",
            "risco brasil",
            "insolvencia",
            "renegociação",
            "corte de despesas",
            "austeridade",
        ],
    },
    Theme {
        key: "equities",
        label: "Bolsas & Resultados",
        short: "Bolsas",
        accent: "#2e9e6b",
        importance: 1.30,
        keywords: &[
            "ibovespa",
            "bovespa",
            "b3",
            "ações",
            "ações",
            "bolsa",
            "bolsas",
            "earnings",
            "resultado",
            "resultados",
            "balanco",
            "balanço",
            "lucro",
            "lucros",
            "prejuizo",
            "dividend",
            "dividendos",
            "jcp",
            "guidance",
            "projeccao",
            "projeção",
            "s&p",
            "nasdaq",
            "dow",
            "wall street",
            "small caps",
            "ipo",
            "offering",
            "follow-on",
            "valuation",
            "multiple",
            "p/l",
            "ebitda",
            "receita",
            "revenue",
            "margem",
            "margin",
            "buyback",
            "split",
            "capital raise",
            "rebalanceamento",
            "fluxo estrangeiro",
            "investidor estrangeiro",
        ],
    },
    Theme {
        key: "fx_rates",
        label: "Câmbio & Taxas Globais",
        short: "Câmbio",
        accent: "#3d8bfd",
        importance: 1.30,
        keywords: &[
            "cambio",
            "câmbio",
            "dolar",
            "dólar",
            "real",
            "euro",
            "iene",
            "yen",
            "forex",
            "dxy",
            "euro/dolar",
            "usd/brl",
            "pTAX",
            "ptax",
            "exchange rate",
            "currency",
            "apreciação",
            "apreciação",
            "depreciação",
            "depreciação",
            "hedge",
            "swap de dolar",
            "bRL",
            "spot",
            "forward",
            "basis",
            "juros globais",
            "global rates",
        ],
    },
    Theme {
        key: "ai_infra",
        label: "Infraestrutura de IA",
        short: "IA Infra",
        accent: "#8b5cf6",
        importance: 1.25,
        keywords: &[
            "gpu",
            "gpus",
            "nvidia",
            "amd",
            "tsmc",
            "asml",
            "chip",
            "chips",
            "semiconductor",
            "semicondutor",
            "semicondutores",
            "datacenter",
            "data center",
            "hbm",
            "asic",
            "accelerator",
            "supercomputador",
            "capex",
            "cluster",
            "clusters",
            "inferencia",
            "inferência",
            "treinamento",
            "training run",
            "cloud",
            "aws",
            "azure",
            "google cloud",
            "nvidia",
            "blackwell",
            "hopper",
            "foundry",
            "energia para data center",
            "power demand",
            "grid",
            "eletrica",
            "eletrobras",
            "nucleo",
            "nuclear",
            "supply chain",
            "export control",
            "controle de exportacao",
            "tarifa de chip",
        ],
    },
    Theme {
        key: "ai_models",
        label: "Modelos & Aplicações de IA",
        short: "IA Modelos",
        accent: "#a855f7",
        importance: 1.20,
        keywords: &[
            "llm",
            "large language model",
            "modelo de linguagem",
            "openai",
            "anthropic",
            "claude",
            "gpt",
            "chatgpt",
            "gemini",
            "deepseek",
            "mistral",
            "llama",
            "xai",
            "grok",
            "copilot",
            "agente",
            "agentes",
            "agentic",
            "agent",
            "multimodal",
            "fine-tuning",
            "rag",
            "benchmark",
            "open-weight",
            "open weights",
            "inference-time",
            "reasoning",
            "chatbot",
            "assistant",
            "copilotos",
            "sora",
            "midjourney",
            "stable diffusion",
            "embedding",
            "fine tuning",
            "agi",
            "superinteligencia",
            "prompts",
            "aplicacao de ia",
            "ai adoption",
            "adoção de ia",
        ],
    },
    Theme {
        key: "regulation",
        label: "Regulação & Política Tech",
        short: "Regulação",
        accent: "#0ea5e9",
        importance: 1.10,
        keywords: &[
            "lei",
            "leis",
            "regulacao",
            "regulação",
            "regulator",
            "anpd",
            "lgpd",
            "ai act",
            "sb ia",
            "sbia",
            "politica de ia",
            "ai policy",
            "sanctions",
            "sancoes",
            "antitrust",
            "competition authority",
            "cADE",
            " Cade",
            "regulators",
            "compliance",
            "privacidade",
            "copyright",
            "direito autoral",
            "deepfake",
            "votacao",
            "votação",
            "aprovacao de lei",
            "veto",
            "plenario",
            "plenário",
            "camara",
            "senado",
            "congresso",
            "tribunal",
            "stf",
            "direito regulatorio",
        ],
    },
    Theme {
        key: "commodities",
        label: "Energia & Commodities",
        short: "Commodities",
        accent: "#f97316",
        importance: 1.15,
        keywords: &[
            "petroleo",
            "petróleo",
            "oleo",
            "óleo",
            "brent",
            "wti",
            "opep",
            "opec",
            "gas natural",
            "gnl",
            "refino",
            "refinaria",
            "combustivel",
            "combustível",
            "gasolina",
            "diesel",
            "ouro",
            "gold",
            "prata",
            "silver",
            "ferro",
            "minério",
            "soja",
            "milho",
            "cafe",
            "café",
            "carne",
            "acucar",
            "açúcar",
            "etanol",
            "energia",
            "energy",
            "solar",
            "eolica",
            "eólica",
            "hidreletrica",
            "hidrelétrica",
            "renovavel",
            "renovável",
            "transicao energetica",
            "transição energética",
        ],
    },
    Theme {
        key: "tech",
        label: "Tecnologia & Plataformas",
        short: "Tecnologia",
        accent: "#64748b",
        importance: 1.05,
        keywords: &[
            "big tech",
            "apple",
            "google",
            "microsoft",
            "amazon",
            "meta",
            "tiktok",
            "uber",
            "shopify",
            "saas",
            "startup",
            "startup",
            "unicornio",
            "unicórnio",
            "venture capital",
            "vc",
            "levy",
            "layoff",
            "demissao",
            "demissão",
            "acquisition",
            "aquisicao",
            "aquisição",
            "merger",
            "fusão",
            "ipo",
            "aplicativo",
            "app",
            "smartphone",
            "smartphone",
            "internet",
            "banda larga",
            "5g",
            "cloud saas",
            "plataforma",
            "software",
            "hardware",
            "celular",
            "aplicacao",
            "aplicativo de ia",
            "assistente virtual",
        ],
    },
    Theme {
        key: "global_macro",
        label: "Crescimento Global & Geopolítica",
        short: "Global",
        accent: "#94a3b8",
        importance: 1.10,
        keywords: &[
            "pib global",
            "global growth",
            "recessão global",
            "geopolitica",
            "geopolítica",
            "guerra",
            "war",
            "conflito",
            "conflict",
            "sancoes",
            "china",
            "chines",
            "europa",
            "europe",
            "japao",
            "japão",
            "india",
            "ind ia",
            "tarifas",
            "trade war",
            "guerra comercial",
            "oecd",
            "imf",
            "fmi",
            "omc",
            "wto",
            "om",
            "brics",
            "global supply chain",
            "cadeia global",
            "ceasefire",
            "cessar-fogo",
            "eleicoes",
            "eleições",
        ],
    },
];

#[derive(Debug, Clone)]
struct ThemeMatcher {
    keyword: &'static str,
    normalized: String,
    theme_index: usize,
}

static MATCHERS: LazyLock<Vec<ThemeMatcher>> = LazyLock::new(|| {
    let mut matchers = Vec::new();
    for (theme_index, theme) in THEMES.iter().enumerate() {
        for keyword in theme.keywords {
            let normalized = normalize(keyword);
            if normalized.chars().count() >= 3 {
                matchers.push(ThemeMatcher {
                    keyword,
                    normalized,
                    theme_index,
                });
            }
        }
    }
    matchers.sort_by_key(|matcher| std::cmp::Reverse(matcher.keyword.len()));
    matchers
});

#[must_use]
pub fn theme_for_key(key: &str) -> &'static Theme {
    THEMES
        .iter()
        .find(|theme| theme.key == key)
        .unwrap_or(&THEMES[2])
}

#[must_use]
pub fn classify_theme(title: &str, summary: &str, topic: TopicCode) -> &'static Theme {
    let blob = normalize(&format!("{title} {summary}"));
    if blob.is_empty() {
        return if topic == TopicCode::Ai {
            &THEMES[9]
        } else {
            &THEMES[2]
        };
    }

    let mut scores: BTreeMap<&'static str, f64> = BTreeMap::new();
    let mut insertion_order = Vec::new();
    for matcher in MATCHERS.iter() {
        if find_word_span(&blob, &matcher.normalized, 0, false).is_none() {
            continue;
        }
        let theme = &THEMES[matcher.theme_index];
        if !scores.contains_key(theme.key) {
            insertion_order.push(theme.key);
        }
        *scores.entry(theme.key).or_default() +=
            1.0 + 0.25 * matcher.keyword.split_whitespace().count() as f64;
    }
    if scores.is_empty() {
        return if topic == TopicCode::Ai {
            &THEMES[5]
        } else {
            &THEMES[2]
        };
    }

    let mut best: Option<(&Theme, f64, f64)> = None;
    for key in insertion_order {
        let theme = theme_for_key(key);
        let score = scores.get(key).copied().unwrap_or(0.0);
        let weighted = score * theme.importance;
        if best.is_none_or(|(_, best_weighted, best_score)| {
            weighted > best_weighted || (weighted == best_weighted && score > best_score)
        }) {
            best = Some((theme, weighted, score));
        }
    }
    best.map_or(&THEMES[2], |(theme, _, _)| theme)
}

#[must_use]
pub fn theme_breakdown(articles: &[EnrichedArticle]) -> BTreeMap<String, usize> {
    let mut counts = BTreeMap::new();
    for article in articles {
        let key = if article.theme.is_empty() {
            "equities"
        } else {
            &article.theme
        };
        *counts.entry(key.to_owned()).or_default() += 1;
    }
    counts
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ThemeSummary {
    pub theme: String,
    pub label: String,
    pub short: String,
    pub accent: String,
    pub count: i64,
    pub pulse: f64,
    pub bullish: i64,
    pub bearish: i64,
    pub neutral: i64,
    pub top_entities: Vec<String>,
}

struct ThemeBucket {
    summary: ThemeSummary,
    entities: BTreeMap<String, i64>,
}

impl ThemeBucket {
    fn new(theme: &Theme) -> Self {
        Self {
            summary: ThemeSummary {
                theme: theme.key.to_owned(),
                label: theme.label.to_owned(),
                short: theme.short.to_owned(),
                accent: theme.accent.to_owned(),
                count: 0,
                pulse: 0.0,
                bullish: 0,
                bearish: 0,
                neutral: 0,
                top_entities: Vec::new(),
            },
            entities: BTreeMap::new(),
        }
    }
}

/// Per-theme aggregates used by `/news/themes` and `/news/briefing`.
#[must_use]
pub fn summarize_themes(articles: &[EnrichedArticle]) -> Vec<ThemeSummary> {
    let mut buckets: Vec<ThemeBucket> = Vec::new();
    for article in articles {
        let theme = theme_for_key(&article.theme);
        let index = buckets
            .iter()
            .position(|bucket| bucket.summary.theme == theme.key)
            .unwrap_or_else(|| {
                buckets.push(ThemeBucket::new(theme));
                buckets.len() - 1
            });
        let bucket = &mut buckets[index];
        bucket.summary.count += 1;
        bucket.summary.pulse += article.pulse_score;
        match article.sentiment {
            SentimentLabel::Bullish => bucket.summary.bullish += 1,
            SentimentLabel::Bearish => bucket.summary.bearish += 1,
            SentimentLabel::Neutral => bucket.summary.neutral += 1,
        }
        for symbol in &article.entities {
            *bucket.entities.entry(symbol.clone()).or_default() += 1;
        }
    }

    for bucket in &mut buckets {
        bucket.summary.pulse =
            round_to(bucket.summary.pulse / bucket.summary.count.max(1) as f64, 1);
        let mut entities: Vec<_> = bucket.entities.iter().collect();
        entities.sort_by(|(left_symbol, left_count), (right_symbol, right_count)| {
            right_count
                .cmp(left_count)
                .then_with(|| left_symbol.cmp(right_symbol))
        });
        bucket.summary.top_entities = entities
            .into_iter()
            .take(6)
            .map(|(symbol, _)| symbol.clone())
            .collect();
    }
    let mut summaries: Vec<_> = buckets.into_iter().map(|bucket| bucket.summary).collect();
    summaries.sort_by(|left, right| {
        right
            .count
            .cmp(&left.count)
            .then_with(|| right.pulse.total_cmp(&left.pulse))
    });
    summaries
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classification_uses_content_and_topic_fallbacks() {
        assert_eq!(
            classify_theme(
                "Copom mantem a Selic e avalia o IPCA",
                "",
                TopicCode::EconomicsAndFinance
            )
            .key,
            "monetary"
        );
        assert_eq!(
            classify_theme(
                "Tesouro Nacional amplia risco fiscal",
                "",
                TopicCode::EconomicsAndFinance
            )
            .key,
            "fiscal"
        );
        assert_eq!(
            classify_theme("Sem pistas", "", TopicCode::Ai).key,
            "ai_models"
        );
        assert_eq!(classify_theme("", "", TopicCode::Ai).key, "global_macro");
        assert_eq!(theme_for_key("missing").key, "equities");
    }

    #[test]
    fn summaries_keep_api_field_names_counts_sentiment_and_top_entities() {
        let articles = vec![
            EnrichedArticle {
                theme: "monetary".to_owned(),
                pulse_score: 80.0,
                sentiment: SentimentLabel::Bullish,
                entities: vec!["SELIC".to_owned(), "IPCA".to_owned()],
                ..EnrichedArticle::default()
            },
            EnrichedArticle {
                theme: "monetary".to_owned(),
                pulse_score: 60.0,
                sentiment: SentimentLabel::Bearish,
                entities: vec!["SELIC".to_owned()],
                ..EnrichedArticle::default()
            },
        ];
        let summaries = summarize_themes(&articles);
        assert_eq!(summaries.len(), 1);
        let summary = &summaries[0];
        assert_eq!(summary.count, 2);
        assert_eq!(summary.pulse, 70.0);
        assert_eq!(summary.bullish, 1);
        assert_eq!(summary.bearish, 1);
        assert_eq!(summary.top_entities, vec!["SELIC", "IPCA"]);
        let json = serde_json::to_value(summary).expect("summary serialization");
        assert!(json.get("label").is_some());
        assert!(json.get("entities").is_none());
    }
}
