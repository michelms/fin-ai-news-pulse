//! Style memory distilled from the author's own edits.
//!
//! Manual feedback notes have always been persisted. This module adds the
//! second, richer signal: the diff between the machine draft and the version
//! the author actually shipped. Only concrete, checkable rules are emitted.

use crate::domain::text::normalize;
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EditLearning {
    pub rules: Vec<String>,
    pub length_ratio: f64,
    pub sections_added: Vec<String>,
    pub sections_removed: Vec<String>,
    pub bullet_delta: i64,
}

impl Default for EditLearning {
    fn default() -> Self {
        Self {
            rules: Vec::new(),
            length_ratio: 1.0,
            sections_added: Vec::new(),
            sections_removed: Vec::new(),
            bullet_delta: 0,
        }
    }
}

fn headings(text: &str) -> BTreeSet<String> {
    text.lines()
        .filter_map(|line| {
            let level = line.bytes().take_while(|byte| *byte == b'#').count();
            if !(1..=6).contains(&level) {
                return None;
            }
            let title = line[level..].trim();
            if title.is_empty() {
                None
            } else {
                Some(title.to_owned())
            }
        })
        .collect()
}

fn word_count(text: &str) -> i64 {
    i64::try_from(text.split_whitespace().count()).unwrap_or(i64::MAX)
}

fn bullet_count(text: &str) -> i64 {
    i64::try_from(
        text.lines()
            .filter(|line| {
                let trimmed = line.trim_start();
                trimmed.starts_with("- ") || trimmed.starts_with("* ")
            })
            .count(),
    )
    .unwrap_or(i64::MAX)
}

fn sentence_word_counts(text: &str) -> Vec<i64> {
    let mut sentences = Vec::new();
    let mut current = String::new();
    for character in text.chars() {
        current.push(character);
        if matches!(character, '.' | '!' | '?') {
            let sentence = current.trim();
            if !sentence.is_empty() {
                sentences.push(word_count(sentence));
            }
            current.clear();
        }
    }
    let tail = current.trim();
    if !tail.is_empty() {
        sentences.push(word_count(tail));
    }
    sentences
}

fn average_sentence_words(text: &str) -> f64 {
    let counts = sentence_word_counts(text);
    if counts.is_empty() {
        return 0.0;
    }
    let total: i64 = counts.iter().sum();
    total as f64 / counts.len() as f64
}

fn long_tokens(text: &str) -> BTreeSet<String> {
    normalize(text)
        .split(|character: char| !character.is_ascii_alphabetic())
        .filter(|token| token.len() >= 5)
        .map(str::to_owned)
        .collect()
}

fn round3(value: f64) -> f64 {
    (value * 1000.0).round() / 1000.0
}

/// Derive style rules by comparing a generated draft with the author's edit.
///
/// Edits shorter than 200 characters are treated as placeholders and never
/// influence the learned style memory, mirroring the Python implementation.
#[must_use]
pub fn learn_from_edit(draft_body: &str, edited_body: &str) -> EditLearning {
    let mut learning = EditLearning::default();
    if edited_body.trim().is_empty() || edited_body.trim().chars().count() < 200 {
        return learning;
    }

    let draft_words = word_count(draft_body);
    let edited_words = word_count(edited_body);
    let ratio = if draft_words == 0 {
        1.0
    } else {
        edited_words as f64 / draft_words as f64
    };
    learning.length_ratio = round3(ratio);

    let draft_headings = headings(draft_body);
    let edited_headings = headings(edited_body);
    learning.sections_added = edited_headings
        .difference(&draft_headings)
        .cloned()
        .collect();
    learning.sections_removed = draft_headings
        .difference(&edited_headings)
        .cloned()
        .collect();
    learning.bullet_delta = bullet_count(edited_body) - bullet_count(draft_body);

    let mut rules = Vec::new();

    if ratio < 0.7 {
        rules.push(format!(
            "Encurtar o texto: a versão editada do autor foi {}% mais curta que o rascunho. \
             Máximo 3 paragrafos por seção.",
            ((1.0 - ratio) * 100.0) as i64
        ));
    } else if ratio > 1.35 {
        rules.push(format!(
            "Aprofundar: a versão editada do autor foi {}% mais longa. Incluir mais contexto e números.",
            ((ratio - 1.0) * 100.0) as i64
        ));
    }

    if learning.bullet_delta >= 2 {
        rules.push(format!(
            "Preferir listas com mais itens curtos (o autor adicionou {} bullets).",
            learning.bullet_delta
        ));
    } else if learning.bullet_delta <= -2 {
        rules.push(format!(
            "Reduzir a densidade de bullets (o autor removeu {} bullets).",
            learning.bullet_delta.abs()
        ));
    }

    if !learning.sections_added.is_empty() {
        rules.push(format!(
            "Sempre incluir as seções: {}.",
            learning
                .sections_added
                .iter()
                .take(4)
                .cloned()
                .collect::<Vec<_>>()
                .join(", ")
        ));
    }
    if !learning.sections_removed.is_empty() {
        rules.push(format!(
            "Evitar as seções: {} (removidas pelo autor).",
            learning
                .sections_removed
                .iter()
                .take(4)
                .cloned()
                .collect::<Vec<_>>()
                .join(", ")
        ));
    }

    let draft_sentence = average_sentence_words(draft_body);
    let edited_sentence = average_sentence_words(edited_body);
    if edited_sentence > 0.0 && draft_sentence > 0.0 {
        if edited_sentence < draft_sentence * 0.7 {
            rules.push(format!(
                "Frases mais curtas: média de {edited_sentence:.0} palavras por frase."
            ));
        } else if edited_sentence > draft_sentence * 1.4 {
            rules.push(format!(
                "Frases mais longas e argumentativas: média de {edited_sentence:.0} palavras por frase."
            ));
        }
    }

    let novel: Vec<String> = long_tokens(edited_body)
        .difference(&long_tokens(draft_body))
        .cloned()
        .collect();
    if novel.len() >= 3 {
        rules.push(format!(
            "Vocabulário preferido pelo autor (priorizar): {}.",
            novel.iter().take(8).cloned().collect::<Vec<_>>().join(", ")
        ));
    }

    learning.rules = rules;
    learning
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn short_and_empty_edits_learn_nothing() {
        assert!(learn_from_edit("draft", "").rules.is_empty());
        assert!(learn_from_edit("draft", "too short").rules.is_empty());
    }

    #[test]
    fn shorter_edit_produces_length_and_bullet_rules() {
        let draft = format!("## Brasil em Foco\n{}", "- item\n".repeat(80));
        let edited = format!(
            "## Brasil em Foco\n{}\n{}",
            "- item curto\n".repeat(2),
            "Novo vocabulário consistente aparece aqui para gerar a regra de vocabulário preferido \
             do autor com termos distintos e escolhas editoriais próprias que precisam ser \
             preservadas no rascunho final."
        );
        assert!(edited.chars().count() >= 200);
        let learning = learn_from_edit(&draft, &edited);
        assert!(learning.length_ratio < 0.7);
        assert!(
            learning
                .rules
                .iter()
                .any(|rule| rule.starts_with("Encurtar o texto"))
        );
        assert!(
            learning
                .rules
                .iter()
                .any(|rule| rule.contains("Reduzir a densidade de bullets"))
        );
    }
}
