//! Plan-driven Morning Call and Closing Bell generation.
//!
//! Story selection, style-rule injection, LLM composition, validation, and the
//! deterministic offline renderer mirror the Python editorial engine. Market
//! numbers are always inserted locally, never delegated to the provider.

use super::{
    llm::{GenerateOptions, LlmClient, PromptBudget, budget_prompt},
    renderers::{
        board_for_prompt, bullets, dominant_theme, render_agenda, render_market_block,
        render_precified, render_radar, render_scenario, render_takeaway,
    },
};
use crate::{
    config::Settings,
    db::{DbError, repo},
    domain::{
        entities::{UNIVERSE, detect_entities},
        models::{EditorialPost, EditorialPostDraft, EnrichedArticle, RegionCode, TopicCode},
        text::{normalize, take_chars},
        themes::theme_for_key,
    },
    market::{MarketMood, Quote, market_mood},
};
use chrono::{DateTime, Utc};
use chrono_tz::America::Sao_Paulo;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sqlx::SqlitePool;
use std::{collections::BTreeSet, fmt, str::FromStr};

const BASE_EDITORIAL_STYLE: &str = r#"Voce e o Estrategista-Chefe de Mercado escrevendo uma coluna autoral de alta conviccao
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
  tickers que nao estejam no material fornecido.
- Termine com uma recomendação de posição e o principal risco a monitorar.
- Sem cliches de mercado. Sem "vibrando". Sem "o mercado esta nervoso"."#;

const STYLE_EN: &str = "Rules and numbers from the PLACAR DE MERCADO block are ground truth. If you need a number that is not provided, describe the direction instead.";
const MACRO_THEMES: &[&str] = &[
    "monetary",
    "fiscal",
    "equities",
    "fx_rates",
    "commodities",
    "global_macro",
];
const BASE_ALLOWED_SYMBOLS: &[&str] = &[
    "IBOV",
    "IBOV11",
    "SELIC",
    "IPCA",
    "CDI",
    "DI",
    "PIB",
    "DXY",
    "VIX",
    "USD/BRL",
    "EUR/USD",
    "USD/JPY",
    "FED",
    "FOMC",
    "GDP",
    "CPI",
    "PCE",
    "PAYROLLS",
    "PMIs",
    "TARIFF",
    "GOLD",
    "OIL",
    "SOYBEAN",
    "COFFEE",
    "BTC",
    "ETH",
    "S&P 500",
    "NASDAQ",
    "DOW JONES",
    "NIKKEI",
    "STOXX 50",
    "US 10Y",
    "US 2Y",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum EditionType {
    #[serde(rename = "Morning Call")]
    MorningCall,
    #[serde(rename = "Closing Bell")]
    ClosingBell,
}

impl EditionType {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::MorningCall => "Morning Call",
            Self::ClosingBell => "Closing Bell",
        }
    }
}

impl fmt::Display for EditionType {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.as_str())
    }
}

