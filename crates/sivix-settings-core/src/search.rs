use crate::{category, ENTRIES, CATEGORIES};

/// Pages matching `query`, best first. Every word must appear somewhere in the page's
/// title, description, keywords or category; title hits rank highest.
pub fn search(query: &str) -> Vec<usize> {
    let q = query.trim().to_lowercase();
    if q.is_empty() {
        return Vec::new();
    }
    let words: Vec<&str> = q.split_whitespace().collect();
    let mut hits: Vec<(i32, usize)> = Vec::new();
    for (i, e) in ENTRIES.iter().enumerate() {
        let title = e.title.to_lowercase();
        let rest = format!(
            "{} {}",
            e.desc.to_lowercase(),
            e.keywords.to_lowercase()
        );
        let cat = category(e.cat)
            .map(|c| CATEGORIES[c].title.to_lowercase())
            .unwrap_or_default();
        let mut score = 0;
        let mut all = true;
        for w in &words {
            if title.starts_with(w) {
                score += 100;
            } else if title.split(|c: char| !c.is_alphanumeric()).any(|t| t.starts_with(w)) {
                score += 80;
            } else if title.contains(w) {
                score += 60;
            } else if rest.contains(w) {
                score += 30;
            } else if cat.contains(w) {
                score += 15;
            } else {
                all = false;
                break;
            }
        }
        if all {
            hits.push((score, i));
        }
    }
    hits.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
    hits.into_iter().map(|(_, i)| i).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn titles(q: &str) -> Vec<&'static str> {
        search(q).into_iter().map(|i| ENTRIES[i].title).collect()
    }

    #[test]
    fn empty_query_finds_nothing() {
        assert!(search("").is_empty());
        assert!(search("   ").is_empty());
    }

    #[test]
    fn title_prefix_beats_description_mentions() {
        let r = titles("update");
        assert_eq!(r.first().copied(), Some("Update Sivix OS"));
    }

    #[test]
    fn finds_by_keyword_and_is_case_insensitive() {
        assert!(titles("GITHUB").contains(&"Check for updates"));
        assert!(titles("jelly").contains(&"Drag animation: Jelly wobble"));
    }

    #[test]
    fn all_words_must_match() {
        assert!(search("zzzz qqqq").is_empty());
        assert!(!titles("widgets glass").is_empty());
    }

    #[test]
    fn category_names_match_as_a_last_resort() {
        assert!(!search("mirage").is_empty());
    }
}
