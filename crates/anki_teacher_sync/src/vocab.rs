//! Builds the rows of the Vocabulary Doc from the target deck (claude_teacher.md §2.3, §2.4).

use anki_core::anki::{CardInfo, NoteInfo, invoke};
use anki_core::mastery::calculate_mastery_score;
use anki_core::utils::html_to_text;
use chrono::{DateTime, Local, NaiveDate};
use reqwest::blocking::Client;
use serde::Serialize;
use serde_json::json;
use std::cmp::Reverse;
use std::collections::HashMap;
use std::error::Error;

/// Below this score a word is weak; the same value as the `sync` tool's MASTERY_THRESHOLD.
const WEAK_SCORE: f64 = 30.0;
const MEDIUM_SCORE: f64 = 70.0;
const RECENT_DAYS: i64 = 14;
const MANY_LAPSES: i64 = 3;

/// Declared from most to least urgent, so sorting puts `High` first.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Priority {
    High,
    Medium,
    Low,
}

/// One row of the Doc. The field names are the ones `updateVocabulary_` in gas/Code.js reads.
#[derive(Debug, Serialize)]
pub struct VocabItem {
    pub note_id: i64,
    pub expression: String,
    pub meaning: String,
    /// "" when the word has no generated example; the web app shows it as "-".
    pub example: String,
    pub score: i64,
    pub lapses: i64,
    /// YYYY-MM-DD, local time.
    pub added: String,
    pub priority: Priority,
}

/// Reads `deck` through AnkiConnect and returns its notes as rows, most urgent
/// first, at most `max_items` of them.
pub fn collect(
    client: &Client,
    deck: &str,
    max_items: usize,
    meaning_max_chars: usize,
) -> Result<Vec<VocabItem>, Box<dyn Error>> {
    let card_ids: Vec<i64> = invoke(client, "findCards", json!({ "query": deck_query(deck) }))?;
    if card_ids.is_empty() {
        // Most likely a typo in `deck`; refuse rather than blank the Doc.
        return Err(format!("deck \"{deck}\" has no cards; check `deck` in the config").into());
    }
    let cards: Vec<CardInfo> = invoke(client, "cardsInfo", json!({ "cards": card_ids }))?;

    let mut note_ids: Vec<i64> = cards.iter().map(|c| c.note).collect();
    note_ids.sort_unstable();
    note_ids.dedup();
    let notes: Vec<NoteInfo> = invoke(client, "notesInfo", json!({ "notes": note_ids }))?;

    let examples = fetch_examples(client, deck).unwrap_or_else(|e| {
        eprintln!("warning: could not read example sentences, sending none: {e}");
        HashMap::new()
    });

    Ok(build_items(
        &cards,
        &notes,
        &examples,
        Local::now().date_naive(),
        max_items,
        meaning_max_chars,
    ))
}

fn deck_query(deck: &str) -> String {
    format!("deck:\"{deck}\"")
}

/// English example sentences that the `sync` tool generated, keyed by source note ID.
/// They are Basic notes in "<deck>-output" tagged `source_note_<id>`, with the English
/// on the back. When a word has several, the newest wins.
fn fetch_examples(client: &Client, deck: &str) -> Result<HashMap<i64, String>, Box<dyn Error>> {
    let query = deck_query(&format!("{deck}-output"));
    let note_ids: Vec<i64> = invoke(client, "findNotes", json!({ "query": query }))?;
    if note_ids.is_empty() {
        return Ok(HashMap::new());
    }
    let mut notes: Vec<NoteInfo> = invoke(client, "notesInfo", json!({ "notes": note_ids }))?;
    // Oldest first, so a newer example overwrites an older one below.
    notes.sort_unstable_by_key(|n| n.note_id);

    let mut examples = HashMap::new();
    for note in &notes {
        let source = note
            .tags
            .iter()
            .find_map(|tag| tag.strip_prefix("source_note_")?.parse::<i64>().ok());
        let english = html_to_text(note.field(&["Back", "裏面"]).unwrap_or_default());
        if let Some(source) = source
            && !english.is_empty()
        {
            examples.insert(source, english);
        }
    }
    Ok(examples)
}

pub fn build_items(
    cards: &[CardInfo],
    notes: &[NoteInfo],
    examples: &HashMap<i64, String>,
    today: NaiveDate,
    max_items: usize,
    meaning_max_chars: usize,
) -> Vec<VocabItem> {
    // Per note: the best score and the most lapses over its cards.
    let mut stats: HashMap<i64, (f64, i64)> = HashMap::new();
    for card in cards {
        let (score, lapses) = stats.entry(card.note).or_insert((0.0, 0));
        *score = score.max(calculate_mastery_score(card.interval));
        *lapses = (*lapses).max(card.lapses);
    }

    let mut items: Vec<VocabItem> = notes
        .iter()
        .filter_map(|note| {
            let (raw_word, raw_meaning) = note.raw_word_and_meaning();
            let expression = html_to_text(raw_word);
            if expression.is_empty() {
                return None;
            }
            let &(score, lapses) = stats.get(&note.note_id)?;
            let added = added_date(note.note_id)?;
            Some(VocabItem {
                note_id: note.note_id,
                expression,
                meaning: truncate_chars(&html_to_text(raw_meaning), meaning_max_chars),
                example: examples.get(&note.note_id).cloned().unwrap_or_default(),
                score: score.round() as i64,
                lapses,
                added: added.format("%Y-%m-%d").to_string(),
                priority: priority(score, lapses, (today - added).num_days()),
            })
        })
        .collect();

    // Most urgent first; within a priority, newest first (note IDs are creation times).
    items.sort_by_key(|item| (item.priority, Reverse(item.note_id)));
    items.truncate(max_items);
    items
}