impl FromStr for EditionType {
    type Err = String;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value {
            "Morning Call" => Ok(Self::MorningCall),
            "Closing Bell" => Ok(Self::ClosingBell),
            _ => Err(format!("unknown edition type {value:?}")),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SectionKind {
    Narrative,
    Bullets,
    Auto,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SectionSpec {
    pub key: &'static str,
    pub title: &'static str,
    pub kind: SectionKind,
}

pub const MORNING_SECTIONS: &[SectionSpec] = &[
    SectionSpec {
        key: "radar",
        title: "O Radar do Dia",
        kind: SectionKind::Narrative,
    },
    SectionSpec {
        key: "placar",
        title: "Placar do Mercado",
        kind: SectionKind::Auto,
    },
    SectionSpec {
        key: "brasil",
        title: "Brasil em Foco",
        kind: SectionKind::Bullets,
    },
    SectionSpec {
        key: "global",
        title: "EUA & Global",
        kind: SectionKind::Bullets,
    },
    SectionSpec {
        key: "ia",
        title: "Fronteira de Inteligência Artificial",
        kind: SectionKind::Bullets,
    },
    SectionSpec {
        key: "cenario",
        title: "Cenário Base vs. Cenário de Risco",
        kind: SectionKind::Narrative,
    },
    SectionSpec {
        key: "agenda",
        title: "Agenda do Dia",
        kind: SectionKind::Bullets,
    },
    SectionSpec {
        key: "takeaway",
        title: "Takeaway Estratégico",
        kind: SectionKind::Narrative,
    },
];

pub const CLOSING_SECTIONS: &[SectionSpec] = &[
    SectionSpec {
        key: "radar",
        title: "O Radar do Dia",
        kind: SectionKind::Narrative,
    },
    SectionSpec {
        key: "placar",
        title: "Placar do Dia",
        kind: SectionKind::Auto,
    },
    SectionSpec {
        key: "brasil",
        title: "Brasil em Foco",
        kind: SectionKind::Bullets,
    },
    SectionSpec {
        key: "global",
        title: "EUA & Global",
        kind: SectionKind::Bullets,
    },
    SectionSpec {
        key: "ia",
        title: "Fronteira de Inteligência Artificial",
        kind: SectionKind::Bullets,
    },
    SectionSpec {
        key: "precificado",
        title: "O que o Mercado Precificou",
        kind: SectionKind::Narrative,
    },
    SectionSpec {
        key: "amanha",
        title: "Amanhã no Radar",
        kind: SectionKind::Bullets,
    },
    SectionSpec {
        key: "takeaway",
        title: "Takeaway Estratégico",
        kind: SectionKind::Narrative,
    },
];

impl EditionType {
    #[must_use]
    pub const fn sections(self) -> &'static [SectionSpec] {
        match self {
            Self::MorningCall => MORNING_SECTIONS,
            Self::ClosingBell => CLOSING_SECTIONS,
        }
    }
}

#[derive(Debug)]
pub struct EditorialPlan<'a> {
    pub edition_type: EditionType,
    pub date_str: String,
    pub brazil: Vec<&'a EnrichedArticle>,
    pub global_stories: Vec<&'a EnrichedArticle>,
    pub ai: Vec<&'a EnrichedArticle>,
    pub quotes: &'a [Quote],
    pub feedback_rules: Vec<String>,
    pub mood: Option<MarketMood>,
}

impl EditorialPlan<'_> {
    #[must_use]
    pub fn all_articles(&self) -> Vec<&EnrichedArticle> {
        self.brazil
            .iter()
            .chain(&self.global_stories)
            .chain(&self.ai)
            .copied()
            .collect()
    }

    #[must_use]
    pub fn allowed_symbols(&self) -> BTreeSet<String> {
        let mut symbols = BTreeSet::new();
        for article in self.all_articles() {
            symbols.extend(article.entities.iter().cloned());
            symbols.extend(
                detect_entities(&format!("{} {}", article.title, article.summary_raw), 8)
                    .into_iter()
                    .map(|entity| entity.symbol.to_owned()),
            );
        }
        symbols.extend(self.quotes.iter().map(|quote| quote.symbol.clone()));
        symbols.extend(
            BASE_ALLOWED_SYMBOLS
                .iter()
                .map(|symbol| (*symbol).to_owned()),
        );
        symbols
    }

    #[must_use]
    pub fn market_snapshot(&self) -> Value {
        self.mood.as_ref().map_or_else(
            || json!({}),
            |mood| serde_json::to_value(mood).unwrap_or_else(|_| json!({})),
        )
    }
}

fn is_brazil_macro(article: &EnrichedArticle) -> bool {
    article.region == RegionCode::Br && MACRO_THEMES.contains(&article.theme.as_str())
}

fn is_global_macro(article: &EnrichedArticle) -> bool {
    matches!(article.region, RegionCode::Us | RegionCode::Global)
        && MACRO_THEMES.contains(&article.theme.as_str())
}

fn is_ai(article: &EnrichedArticle) -> bool {
    article.topic == TopicCode::Ai || matches!(article.theme.as_str(), "ai_infra" | "ai_models")
}

