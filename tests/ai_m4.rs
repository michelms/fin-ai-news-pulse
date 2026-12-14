use chrono::{DateTime, Utc};
use fin_ai_news_pulse::{
    ai::{
        editorial::{EditionType, build_plan, build_prompt, generate_and_save_editorial},
        llm::LlmClient,
    },
    config::{LlmProvider, Settings},
    db::{
        init_pool,
        repo::{add_style_rule, list_editorial_versions},
    },
    domain::models::{EnrichedArticle, RegionCode, SentimentLabel, TopicCode},
    market::Quote,
};

fn utc(value: &str) -> DateTime<Utc> {
    DateTime::parse_from_rfc3339(value)
        .expect("valid test timestamp")
        .with_timezone(&Utc)
}

fn article(id: &str, title: &str, region: RegionCode, topic: TopicCode) -> EnrichedArticle {
    let ai = topic == TopicCode::Ai;
    EnrichedArticle {
        article_id: id.to_owned(),
        title: title.to_owned(),
        url: format!("https://example.com/{id}"),
        source_name: if ai { "TechCrunch" } else { "InfoMoney" }.to_owned(),
        region,
        topic,
        summary_raw: format!("Resumo de mercado para {title}"),
        executive_summary: format!("Resumo executivo para {title}"),
        sentiment: SentimentLabel::Bullish,
        sentiment_score: 0.5,
        entities: if ai {
            vec!["NVDA".to_owned()]
        } else {
            vec!["PETR4".to_owned(), "SELIC".to_owned()]
        },
        relevance_score: 1.5,
        published_at: utc("2026-12-13T12:00:00Z"),
        published_epoch: utc("2026-12-13T12:00:00Z").timestamp(),
        published_day_sp: "2026-12-13".to_owned(),
        theme: if ai { "ai_infra" } else { "monetary" }.to_owned(),
        theme_label: if ai {
            "Infraestrutura de IA"
        } else {
            "Política Monetária & Juros"
        }
        .to_owned(),
        pulse_score: if ai { 80.0 } else { 95.0 },
        impact_score: 85.0,
        corroboration_count: 2,
        cluster_id: format!("cluster-{id}"),
        sentiment_confidence: 0.8,
        read_minutes: 2,
        source_tier: "Tier 1".to_owned(),
        keywords: vec!["selic".to_owned()],
        score_reasons: vec!["fonte prioritária".to_owned()],
        bullet_summary: format!("Resumo curto para {title}"),
        market_relevance: 0.9,
        on_topic: true,
        relevance_reason: "termos de mercado".to_owned(),
        ..EnrichedArticle::default()
    }
}

fn ibov_quote() -> Quote {
    Quote {
        symbol: "IBOV".to_owned(),
        label: "Ibovespa".to_owned(),
        price: Some(170_284.0),
        change: Some(2_724.0),
        change_pct: Some(1.62),
        currency: "BRL".to_owned(),
        region: "BR".to_owned(),
        kind: "index".to_owned(),
        status: "live".to_owned(),
        as_of: "2026-12-13T12:00:00+00:00".to_owned(),
        history: vec![167_560.0, 170_284.0],
    }
}

#[tokio::test]
async fn editorial_uses_sqlite_style_rules_and_persists_revisions_offline() {
    let pool = init_pool("sqlite::memory:")
        .await
        .expect("in-memory database");
    let now = utc("2026-12-13T13:00:00Z");
    let learned_rule = "Priorizar o impacto no Brasil antes do Exterior";
    add_style_rule(&pool, learned_rule, "Morning Call", "learned", now)
        .await
        .expect("active style rule");
    add_style_rule(
        &pool,
        "Regra de outra edição",
        "Closing Bell",
        "learned",
        now,
    )
    .await
    .expect("closing-only style rule");

    let mut settings = Settings::from_env().expect("test settings");
    settings.llm_provider = LlmProvider::None;
    let client = LlmClient::new(&settings);
    let mut articles = vec![
        article(
            "brasil",
            "Copom reduz Selic e PETR4 lidera B3",
            RegionCode::Br,
            TopicCode::EconomicsAndFinance,
        ),
        article(
            "ia",
            "NVIDIA expande data centers para IA",
            RegionCode::Us,
            TopicCode::Ai,
        ),
    ];
    let quotes = vec![ibov_quote()];

    let first = generate_and_save_editorial(
        &pool,
        &client,
        EditionType::MorningCall,
        &articles,
        &[],
        &quotes,
        now,
    )
    .await
    .expect("first generated edition");
    assert_eq!(first.draft.provider, "offline");
    assert_eq!(first.post.version, 1);
    assert_eq!(first.draft.source_count, 2);
    assert!(
        first
            .draft
            .feedback_rules_applied
            .contains(&learned_rule.to_owned())
    );
    assert!(
        !first
            .draft
            .feedback_rules_applied
            .contains(&"Regra de outra edição".to_owned())
    );
    assert!(first.draft.body_markdown.contains("170.284"));
    assert!(first.draft.body_markdown.contains("+1.62%"));
    assert_eq!(first.draft.sections.len(), 8);
    for section in EditionType::MorningCall.sections() {
        assert!(first.draft.body_markdown.contains(section.title));
    }

    let plan = build_plan(
        EditionType::MorningCall,
        &articles,
        &quotes,
        &[learned_rule.to_owned()],
        now,
    );
    let prompt = build_prompt(EditionType::MorningCall, &plan, &[learned_rule.to_owned()]);
    assert!(prompt.contains(learned_rule));
    assert!(prompt.contains("170.284"));

    articles[0].title = "Selic surpreende e PETR4 renova máxima".to_owned();
    let second = generate_and_save_editorial(
        &pool,
        &client,
        EditionType::MorningCall,
        &articles,
        &[],
        &quotes,
        utc("2026-12-13T14:00:00Z"),
    )
    .await
    .expect("revised generated edition");
    assert_eq!(second.post.id, first.post.id);
    assert_eq!(second.post.version, 2);
    assert_ne!(second.post.headline, first.post.headline);

    let versions = list_editorial_versions(&pool, first.post.id, 10)
        .await
        .expect("revision history");
    assert_eq!(versions.len(), 1);
    assert_eq!(versions[0].headline, first.post.headline);
    assert_eq!(versions[0].body_markdown, first.post.body_markdown);
    assert_eq!(versions[0].provider, "offline");
}