/// The rules of claude_teacher.md §2.4. `age_days` is how many days ago the note was added.
pub fn priority(score: f64, lapses: i64, age_days: i64) -> Priority {
    if age_days <= RECENT_DAYS || lapses >= MANY_LAPSES || score < WEAK_SCORE {
        Priority::High
    } else if score < MEDIUM_SCORE {
        Priority::Medium
    } else {
        Priority::Low
    }
}

/// Anki note IDs are creation times in epoch milliseconds.
fn added_date(note_id: i64) -> Option<NaiveDate> {
    DateTime::from_timestamp_millis(note_id).map(|t| t.with_timezone(&Local).date_naive())
}

/// Cuts `text` to at most `max` characters, ending in "…" when it cuts. 0 means no limit.
fn truncate_chars(text: &str, max: usize) -> String {
    if max == 0 || text.chars().count() <= max {
        return text.to_string();
    }
    let kept: String = text.chars().take(max - 1).collect();
    format!("{}…", kept.trim_end())
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    /// Note ID (epoch millis) for local noon on the given day, so the added date
    /// doesn't depend on the machine's time zone.
    fn note_id(y: i32, m: u32, d: u32) -> i64 {
        Local
            .with_ymd_and_hms(y, m, d, 12, 0, 0)
            .unwrap()
            .timestamp_millis()
    }

    fn card(note: i64, interval: i64, lapses: i64) -> CardInfo {
        serde_json::from_value(json!({
            "cardId": note + interval, "note": note, "interval": interval, "lapses": lapses
        }))
        .unwrap()
    }

    fn note(id: i64, word: &str, meaning: &str) -> NoteInfo {
        serde_json::from_value(json!({
            "noteId": id,
            "fields": {
                "表面": { "value": word, "order": 0 },
                "裏面": { "value": meaning, "order": 1 }
            }
        }))
        .unwrap()
    }

    fn today() -> NaiveDate {
        NaiveDate::from_ymd_opt(2026, 12, 12).unwrap()
    }

    #[test]
    fn priority_follows_the_rules_in_order() {
        assert_eq!(
            priority(90.0, 0, 14),
            Priority::High,
            "added within 14 days"
        );
        assert_eq!(priority(90.0, 3, 100), Priority::High, "3+ lapses");
        assert_eq!(priority(29.9, 0, 100), Priority::High, "weak score");
        assert_eq!(priority(30.0, 0, 100), Priority::Medium);
        assert_eq!(priority(69.9, 2, 15), Priority::Medium);
        assert_eq!(priority(70.0, 0, 100), Priority::Low);
    }

    #[test]
    fn a_note_takes_its_best_score_and_most_lapses() {
        let id = note_id(2026, 1, 1);
        // interval 365 scores 100, interval 0 scores 0.
        let cards = [card(id, 0, 4), card(id, 365, 1)];
        let items = build_items(
            &cards,
            &[note(id, "otter", "カワウソ")],
            &HashMap::new(),
            today(),
            10,
            0,
        );
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].score, 100);
        assert_eq!(items[0].lapses, 4);
        assert_eq!(items[0].priority, Priority::High);
        assert_eq!(items[0].added, "2026-01-01");
    }

    #[test]
    fn fields_become_plain_text_and_meanings_are_cut() {
        let id = note_id(2026, 1, 1);
        let meaning = "<div>瓶&nbsp;／</div><div>不快感を与える</div>";
        let items = build_items(
            &[card(id, 365, 0)],
            &[note(id, "<b>jar</b>", meaning)],
            &HashMap::new(),
            today(),
            10,
            6,
        );
        assert_eq!(items[0].expression, "jar");
        assert_eq!(items[0].meaning, "瓶 ／ 不…");
    }

    #[test]
    fn rows_are_sorted_by_priority_then_newest_and_capped() {
        let old_low = note_id(2025, 1, 1);
        let old_high = note_id(2025, 6, 1);
        let new_high = note_id(2026, 12, 10);
        let medium = note_id(2025, 3, 1);
        let cards = [
            card(old_low, 365, 0),
            card(old_high, 0, 0),
            card(new_high, 365, 0),
            card(medium, 20, 0),
        ];
        let notes = [
            note(old_low, "a", ""),
            note(old_high, "b", ""),
            note(new_high, "c", ""),
            note(medium, "d", ""),
        ];
        let items = build_items(&cards, &notes, &HashMap::new(), today(), 3, 0);
        let order: Vec<&str> = items.iter().map(|i| i.expression.as_str()).collect();
        assert_eq!(order, ["c", "b", "d"]);
    }

    #[test]
    fn examples_attach_and_empty_words_are_skipped() {
        let with_example = note_id(2026, 1, 1);
        let empty = note_id(2026, 1, 2);
        let examples = HashMap::from([(with_example, "I saw an otter.".to_string())]);
        let cards = [card(with_example, 1, 0), card(empty, 1, 0)];
        let notes = [note(with_example, "otter", ""), note(empty, "<br>", "x")];
        let items = build_items(&cards, &notes, &examples, today(), 10, 0);
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].example, "I saw an otter.");
    }

    #[test]
    fn truncation_counts_characters_not_bytes() {
        assert_eq!(truncate_chars("カワウソ", 4), "カワウソ");
        assert_eq!(truncate_chars("カワウソです", 4), "カワウ…");
        assert_eq!(truncate_chars("long text", 0), "long text");
    }
}