#[must_use]
pub fn build_plan<'a>(
    edition_type: EditionType,
    articles: &'a [EnrichedArticle],
    quotes: &'a [Quote],
    feedback_rules: &[String],
    now: DateTime<Utc>,
) -> EditorialPlan<'a> {
    let mut pool: Vec<_> = articles.iter().filter(|article| article.on_topic).collect();
    if pool.is_empty() {
        pool = articles.iter().collect();
    }
    pool.sort_by(|left, right| {
        right
            .pulse_score
            .total_cmp(&left.pulse_score)
            .then_with(|| right.published_at.cmp(&left.published_at))
    });
    let mut used = BTreeSet::new();

    fn take<'a>(
        pool: &[&'a EnrichedArticle],
        used: &mut BTreeSet<&'a str>,
        quota: usize,
        predicate: impl Fn(&EnrichedArticle) -> bool,
    ) -> Vec<&'a EnrichedArticle> {
        let mut picked = Vec::new();
        for article in pool {
            if picked.len() >= quota {
                break;
            }
            if used.contains(article.article_id.as_str()) || !predicate(article) {
                continue;
            }
            used.insert(&article.article_id);
            picked.push(*article);
        }
        picked
    }

    let brazil = take(&pool, &mut used, 6, is_brazil_macro);
    let global_stories = take(&pool, &mut used, 5, is_global_macro);
    let ai = take(&pool, &mut used, 5, is_ai);
    let remaining = take(&pool, &mut used, 4, |_| true);
    let mut plan = EditorialPlan {
        edition_type,
        date_str: now.with_timezone(&Sao_Paulo).format("%d/%m/%Y").to_string(),
        brazil,
        global_stories,
        ai,
        quotes,
        feedback_rules: feedback_rules
            .iter()
            .filter(|rule| !rule.trim().is_empty())
            .cloned()
            .collect(),
        mood: if quotes.is_empty() {
            None
        } else {
            Some(market_mood(quotes))
        },
    };
    for article in remaining {
        if is_ai(article) {
            plan.ai.push(article);
        } else if article.region == RegionCode::Br {
            plan.brazil.push(article);
        } else {
            plan.global_stories.push(article);
        }
    }
    plan
}

fn digest_block(plan: &EditorialPlan<'_>, max_articles: usize) -> String {
    let mut remaining = max_articles;
    let mut blocks = Vec::new();
    let mut section = |title: &str, articles: &[&EnrichedArticle]| {
        if articles.is_empty() || remaining == 0 {
            return;
        }
        let mut lines = Vec::new();
        for article in articles {
            if remaining == 0 {
                break;
            }
            remaining -= 1;
            let entities = if article.entities.is_empty() {
                String::new()
            } else {
                format!(" | Ativos: {}", article.entities.join(", "))
            };
            let corroboration = if article.corroboration_count > 1 {
                format!(" | {} veículos", article.corroboration_count)
            } else {
                String::new()
            };
            lines.push(format!(
                "- [{} | {} | {} | pulso {:.0}{}] {} ({}){}\n  Resumo: {}",
                article.region,
                article.theme_label,
                article.sentiment,
                article.pulse_score,
                corroboration,
                take_chars(&article.title, 400),
                article.source_name,
                entities,
                take_chars(&article.executive_summary, 600),
            ));
        }
        if !lines.is_empty() {
            blocks.push(format!("### {title}\n{}", lines.join("\n")));
        }
    };
    section("Brasil em Foco", &plan.brazil);
    section("EUA & Global", &plan.global_stories);
    section("Fronteira de IA", &plan.ai);
    blocks.join("\n\n")
}

#[must_use]
pub fn build_prompt(
    edition_type: EditionType,
    plan: &EditorialPlan<'_>,
    feedback_notes: &[String],
) -> String {
    build_prompt_with_limits(
        edition_type,
        plan,
        feedback_notes,
        PromptBudget::default(),
        20,
    )
}

