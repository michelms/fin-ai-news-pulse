"""Style memory that learns from the author's own edits.

The project already stored manual feedback notes. What was missing was the
other, richer signal: the diff between the machine draft and the version the
author actually shipped. This module extracts concrete, checkable rules from
that diff - preferred length, section usage, bullet density, vocabulary - and
turns them into prompt-ready instructions.
"""

from __future__ import annotations

import re
from dataclasses import dataclass, field

from src.core.text import normalize

_HEADING_RE = re.compile(r"^#{1,6}\s*(.+)$", re.MULTILINE)
_BULLET_RE = re.compile(r"^\s*[-*]\s+", re.MULTILINE)
_SENTENCE_RE = re.compile(r"[^.!?\n]+[.!?]")


@dataclass
class EditLearning:
    """Rules learned from a single author edit."""

    rules: list[str] = field(default_factory=list)
    length_ratio: float = 1.0
    sections_added: list[str] = field(default_factory=list)
    sections_removed: list[str] = field(default_factory=list)
    bullet_delta: int = 0

    def as_dict(self) -> dict[str, object]:
        return {
            "rules": list(self.rules),
            "length_ratio": round(self.length_ratio, 3),
            "sections_added": list(self.sections_added),
            "sections_removed": list(self.sections_removed),
            "bullet_delta": self.bullet_delta,
        }


def _headings(text: str) -> list[str]:
    """Section headings, kept in their original casing for readable rules."""
    return [h.strip() for h in _HEADING_RE.findall(text or "")]


def _words(text: str) -> int:
    return len((text or "").split())


def _avg_sentence_words(text: str) -> float:
    sentences = [s for s in _SENTENCE_RE.findall(text or "") if s.strip()]
    if not sentences:
        return 0.0
    return sum(len(s.split()) for s in sentences) / len(sentences)


def learn_from_edit(draft_body: str, edited_body: str) -> EditLearning:
    """Derive style rules by comparing the generated draft with the author's edit."""
    draft_body = draft_body or ""
    edited_body = edited_body or ""

    learning = EditLearning()
    if not edited_body.strip():
        return learning

    # A very short edit is almost always a placeholder or a test string, not a
    # real authorial revision. Learning style from it would poison the memory.
    if len(edited_body.strip()) < 200:
        return learning

    draft_words = _words(draft_body)
    edited_words = _words(edited_body)
    ratio = (edited_words / draft_words) if draft_words else 1.0
    learning.length_ratio = round(ratio, 3)

    draft_headings = set(_headings(draft_body))
    edited_headings = set(_headings(edited_body))
    added = sorted(edited_headings - draft_headings)
    removed = sorted(draft_headings - edited_headings)
    learning.sections_added = added
    learning.sections_removed = removed

    draft_bullets = len(_BULLET_RE.findall(draft_body))
    edited_bullets = len(_BULLET_RE.findall(edited_body))
    learning.bullet_delta = edited_bullets - draft_bullets

    rules: list[str] = []

    if ratio and ratio < 0.7:
        rules.append(
            "Encurtar o texto: a versão editada do autor foi "
            f"{int((1 - ratio) * 100)}% mais curta que o rascunho. Máximo 3 paragrafos por seção."
        )
    elif ratio and ratio > 1.35:
        rules.append(
            "Aprofundar: a versão editada do autor foi "
            f"{int((ratio - 1) * 100)}% mais longa. Incluir mais contexto e números."
        )

    if learning.bullet_delta >= 2:
        rules.append(
            f"Preferir listas com mais itens curtos (o autor adicionou {learning.bullet_delta} bullets)."
        )
    elif learning.bullet_delta <= -2:
        rules.append(
            f"Reduzir a densidade de bullets (o autor removeu {abs(learning.bullet_delta)} bullets)."
        )

    if added:
        rules.append("Sempre incluir as seções: " + ", ".join(added[:4]) + ".")
    if removed:
        rules.append(
            "Evitar as seções: " + ", ".join(removed[:4]) + " (removidas pelo autor)."
        )

    draft_sentence = _avg_sentence_words(draft_body)
    edited_sentence = _avg_sentence_words(edited_body)
    if edited_sentence and draft_sentence and edited_sentence < draft_sentence * 0.7:
        rules.append(
            "Frases mais curtas: média de "
            f"{edited_sentence:.0f} palavras por frase."
        )
    elif edited_sentence and draft_sentence and edited_sentence > draft_sentence * 1.4:
        rules.append(
            "Frases mais longas e argumentativas: média de "
            f"{edited_sentence:.0f} palavras por frase."
        )

    # Vocabulary the author introduced that the model never used.
    draft_norm = normalize(draft_body)
    edited_norm = normalize(edited_body)
    draft_tokens = set(re.findall(r"[a-z]{5,}", draft_norm))
    edited_tokens = set(re.findall(r"[a-z]{5,}", edited_norm))
    novel = sorted(edited_tokens - draft_tokens)
    if len(novel) >= 3:
        rules.append(
            "Vocabulário preferido pelo autor (priorizar): "
            + ", ".join(novel[:8])
            + "."
        )

    learning.rules = rules
    return learning


def merge_rules(
    explicit_notes: list[str], learned: list[EditLearning], limit: int = 12
) -> list[str]:
    """Merge manual notes and learned rules into one prioritised rule list."""
    merged: list[str] = []
    seen: set[str] = set()

    for learning in learned:
        for rule in learning.rules:
            key = rule.lower()[:60]
            if key not in seen:
                seen.add(key)
                merged.append(rule)

    for note in explicit_notes:
        key = note.strip().lower()[:60]
        if key and key not in seen:
            seen.add(key)
            merged.append(note.strip())

    return merged[:limit]
