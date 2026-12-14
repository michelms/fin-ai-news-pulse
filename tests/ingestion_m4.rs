use chrono::{DateTime, Utc};
use fin_ai_news_pulse::{
    config::{FeedSource, LlmProvider, RegionConfig, Settings, SourcesConfig},
    db::{init_pool, repo},
    domain::{
        models::{RegionCode, TopicCode},
        time::DayBucket,
    },
    ingestion::{
        FeedDocument, IngestionMetrics, ingest_feed_documents, parse_feed, persist_ingestion_batch,
    },
};
use std::collections::BTreeMap;

const INFO_MONEY_URL: &str = "https://feeds.example.com/infomoney.rss";
const TECH_CRUNCH_URL: &str = "https://feeds.example.com/techcrunch.atom";

const RSS_FIXTURE: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<rss version="2.0">
  <channel>
    <title>InfoMoney</title>
    <link>https://feeds.example.com/infomoney</link>
    <description>Mercado financeiro</description>
    <item>
      <title>NVIDIA amplia data centers de IA</title>
      <link>https://feeds.example.com/rss-ai</link>
      <description><![CDATA[<p>Fabricante de <b>GPUs</b> &amp; chips investe em capacidade.</p>]]></description>
      <pubDate>Sun, 13 Dec 2026 12:00:00 GMT</pubDate>
    </item>
    <item>
      <title>Copom reduz Selic e bolsa reage</title>
      <link>https://feeds.example.com/rss-selic</link>
      <description>Mercado financeiro comemora a decisão de juros.</description>
      <pubDate>Sat, 12 Dec 2026 12:00:00 GMT</pubDate>
    </item>
    <item>
      <title>Notícia antiga sobre juros</title>
      <link>https://feeds.example.com/rss-old</link>
      <description>Conteúdo fora da janela de três dias.</description>
      <pubDate>Wed, 09 Dec 2026 12:00:00 GMT</pubDate>
    </item>
    <item>
      <title>Item sem link descartado</title>
      <description>Entradas inválidas não entram em nenhum contador.</description>
      <pubDate>Sun, 13 Dec 2026 12:00:00 GMT</pubDate>
    </item>
  </channel>
</rss>"#;

const ATOM_FIXTURE: &str = r#"<?xml version="1.0" encoding="utf-8"?>
<feed xmlns="http://www.w3.org/2005/Atom">
  <title>TechCrunch</title>
  <id>https://feeds.example.com/techcrunch</id>
  <updated>2026-12-13T12:00:00Z</updated>
  <entry>
    <title>OpenAI lança modelo de linguagem</title>
    <id>https://feeds.example.com/atom-openai</id>
    <link href="https://feeds.example.com/atom-openai"/>
    <updated>2026-12-13T12:00:00Z</updated>
    <summary>Novo LLM amplia agentes de IA.</summary>
  </entry>
</feed>"#;

fn utc(value: &str) -> DateTime<Utc> {
    DateTime::parse_from_rfc3339(value)
        .expect("valid test timestamp")
        .with_timezone(&Utc)
}

fn source(name: &str, url: &str, region: RegionCode, default_topic: TopicCode) -> FeedSource {
    FeedSource {
        name: name.to_owned(),
        url: url.to_owned(),
        region,
        default_topic,
        priority: 1.0,
    }
}

fn config(feeds: Vec<FeedSource>) -> SourcesConfig {
    SourcesConfig {
        regions: BTreeMap::from([
            (
                RegionCode::Br,
                RegionConfig {
                    label: "Brasil".to_owned(),
                    base_weight: 1.5,
                },
            ),
            (
                RegionCode::Us,
                RegionConfig {
                    label: "Estados Unidos".to_owned(),
                    base_weight: 1.0,
                },
            ),
            (
                RegionCode::Global,
                RegionConfig {
                    label: "Global".to_owned(),
                    base_weight: 0.8,
                },
            ),
        ]),
        feeds,
    }
}

fn settings() -> Settings {
    let mut settings = Settings::from_env().expect("test settings must load");
    settings.llm_provider = LlmProvider::None;
    settings.window_days = 3;
    settings.max_items_per_feed = 30;
    settings
}