#[must_use]
pub fn build_prompt_with_limits(
    edition_type: EditionType,
    plan: &EditorialPlan<'_>,
    feedback_notes: &[String],
    budget: PromptBudget,
    max_articles: usize,
) -> String {
    let angle = if edition_type == EditionType::MorningCall {
        "Nota de pregao. Prepara o investidor para a abertura de B3 e NYSE: o que vem da Asia e da Europa overnight, o agenda macro do dia, os catalisadores de IA e o posicionamento antes do primeiro negocio."
    } else {
        "Fechamento do dia. Analisa como B3, USD/BRL e Wall Street precificaram as noticias, o que ficou no preco e o que observar amanha."
    };
    let notes: Vec<_> = feedback_notes
        .iter()
        .filter(|note| !note.trim().is_empty())
        .collect();
    let feedback_block = if notes.is_empty() {
        String::new()
    } else {
        let rules = notes
            .iter()
            .rev()
            .take(12)
            .rev()
            .map(|note| format!("- {note}"))
            .collect::<Vec<_>>()
            .join("\n");
        format!("\nDIRETRIZES DO AUTOR (obrigatorias, prioridade maxima):\n{rules}\n")
    };
    let headers = edition_type
        .sections()
        .iter()
        .filter(|section| section.kind != SectionKind::Auto)
        .map(|section| format!("## {}", section.title))
        .collect::<Vec<_>>()
        .join("\n");
    let prompt = format!(
        "{BASE_EDITORIAL_STYLE}\n\nEDICAO: {edition_type} - {}\nANGULO: {angle}\n\n{feedback_block}{STYLE_EN}\n\nPLACAR DE MERCADO (use estes números exatos, nao invente outros):\n{}\n\nMATERIAL PARA AS SECOES:\n{}\n\nTAREFA: escreva a coluna completa em markdown. Use exatamente estes titulos de secao, nesta ordem, com um titulo de nivel 2 (##):\n{headers}\n\nComece com uma linha de titulo de nivel 1 (#) que seja a manchete da coluna. Depois as secoes. Cada secao com 2 a 4 paragrafos curtos (ou bullets, onde o titulo da secao pedir). Nao inclua a secao de placar - ela e inserida automaticamente.",
        plan.date_str,
        render_market_block(plan.quotes),
        digest_block(plan, max_articles),
    );
    budget_prompt(&prompt, budget)
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct EditorialSection {
    pub key: String,
    pub title: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EditorialDraft {
    pub edition_type: EditionType,
    pub edition_date: String,
    pub headline: String,
    pub body_markdown: String,
    pub source_count: usize,
    pub feedback_rules_applied: Vec<String>,
    pub sections: Vec<EditorialSection>,
    pub market_snapshot: Value,
    pub provider: String,
    pub quality_issues: Vec<String>,
    pub generated_at: String,
}

impl EditorialDraft {
    #[must_use]
    pub fn to_post_draft(&self) -> EditorialPostDraft {
        EditorialPostDraft {
            edition_type: self.edition_type.as_str().to_owned(),
            edition_date: self.edition_date.clone(),
            headline: self.headline.clone(),
            body_markdown: self.body_markdown.clone(),
            provider: self.provider.clone(),
            quality: self.quality_issues.clone(),
            market_snapshot: self.market_snapshot.clone(),
        }
    }
}

#[derive(Debug)]
struct Heading {
    start: usize,
    end: usize,
    level: usize,
    title: String,
}

fn headings(text: &str) -> Vec<Heading> {
    let mut output = Vec::new();
    let mut offset = 0;
    for line_with_newline in text.split_inclusive('\n') {
        let start = offset;
        offset += line_with_newline.len();
        let line = line_with_newline.trim_end_matches(['\n', '\r']);
        let level = line.bytes().take_while(|byte| *byte == b'#').count();
        if !(1..=6).contains(&level) {
            continue;
        }
        let title = line[level..].trim();
        if title.is_empty() {
            continue;
        }
        output.push(Heading {
            start,
            end: offset,
            level,
            title: title.to_owned(),
        });
    }
    output
}

fn parse_sections(text: &str) -> Vec<(String, String)> {
    let matches = headings(text);
    let mut sections: Vec<(String, String)> = Vec::new();
    for (index, heading) in matches.iter().enumerate() {
        let end = matches.get(index + 1).map_or(text.len(), |next| next.start);
        let title = normalize(&heading.title);
        let body = text[heading.end..end].trim().to_owned();
        if let Some((_, existing)) = sections.iter_mut().find(|(key, _)| *key == title) {
            *existing = body;
        } else {
            sections.push((title, body));
        }
    }
    sections
}

fn match_section<'a>(sections: &'a [(String, String)], spec: &SectionSpec) -> &'a str {
    let target = normalize(spec.title);
    if let Some((_, body)) = sections.iter().find(|(title, _)| *title == target) {
        return body;
    }
    if let Some((_, body)) = sections
        .iter()
        .find(|(title, _)| target.contains(title.as_str()) || title.contains(&target))
    {
        return body;
    }
    let head = target
        .split_whitespace()
        .take(2)
        .collect::<Vec<_>>()
        .join(" ");
    sections
        .iter()
        .find(|(title, _)| title.starts_with(&head))
        .map_or("", |(_, body)| body)
}

