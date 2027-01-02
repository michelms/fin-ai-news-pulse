//! Pure editorial admin logic shared by the Worker handlers and unit tests.

use fin_ai_news_pulse_core::{
    ai::{editorial::EditionType, style_memory::learn_from_edit},
    dto::{EditorialEditRequest, FeedbackCreateRequest},
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EditPlan {
    pub edition: EditionType,
    pub learned_rules: Vec<String>,
    pub feedback_note: Option<String>,
}

pub fn parse_edit_edition(raw: &str) -> Result<EditionType, String> {
    raw.trim().parse::<EditionType>()
}

/// Decide which style rules to learn and whether to record a feedback note for
/// an author edit, mirroring the native Axum handler.
pub fn plan_edit(
    edition: EditionType,
    previous_body: Option<&str>,
    payload: &EditorialEditRequest,
) -> EditPlan {
    let learned_rules = if payload.learn {
        previous_body
            .filter(|body| !body.is_empty())
            .map(|previous| learn_from_edit(previous, &payload.body_markdown).rules)
            .unwrap_or_default()
    } else {
        Vec::new()
    };
    let feedback_note = payload
        .feedback_note
        .as_deref()
        .map(str::trim)
        .filter(|note| !note.is_empty())
        .map(str::to_owned);
    EditPlan {
        edition,
        learned_rules,
        feedback_note,
    }
}

/// Normalize a feedback request exactly like the native repository/handler:
/// blank edition types apply to `ALL` and notes are trimmed.
pub fn feedback_target(payload: &FeedbackCreateRequest) -> (String, String) {
    let edition_type = payload.edition_type.trim();
    let edition_type = if edition_type.is_empty() {
        "ALL"
    } else {
        edition_type
    };
    (
        edition_type.to_owned(),
        payload.feedback_note.trim().to_owned(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn edit_payload(body: &str) -> EditorialEditRequest {
        EditorialEditRequest {
            edition_type: " Morning Call ".to_owned(),
            edition_date: "02/01/2027".to_owned(),
            headline: "Morning Call editada".to_owned(),
            body_markdown: body.to_owned(),
            feedback_note: Some("  Manter tom autoral.  ".to_owned()),
            learn: true,
        }
    }

    #[test]
    fn edit_plan_learns_style_rules_and_keeps_feedback_note() {
        let previous = format!("## Brasil em Foco\n{}", "- item\n".repeat(80));
        let edited = format!(
            "## Brasil em Foco\n{}\n## Seção do Autor\n{}",
            "- item curto\n".repeat(2),
            "Contexto adicional escrito pelo autor com vocabulário próprio e escolhas editoriais \
             que precisam ser preservadas no rascunho final da coluna."
        );
        let payload = edit_payload(&edited);
        let edition = parse_edit_edition(&payload.edition_type).expect("valid edition");
        let plan = plan_edit(edition, Some(&previous), &payload);

        assert_eq!(plan.edition, EditionType::MorningCall);
        assert!(!plan.learned_rules.is_empty());
        assert!(
            plan.learned_rules
                .iter()
                .any(|rule| rule.contains("Seção do Autor"))
        );
        assert_eq!(plan.feedback_note.as_deref(), Some("Manter tom autoral."));
    }

    #[test]
    fn edit_plan_respects_learn_flag_and_short_edits() {
        let previous = format!("## Brasil em Foco\n{}", "- item\n".repeat(80));
        let edited = format!(
            "## Brasil em Foco\n{}\n{}",
            "- item\n".repeat(40),
            "Contexto adicional suficientemente longo para comparação editorial."
        );

        let mut payload = edit_payload(&edited);
        payload.learn = false;
        payload.feedback_note = Some("   ".to_owned());
        let plan = plan_edit(EditionType::MorningCall, Some(&previous), &payload);
        assert!(plan.learned_rules.is_empty());
        assert!(plan.feedback_note.is_none());

        let mut short_payload = edit_payload("edição curta");
        short_payload.learn = true;
        let plan = plan_edit(EditionType::ClosingBell, Some(&previous), &short_payload);
        assert!(plan.learned_rules.is_empty());
    }

    #[test]
    fn invalid_edition_is_rejected() {
        assert!(parse_edit_edition("Midday").is_err());
        assert_eq!(
            parse_edit_edition(" Closing Bell ").expect("valid edition"),
            EditionType::ClosingBell
        );
    }

    #[test]
    fn feedback_target_defaults_to_all_and_trims_note() {
        let (edition, note) = feedback_target(&FeedbackCreateRequest {
            feedback_note: "  Evitar jargão.  ".to_owned(),
            edition_type: "   ".to_owned(),
        });
        assert_eq!(edition, "ALL");
        assert_eq!(note, "Evitar jargão.");

        let (edition, note) = feedback_target(&FeedbackCreateRequest {
            feedback_note: "Focar Brasil".to_owned(),
            edition_type: " Morning Call ".to_owned(),
        });
        assert_eq!(edition, "Morning Call");
        assert_eq!(note, "Focar Brasil");
    }
}