#[test]
fn parses_rss_and_atom_fixtures_with_html_cleanup_and_topics() {
    let now = utc("2026-12-13T18:00:00Z");
    let br_source = source(
        "InfoMoney",
        INFO_MONEY_URL,
        RegionCode::Br,
        TopicCode::EconomicsAndFinance,
    );

    let parsed =
        parse_feed(RSS_FIXTURE, &br_source, 1.5, 30, 3, now).expect("valid RSS fixture must parse");
    assert_eq!(parsed.articles.len(), 2);
    assert_eq!(parsed.items_in_window, 2);
    assert_eq!(parsed.items_dropped_age, 1);

    let ai = &parsed.articles[0];
    assert_eq!(ai.title, "NVIDIA amplia data centers de IA");
    assert_eq!(ai.topic, TopicCode::Ai);
    assert_eq!(ai.day_bucket, DayBucket::Today);
    assert_eq!(
        ai.summary_raw,
        "Fabricante de GPUs & chips investe em capacidade."
    );

    let selic = &parsed.articles[1];
    assert_eq!(selic.topic, TopicCode::EconomicsAndFinance);
    assert_eq!(selic.day_bucket, DayBucket::Yesterday);

    let us_source = source(
        "TechCrunch",
        TECH_CRUNCH_URL,
        RegionCode::Us,
        TopicCode::EconomicsAndFinance,
    );
    let atom = parse_feed(ATOM_FIXTURE, &us_source, 1.0, 30, 3, now)
        .expect("valid Atom fixture must parse");
    assert_eq!(atom.articles.len(), 1);
    assert_eq!(atom.items_in_window, 1);
    assert_eq!(atom.items_dropped_age, 0);
    assert_eq!(atom.articles[0].title, "OpenAI lança modelo de linguagem");
    assert_eq!(
        atom.articles[0].url,
        "https://feeds.example.com/atom-openai"
    );
    assert_eq!(atom.articles[0].topic, TopicCode::Ai);
    assert_eq!(atom.articles[0].day_bucket, DayBucket::Today);
}

#[test]
fn age_window_drops_entries_at_the_sao_paulo_calendar_boundary() {
    let now = utc("2026-12-14T03:01:00Z"); // Dec 14, 00:01 in São Paulo.
    let fixture = r#"<?xml version="1.0" encoding="UTF-8"?>
<rss version="2.0">
  <channel>
    <title>Fronteira</title>
    <link>https://feeds.example.com/fronteira</link>
    <description>Janela de calendário</description>
    <item>
      <title>Publicado no início do dia permitido</title>
      <link>https://feeds.example.com/edge-in</link>
      <description>Dentro da janela.</description>
      <pubDate>Sat, 12 Dec 2026 03:00:00 GMT</pubDate>
    </item>
    <item>
      <title>Publicado um segundo antes do limite</title>
      <link>https://feeds.example.com/edge-out</link>
      <description>Fora da janela.</description>
      <pubDate>Fri, 11 Dec 2026 23:59:59 GMT</pubDate>
    </item>
  </channel>
</rss>"#;
    let br_source = source(
        "Fronteira",
        "https://feeds.example.com/fronteira",
        RegionCode::Br,
        TopicCode::EconomicsAndFinance,
    );

    let parsed = parse_feed(fixture, &br_source, 1.5, 30, 3, now)
        .expect("valid boundary fixture must parse");
    assert_eq!(parsed.articles.len(), 1);
    assert_eq!(parsed.articles[0].day_bucket, DayBucket::TwoDaysAgo);
    assert_eq!(parsed.items_in_window, 1);
    assert_eq!(parsed.items_dropped_age, 1);
}

#[test]
fn failed_and_malformed_feeds_are_isolated_from_healthy_sources() {
    let now = utc("2026-12-13T18:00:00Z");
    let valid_url = "https://feeds.example.com/valid.rss";
    let config = config(vec![
        source(
            "Válido",
            valid_url,
            RegionCode::Br,
            TopicCode::EconomicsAndFinance,
        ),
        source(
            "Malformado",
            "https://feeds.example.com/malformed.rss",
            RegionCode::Us,
            TopicCode::EconomicsAndFinance,
        ),
        source(
            "Ausente",
            "https://feeds.example.com/missing.rss",
            RegionCode::Global,
            TopicCode::EconomicsAndFinance,
        ),
        source(
            "Indisponível",
            "https://feeds.example.com/unavailable.rss",
            RegionCode::Us,
            TopicCode::EconomicsAndFinance,
        ),
    ]);
    let valid_rss = r#"<?xml version="1.0" encoding="UTF-8"?>
<rss version="2.0">
  <channel>
    <title>Válido</title>
    <link>https://feeds.example.com/valid</link>
    <description>Fonte saudável</description>
    <item>
      <title>Ibovespa fecha em alta com fluxo estrangeiro</title>
      <link>https://feeds.example.com/valid-article</link>
      <description>Mercado acionário recebe investidores.</description>
      <pubDate>Sun, 13 Dec 2026 12:00:00 GMT</pubDate>
    </item>
  </channel>
</rss>"#;
    let documents = vec![
        FeedDocument::success(valid_url, valid_rss),
        FeedDocument::success(
            "https://feeds.example.com/malformed.rss",
            "<rss><channel><item>faltando fechamentos",
        ),
        FeedDocument::failure(
            "https://feeds.example.com/unavailable.rss",
            "HttpStatusError: 503",
        ),
    ];

    let batch = ingest_feed_documents(&config, &settings(), now, &documents);

    assert_eq!(batch.articles.len(), 1);
    assert_eq!(
        batch.metrics,
        IngestionMetrics {
            items_in_window: 1,
            items_dropped_age: 0,
            items_dropped_relevance: 0,
        }
    );
    assert_eq!(batch.health.len(), 4);
    assert!(batch.health[0].ok);
    assert_eq!(batch.health[0].count, 1);
    assert!(!batch.health[1].ok);
    assert!(batch.health[1].error.starts_with("FeedParseError:"));
    assert_eq!(batch.health[2].error, "no document supplied");
    assert_eq!(batch.health[3].error, "HttpStatusError: 503");
}