fn is_word(character: char) -> bool {
    character.is_alphanumeric() || character == '_'
}

fn is_ticker_token(token: &str) -> bool {
    if !token.is_ascii() {
        return false;
    }
    let bytes = token.as_bytes();
    let letters = bytes
        .iter()
        .take_while(|byte| byte.is_ascii_uppercase())
        .count();
    let digits = bytes.len() - letters;
    (2..=5).contains(&letters)
        && digits <= 2
        && bytes[letters..].iter().all(|byte| byte.is_ascii_digit())
}

#[must_use]
pub fn strip_unknown_tickers(body: &str, allowed: &BTreeSet<String>) -> (String, Vec<String>) {
    let mut spans = Vec::new();
    let mut word_start = None;
    for (index, character) in body.char_indices() {
        if is_word(character) {
            word_start.get_or_insert(index);
        } else if let Some(start) = word_start.take() {
            spans.push((start, index));
        }
    }
    if let Some(start) = word_start {
        spans.push((start, body.len()));
    }

    let ai_vendors = [
        "OPENAI",
        "ANTHROPIC",
        "DEEPSEEK",
        "GEMINI",
        "CLAUDE",
        "XAI",
        "MISTRAL",
    ];
    let mut cleaned = String::with_capacity(body.len());
    let mut cursor = 0;
    let mut stripped = Vec::new();
    for (start, end) in spans {
        let token = &body[start..end];
        if is_ticker_token(token)
            && !allowed.contains(token)
            && (UNIVERSE.contains_key(token) || ai_vendors.contains(&token))
        {
            cleaned.push_str(&body[cursor..start]);
            cursor = end;
            stripped.push(token.to_owned());
        }
    }
    if cursor == 0 {
        cleaned = body.to_owned();
    } else {
        cleaned.push_str(&body[cursor..]);
    }

    let mut horizontal = String::with_capacity(cleaned.len());
    let mut in_horizontal_space = false;
    for character in cleaned.chars() {
        if matches!(character, ' ' | '\t') {
            if !in_horizontal_space {
                horizontal.push(' ');
            }
            in_horizontal_space = true;
        } else {
            horizontal.push(character);
            in_horizontal_space = false;
        }
    }
    let without_empty_parentheses = horizontal.replace("( )", "").replace("()", "");
    let mut output = String::with_capacity(without_empty_parentheses.len());
    let mut newlines = 0;
    for character in without_empty_parentheses.chars() {
        if character == '\n' {
            newlines += 1;
            if newlines <= 2 {
                output.push(character);
            }
        } else {
            newlines = 0;
            output.push(character);
        }
    }
    (output.trim().to_owned(), stripped)
}

#[must_use]
pub fn validate_draft(body: &str, plan: &EditorialPlan<'_>, min_chars: usize) -> Vec<String> {
    let mut issues = Vec::new();
    if body.chars().count() < min_chars {
        issues.push(format!(
            "texto curto demais ({} caracteres)",
            body.chars().count()
        ));
    }
    let normalized_body = normalize(body);
    for spec in plan.edition_type.sections() {
        if spec.kind != SectionKind::Auto && !normalized_body.contains(&normalize(spec.title)) {
            issues.push(format!("secao ausente: {}", spec.title));
        }
    }
    let (_, stripped) = strip_unknown_tickers(body, &plan.allowed_symbols());
    if !stripped.is_empty() {
        issues.push(format!(
            "tickers nao confirmados removidos: {}",
            stripped.join(", ")
        ));
    }
    issues
}

