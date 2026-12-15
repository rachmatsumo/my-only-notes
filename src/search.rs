use crate::model::{self, NotebookStore};
use crate::richtext;

#[derive(Debug, Clone)]
pub struct SearchHit {
    pub book_id: String,
    pub book_name: String,
    pub section_id: String,
    pub section_name: String,
    pub page_id: String,
    pub page_title: String,
    pub locked: bool,
    pub score: i32,
    pub match_count: usize,
    /// Context snippet taken from around the best match in the note body (or title).
    pub snippet: String,
    /// Character offset of the first keyword match inside raw `page.body` (for cursor jump).
    pub first_match_char: Option<usize>,
}

/// Cleans HTML tags and common Markdown formatting symbols so deep text search matches
/// words cleanly even when wrapped in `<b>...</b>` or `**...**`.
pub fn searchable_plain_text(body: &str, is_html: bool) -> String {
    let base = if is_html || richtext::looks_like_html(body) {
        model::html_to_text(body)
    } else {
        body.to_string()
    };
    base.replace("**", "")
        .replace("~~", "")
        .replace("<u>", "")
        .replace("</u>", "")
        .replace("<mark>", "")
        .replace("</mark>", "")
        .replace('`', "")
}

/// Runs a deep, 100% local full-text search across every Book, Section, Page title,
/// Page body (including HTML & Markdown notes and currently unlocked encrypted notes),
/// and Reminder messages.
pub fn deep_search(
    store: &NotebookStore,
    unlocked_ids: &std::collections::HashMap<String, String>,
    raw_query: &str,
) -> Vec<SearchHit> {
    let q_trim = raw_query.trim();
    if q_trim.is_empty() {
        return Vec::new();
    }
    let q_lower = q_trim.to_lowercase();
    let terms: Vec<&str> = q_lower
        .split_whitespace()
        .filter(|t| !t.is_empty())
        .collect();
    if terms.is_empty() {
        return Vec::new();
    }

    let mut hits = Vec::new();

    for book in &store.books {
        let book_l = book.name.to_lowercase();
        for sec in &book.sections {
            let sec_l = sec.name.to_lowercase();
            for page in &sec.pages {
                let is_unlocked = unlocked_ids.contains_key(&page.id);
                let raw_body = if page.locked {
                    if is_unlocked {
                        page.plain.as_deref().unwrap_or("")
                    } else {
                        ""
                    }
                } else {
                    &page.body
                };

                let clean_body = searchable_plain_text(raw_body, page.is_html);
                let title_l = page.title.to_lowercase();
                let body_l = clean_body.to_lowercase();
                let rem_l = page
                    .reminder
                    .as_ref()
                    .map(|r| r.note.to_lowercase())
                    .unwrap_or_default();
                let meta_display: String = page
                    .meta
                    .iter()
                    .filter(|m| !m.key.trim().is_empty() && !m.value.trim().is_empty())
                    .map(|m| format!("{}: {}", m.key.trim(), m.value.trim()))
                    .collect::<Vec<_>>()
                    .join(" • ");
                let meta_l = meta_display.to_lowercase();

                let mut matched_terms = 0usize;
                let mut total_occurrences = 0usize;
                let mut body_matched_any = false;
                let mut meta_matched_any = false;
                let mut score = 0i32;

                // Exact full phrase bonus
                if title_l.contains(&q_lower) {
                    score += 45;
                }
                if body_l.contains(&q_lower) {
                    score += 30;
                }
                if !meta_l.is_empty() && meta_l.contains(&q_lower) {
                    score += 28;
                }

                for term in &terms {
                    let in_title = title_l.matches(term).count();
                    let in_body = body_l.matches(term).count();
                    let in_page_meta = meta_l.matches(term).count();
                    let in_container = book_l.matches(term).count()
                        + sec_l.matches(term).count()
                        + rem_l.matches(term).count();

                    if in_body > 0 {
                        body_matched_any = true;
                    }
                    if in_page_meta > 0 {
                        meta_matched_any = true;
                    }

                    if in_title + in_body + in_page_meta + in_container > 0 {
                        matched_terms += 1;
                        total_occurrences += in_title + in_body + in_page_meta;
                        score += (in_title as i32) * 14
                            + (in_body.min(10) as i32) * 6
                            + (in_page_meta.min(5) as i32) * 10
                            + (in_container.min(3) as i32) * 4;
                    }
                }

                // Require at least one matching term (OR semantics) so multi-word queries never
                // come back empty just because one word is missing; ranking (score) pushes notes
                // that match every term to the top instead of hiding partial matches entirely.
                if matched_terms == 0 {
                    continue;
                }
                if matched_terms == terms.len() {
                    score += 20;
                }

                let snippet = if !body_matched_any && meta_matched_any {
                    extract_best_snippet(&meta_display, &q_lower, &terms)
                } else {
                    extract_best_snippet(&clean_body, &q_lower, &terms)
                };
                let first_match_char = find_first_char_match(raw_body, &q_lower, &terms);

                hits.push(SearchHit {
                    book_id: book.id.clone(),
                    book_name: book.name.clone(),
                    section_id: sec.id.clone(),
                    section_name: sec.name.clone(),
                    page_id: page.id.clone(),
                    page_title: if page.title.trim().is_empty() {
                        "(Tanpa judul)".to_string()
                    } else {
                        page.title.clone()
                    },
                    locked: page.locked && !is_unlocked,
                    score,
                    match_count: total_occurrences.max(matched_terms),
                    snippet,
                    first_match_char,
                });
            }
        }
    }

    hits.sort_by(|a, b| {
        b.score
            .cmp(&a.score)
            .then_with(|| b.match_count.cmp(&a.match_count))
            .then_with(|| a.page_title.cmp(&b.page_title))
    });
    hits
}