#[tokio::test]
async fn ingestion_enrichment_and_persistence_record_runs_and_counters() {
    let pool = init_pool("sqlite::memory:")
        .await
        .expect("in-memory database");
    let now = utc("2026-12-13T18:00:00Z");
    let started_at = utc("2026-12-13T18:00:00Z");
    let finished_at = utc("2026-12-13T18:00:05Z");
    let config = config(vec![
        source(
            "InfoMoney",
            INFO_MONEY_URL,
            RegionCode::Br,
            TopicCode::EconomicsAndFinance,
        ),
        source(
            "TechCrunch",
            TECH_CRUNCH_URL,
            RegionCode::Us,
            TopicCode::EconomicsAndFinance,
        ),
    ]);
    let infomoney = r#"<?xml version="1.0" encoding="UTF-8"?>
<rss version="2.0">
  <channel>
    <title>InfoMoney</title>
    <link>https://feeds.example.com/infomoney</link>
    <description>Mercado financeiro</description>
    <item>
      <title>Copom reduz Selic e PETR4 lidera ganhos na B3</title>
      <link>https://feeds.example.com/persist-selic</link>
      <description>Bolsas brasileiras fecharam em alta após decisão de juros.</description>
      <pubDate>Sun, 13 Dec 2026 12:00:00 GMT</pubDate>
    </item>
    <item>
      <title>Celebridade do futebol causa polêmica</title>
      <link>https://feeds.example.com/persist-offtopic</link>
      <description>Famoso comentou o assunto nas redes sociais.</description>
      <pubDate>Sun, 13 Dec 2026 12:00:00 GMT</pubDate>
    </item>
    <item>
      <title>Notícia antiga sobre mercado</title>
      <link>https://feeds.example.com/persist-old</link>
      <description>Conteúdo descartado pela janela de três dias.</description>
      <pubDate>Wed, 09 Dec 2026 12:00:00 GMT</pubDate>
    </item>
  </channel>
</rss>"#;
    let documents = vec![
        FeedDocument::success(INFO_MONEY_URL, infomoney),
        FeedDocument::success(TECH_CRUNCH_URL, ATOM_FIXTURE),
    ];
    let runtime_settings = settings();

    let batch = ingest_feed_documents(&config, &runtime_settings, now, &documents);
    assert_eq!(batch.articles.len(), 3);
    assert_eq!(batch.metrics.items_in_window, 3);
    assert_eq!(batch.metrics.items_dropped_age, 1);

    let outcome = persist_ingestion_batch(&pool, &runtime_settings, batch, started_at, finished_at)
        .await
        .expect("ingestion batch must persist");

    assert_eq!(outcome.run.status, "ok");
    assert_eq!(outcome.run.detail, "feeds ok 2/2");
    assert_eq!(outcome.run.started_at, started_at);
    assert_eq!(outcome.run.finished_at, Some(finished_at));
    assert_eq!(outcome.run.fetched, 3);
    assert_eq!(outcome.run.inserted, 3);
    assert_eq!(outcome.run.items_in_window, 3);
    assert_eq!(outcome.run.items_dropped_age, 1);
    assert_eq!(outcome.run.items_dropped_relevance, 1);
    assert_eq!(outcome.newly_inserted, 3);
    assert_eq!(outcome.articles.len(), 3);
    assert_eq!(
        outcome
            .articles
            .iter()
            .filter(|article| !article.on_topic)
            .count(),
        1
    );
    assert_eq!(outcome.clusters.len(), 3);

    let persisted = repo::count_articles(&pool)
        .await
        .expect("persisted article count");
    assert_eq!(persisted, 3);

    let clusters = repo::query_story_clusters(&pool, None, None, 10)
        .await
        .expect("persisted story clusters");
    assert_eq!(clusters.len(), outcome.clusters.len());
    let stored_run = repo::last_ingestion_run(&pool)
        .await
        .expect("persisted ingestion run")
        .expect("one ingestion run");
    assert_eq!(stored_run.id, outcome.run.id);
    assert_eq!(stored_run.items_in_window, 3);
    assert_eq!(stored_run.items_dropped_age, 1);
    assert_eq!(stored_run.items_dropped_relevance, 1);
}