fn compose(
    plan: &EditorialPlan<'_>,
    llm_sections: &[(String, String)],
    headline: &str,
) -> (String, Vec<String>) {
    let mut parts = vec![
        format!("# {headline}"),
        format!("_{} - {}_", plan.edition_type, plan.date_str),
        String::new(),
    ];
    let mut issues = Vec::new();
    for spec in plan.edition_type.sections() {
        let body = match spec.kind {
            SectionKind::Narrative => {
                let generated = match_section(llm_sections, spec);
                if generated.is_empty() {
                    issues.push(format!(
                        "secao narrativa preenchida pelo gerador local: {}",
                        spec.title
                    ));
                    match spec.key {
                        "radar" => render_radar(plan),
                        "cenario" => render_scenario(plan),
                        "precificado" => render_precified(plan),
                        "takeaway" => render_takeaway(plan),
                        _ => String::new(),
                    }
                } else {
                    generated.to_owned()
                }
            }
            SectionKind::Bullets => {
                let generated = match_section(llm_sections, spec);
                if generated.chars().count() < 80 {
                    issues.push(format!(
                        "secao de bullets preenchida pelo gerador local: {}",
                        spec.title
                    ));
                    match spec.key {
                        "brasil" => bullets(
                            &plan.brazil,
                            "Sem destaques locais adicionais na janela atual.",
                        ),
                        "global" => bullets(
                            &plan.global_stories,
                            "Sem destaques externos na janela atual.",
                        ),
                        "ia" => {
                            bullets(&plan.ai, "Sem anuncios relevantes de IA nas últimas horas.")
                        }
                        "agenda" | "amanha" => render_agenda(plan),
                        _ => String::new(),
                    }
                } else {
                    generated.to_owned()
                }
            }
            SectionKind::Auto => render_market_block(plan.quotes),
        };
        parts.push(format!("## {}", spec.title));
        parts.push(if body.trim().is_empty() {
            "_Sem conteudo._".to_owned()
        } else {
            body.trim().to_owned()
        });
        parts.push(String::new());
    }
    (format!("{}\n", parts.join("\n").trim()), issues)
}

fn section_outputs(edition_type: EditionType) -> Vec<EditorialSection> {
    edition_type
        .sections()
        .iter()
        .map(|spec| EditorialSection {
            key: spec.key.to_owned(),
            title: spec.title.to_owned(),
        })
        .collect()
}

fn generated_at(now: DateTime<Utc>) -> String {
    now.with_timezone(&Sao_Paulo).to_rfc3339()
}

fn fallback_editorial(plan: &EditorialPlan<'_>, now: DateTime<Utc>) -> EditorialDraft {
    let articles = plan.all_articles();
    let headline = if let Some(lead) = articles.first() {
        let theme_word = dominant_theme(&articles).map_or("Mercado", |(theme, _)| theme.short);
        format!("{} - {} no radar", lead.title, theme_word)
    } else {
        format!(
            "{} - {}: mercados em espera",
            plan.edition_type, plan.date_str
        )
    };
    let (body, mut issues) = compose(plan, &[], &headline);
    let (body, stripped) = strip_unknown_tickers(&body, &plan.allowed_symbols());
    if !stripped.is_empty() {
        issues.push(format!(
            "tickers nao confirmados removidos: {}",
            stripped.join(", ")
        ));
    }
    EditorialDraft {
        edition_type: plan.edition_type,
        edition_date: plan.date_str.clone(),
        headline,
        body_markdown: body,
        source_count: articles.len(),
        feedback_rules_applied: plan
            .feedback_rules
            .iter()
            .rev()
            .take(12)
            .rev()
            .cloned()
            .collect(),
        sections: section_outputs(plan.edition_type),
        market_snapshot: plan.market_snapshot(),
        provider: "offline".to_owned(),
        quality_issues: issues,
        generated_at: generated_at(now),
    }
}