/// Finds all character indices where any query term (or full phrase) occurs inside `body`.
pub fn find_all_char_matches(body: &str, raw_query: &str) -> Vec<(usize, usize)> {
    let q_lower = raw_query.trim().to_lowercase();
    if q_lower.is_empty() {
        return Vec::new();
    }
    let body_lower = body.to_lowercase();
    // Map byte offsets of body_lower to char offsets safely
    let mut results = Vec::new();
    let needle = if body_lower.contains(&q_lower) {
        q_lower.as_str()
    } else if let Some(first) = q_lower.split_whitespace().next() {
        first
    } else {
        return results;
    };

    let needle_chars = needle.chars().count();
    let mut from = 0usize;
    while let Some(rel) = body_lower[from..].find(needle) {
        let byte_pos = from + rel;
        let char_pos = body_lower[..byte_pos].chars().count();
        results.push((char_pos, char_pos + needle_chars));
        from = byte_pos + needle.len().max(1);
    }
    results
}

fn find_first_char_match(raw_body: &str, q_lower: &str, terms: &[&str]) -> Option<usize> {
    let body_l = raw_body.to_lowercase();
    if let Some(b) = body_l.find(q_lower) {
        return Some(body_l[..b].chars().count());
    }
    for t in terms {
        if let Some(b) = body_l.find(t) {
            return Some(body_l[..b].chars().count());
        }
    }
    None
}

fn extract_best_snippet(clean_body: &str, q_lower: &str, terms: &[&str]) -> String {
    let compact: String = clean_body
        .lines()
        .map(|l| l.trim())
        .filter(|l| !l.is_empty())
        .collect::<Vec<_>>()
        .join(" ");
    if compact.is_empty() {
        return String::new();
    }

    let compact_l = compact.to_lowercase();
    let match_byte = compact_l
        .find(q_lower)
        .or_else(|| terms.iter().filter_map(|t| compact_l.find(t)).min());

    let chars: Vec<char> = compact.chars().collect();
    let total = chars.len();
    let center_char = match_byte
        .map(|b| compact_l[..b].chars().count())
        .unwrap_or(0);

    let start = center_char.saturating_sub(36);
    let end = (start + 108).min(total);
    let mut out = String::new();
    if start > 0 {
        out.push('…');
    }
    for &c in &chars[start..end] {
        out.push(c);
    }
    if end < total {
        out.push('…');
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    #[test]
    fn deep_search_finds_multi_keyword_inside_body_and_html() {
        let mut store = model::sample_data();
        let mut html_page = model::new_page(
            "Rapat Bandara",
            "<p>Di Timika, dengan adanya <b>ILS Cat 2</b> diharapkan meningkatkan traffic pesawat.</p>",
        );
        html_page.is_html = true;
        store.books[0].sections[0].pages.push(html_page);

        let unlocked = HashMap::new();
        let hits = deep_search(&store, &unlocked, "timika ils traffic");
        assert!(!hits.is_empty());
        assert_eq!(hits[0].page_title, "Rapat Bandara");
        assert!(hits[0].match_count >= 3);
        assert!(hits[0].snippet.to_lowercase().contains("ils"));
    }

    #[test]
    fn deep_search_finds_note_by_dynamic_meta_fields() {
        let mut store = model::sample_data();
        let mut p = model::new_page("Kickoff Sprint", "Agenda umum tanpa nama pembicara.");
        p.meta.push(model::NoteMeta {
            key: "Lead By".into(),
            value: "Rina Kusuma".into(),
        });
        p.meta.push(model::NoteMeta {
            key: "Place Taken".into(),
            value: "Ruang Merpati".into(),
        });
        store.books[0].sections[0].pages.push(p);

        let unlocked = HashMap::new();
        let hits = deep_search(&store, &unlocked, "Merpati");
        assert!(!hits.is_empty());
        assert_eq!(hits[0].page_title, "Kickoff Sprint");
        assert!(hits[0].snippet.contains("Place Taken: Ruang Merpati"));
    }
}