pub async fn generate_editorial_post(
    client: &LlmClient,
    edition_type: EditionType,
    articles: &[EnrichedArticle],
    feedback_notes: &[String],
    market_quotes: &[Quote],
    learned_rules: &[String],
    now: DateTime<Utc>,
) -> EditorialDraft {
    let mut all_rules: Vec<String> = feedback_notes
        .iter()
        .map(|note| note.trim().to_owned())
        .filter(|note| !note.is_empty())
        .collect();
    all_rules.extend(
        learned_rules
            .iter()
            .filter(|rule| !rule.trim().is_empty())
            .cloned(),
    );
    let plan = build_plan(edition_type, articles, market_quotes, &all_rules, now);
    if plan.all_articles().is_empty() {
        return fallback_editorial(&plan, now);
    }

    if client.available() {
        let prompt = build_prompt_with_limits(
            edition_type,
            &plan,
            &all_rules,
            PromptBudget::default(),
            client.max_articles(),
        );
        if let Some(result) = client
            .generate_with_options(&prompt, None, GenerateOptions::default())
            .await
            .ok()
            .flatten()
            .filter(|result| !result.text.trim().is_empty())
        {
            let text = result.text.trim();
            let sections = parse_sections(text);
            let heading = headings(text)
                .into_iter()
                .find(|heading| heading.level == 1)
                .map(|heading| heading.title);
            let headline = heading.unwrap_or_else(|| {
                text.lines()
                    .find(|line| !line.trim().is_empty())
                    .map(|line| take_chars(line.trim().trim_start_matches(['#', ' ']), 180))
                    .filter(|line| !line.is_empty())
                    .unwrap_or_else(|| format!("{edition_type} - {}", plan.date_str))
            });
            let (body, mut issues) = compose(&plan, &sections, &headline);
            let (body, stripped) = strip_unknown_tickers(&body, &plan.allowed_symbols());
            if !stripped.is_empty() {
                issues.push(format!(
                    "tickers nao confirmados removidos: {}",
                    stripped.join(", ")
                ));
            }
            issues.extend(validate_draft(&body, &plan, 700));
            let quality_issues = issues
                .into_iter()
                .collect::<BTreeSet<_>>()
                .into_iter()
                .collect();
            return EditorialDraft {
                edition_type,
                edition_date: plan.date_str.clone(),
                headline: take_chars(&headline, 220),
                body_markdown: body,
                source_count: plan.all_articles().len(),
                feedback_rules_applied: all_rules.iter().rev().take(12).rev().cloned().collect(),
                sections: section_outputs(edition_type),
                market_snapshot: plan.market_snapshot(),
                provider: result.provider,
                quality_issues,
                generated_at: generated_at(now),
            };
        }
    }
    fallback_editorial(&plan, now)
}

pub async fn save_editorial_draft(
    pool: &SqlitePool,
    draft: &EditorialDraft,
    now: DateTime<Utc>,
) -> Result<EditorialPost, DbError> {
    repo::save_editorial_post(pool, &draft.to_post_draft(), now).await
}

#[derive(Debug)]
pub struct GeneratedEditorial {
    pub draft: EditorialDraft,
    pub post: EditorialPost,
}

/// Load active SQLite style rules oldest-first, generate one edition, and save it.
/// Repeated saves for the same edition/date use the repository's transactional
/// revision archive and version increment.
pub async fn generate_and_save_editorial(
    pool: &SqlitePool,
    client: &LlmClient,
    edition_type: EditionType,
    articles: &[EnrichedArticle],
    feedback_notes: &[String],
    market_quotes: &[Quote],
    now: DateTime<Utc>,
) -> Result<GeneratedEditorial, DbError> {
    let mut learned = repo::list_style_rules(pool, Some(edition_type.as_str()), 20).await?;
    learned.reverse();
    let learned_rules: Vec<String> = learned.into_iter().map(|rule| rule.rule).collect();
    let draft = generate_editorial_post(
        client,
        edition_type,
        articles,
        feedback_notes,
        market_quotes,
        &learned_rules,
        now,
    )
    .await;
    let post = save_editorial_draft(pool, &draft, now).await?;
    Ok(GeneratedEditorial { draft, post })
}

pub async fn generate_and_save_with_settings(
    pool: &SqlitePool,
    settings: &Settings,
    edition_type: EditionType,
    articles: &[EnrichedArticle],
    feedback_notes: &[String],
    market_quotes: &[Quote],
    now: DateTime<Utc>,
) -> Result<GeneratedEditorial, DbError> {
    let client = LlmClient::new(settings);
    generate_and_save_editorial(
        pool,
        &client,
        edition_type,
        articles,
        feedback_notes,
        market_quotes,
        now,
    )
    .await
}

/// Compact board text used by briefing-style prompts outside the full column.
#[must_use]
pub fn market_prompt(quotes: &[Quote]) -> String {
    board_for_prompt(quotes)
}

/// Small helper retained for callers that need the taxonomy's display metadata.
#[must_use]
pub fn theme_label(theme: &str) -> &'static str {
    theme_for_key(theme).label
}

#[cfg(test)]
mod tests {
    use super::*;

    fn article() -> EnrichedArticle {
        EnrichedArticle {
            article_id: "a".to_owned(),
            title: "Copom reduz Selic e PETR4 avança".to_owned(),
            source_name: "InfoMoney".to_owned(),
            region: RegionCode::Br,
            summary_raw: "A B3 reagiu ao corte de juros.".to_owned(),
            executive_summary: "A B3 reagiu ao corte de juros.".to_owned(),
            theme: "monetary".to_owned(),
            theme_label: "Política Monetária & Juros".to_owned(),
            entities: vec!["PETR4".to_owned(), "SELIC".to_owned()],
            pulse_score: 90.0,
            published_at: DateTime::parse_from_rfc3339("2026-12-13T12:00:00Z")
                .expect("valid timestamp")
                .with_timezone(&Utc),
            sentiment: crate::domain::models::SentimentLabel::Bullish,
            on_topic: true,
            ..EnrichedArticle::default()
        }
    }

    fn now() -> DateTime<Utc> {
        DateTime::parse_from_rfc3339("2026-12-13T12:00:00Z")
            .expect("valid timestamp")
            .with_timezone(&Utc)
    }

    #[test]
    fn heading_parser_composes_missing_sections_locally() {
        let articles = vec![article()];
        let plan = build_plan(EditionType::MorningCall, &articles, &[], &[], now());
        let llm = "# Manchete\n## O Radar do Dia\nAbertura com dados.\n## Brasil em Foco\n- Um bullet suficientemente longo para passar pela validação de tamanho mínimo da seção editorial.";
        let (body, issues) = compose(&plan, &parse_sections(llm), "Manchete");
        assert!(body.starts_with("# Manchete\n_Morning Call - 13/12/2026_"));
        assert!(body.contains("Abertura com dados."));
        assert!(body.contains("## Placar do Mercado"));
        assert!(body.contains("## Takeaway Estratégico"));
        assert!(!issues.is_empty());
    }

    #[test]
    fn unknown_known_universe_tickers_are_removed_but_sources_survive() {
        let allowed = BTreeSet::from(["PETR4".to_owned()]);
        let (cleaned, stripped) =
            strip_unknown_tickers("PETR4 sobe; MSFT e TSLA caem. CEO e PIB seguem.", &allowed);
        assert_eq!(stripped, vec!["MSFT", "TSLA", "PIB"]);
        assert!(cleaned.contains("PETR4"));
        assert!(!cleaned.contains("MSFT"));
        assert!(!cleaned.contains("TSLA"));
        assert!(!cleaned.contains("PIB"));
        assert!(cleaned.contains("CEO"));
    }

    #[test]
    fn prompt_includes_last_twelve_author_rules_and_market_grounding() {
        let articles = vec![article()];
        let rules = (0..14)
            .map(|index| format!("regra {index}"))
            .collect::<Vec<_>>();
        let plan = build_plan(EditionType::MorningCall, &articles, &[], &rules, now());
        let prompt = build_prompt(EditionType::MorningCall, &plan, &rules);
        assert!(prompt.contains("- regra 2"));
        assert!(prompt.contains("- regra 13"));
        assert!(!prompt.contains("- regra 0\n"));
        assert!(prompt.contains("PLACAR DE MERCADO"));
        assert!(prompt.contains("Copom reduz Selic"));
    }

    #[tokio::test]
    async fn none_provider_returns_complete_deterministic_column() {
        let mut settings = Settings::from_env().expect("valid settings");
        settings.llm_provider = crate::config::LlmProvider::None;
        let client = LlmClient::new(&settings);
        let draft = generate_editorial_post(
            &client,
            EditionType::ClosingBell,
            &[article()],
            &["Evitar jargão".to_owned()],
            &[],
            &["Priorizar Brasil".to_owned()],
            now(),
        )
        .await;
        assert_eq!(draft.provider, "offline");
        assert!(draft.body_markdown.contains("fechamento"));
        for section in EditionType::ClosingBell.sections() {
            assert!(draft.body_markdown.contains(section.title));
        }
        assert_eq!(draft.feedback_rules_applied.len(), 2);
        assert_eq!(draft.market_snapshot, json!({}));
    }
}
