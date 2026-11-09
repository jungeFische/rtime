//! Description suggestions for the entry form: what has been written before,
//! on which account, how recently, plus the user's favorites.

use std::collections::{BTreeMap, HashSet};

use chrono::NaiveDate;
use serde::Serialize;

use crate::model::TimesheetFile;

/// Suggestions shown without a search query, on top of all favorites. Older
/// descriptions stay reachable by typing.
pub const RECENT_LIMIT: usize = 10;

/// One description as used on one account.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DescriptionUse {
    /// Spelling of the most recent use.
    pub text: String,
    pub account: String,
    pub last_used: NaiveDate,
    pub count: usize,
}

/// A row in the description picker.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Suggestion {
    pub text: String,
    pub favorite: bool,
    /// Set when the description was last used on a different account than
    /// the draft's.
    pub other_account: Option<String>,
    pub last_used: Option<NaiveDate>,
    pub count: usize,
}

/// Case and surrounding whitespace never make two descriptions different.
pub fn normalize(text: &str) -> String {
    text.trim().to_lowercase()
}

/// Every description per account, newest first. Variants that differ only in
/// case or surrounding whitespace are merged under the latest spelling.
pub fn collect_description_history(file: &TimesheetFile) -> Vec<DescriptionUse> {
    let mut uses: BTreeMap<(String, String), DescriptionUse> = BTreeMap::new();
    // Days ascending and entries in file order, so later uses overwrite the
    // spelling and date of earlier ones.
    for (date, entries) in &file.days {
        for entry in entries {
            let text = entry.description.trim();
            if text.is_empty() {
                continue;
            }
            let key = (entry.account.clone(), normalize(text));
            let slot = uses.entry(key).or_insert_with(|| DescriptionUse {
                text: String::new(),
                account: entry.account.clone(),
                last_used: *date,
                count: 0,
            });
            slot.text = text.to_string();
            slot.last_used = *date;
            slot.count += 1;
        }
    }
    let mut history: Vec<DescriptionUse> = uses.into_values().collect();
    history.sort_by(|a, b| b.last_used.cmp(&a.last_used).then_with(|| a.text.cmp(&b.text)));
    history
}

/// All suggestions for a draft booked on `account`, best first: favorites in
/// the order given, then descriptions used on this account, then those used
/// on other accounts. A description appears once, at its best rank.
pub fn rank_suggestions(
    history: &[DescriptionUse],
    favorites: &[String],
    account: &str,
) -> Vec<Suggestion> {
    let own: Vec<&DescriptionUse> = history.iter().filter(|u| u.account == account).collect();
    let mut seen = HashSet::new();
    let mut ranked = Vec::new();

    for favorite in favorites {
        let text = favorite.trim();
        let key = normalize(text);
        if key.is_empty() || !seen.insert(key.clone()) {
            continue;
        }
        let used = own.iter().find(|u| normalize(&u.text) == key);
        ranked.push(Suggestion {
            text: text.to_string(),
            favorite: true,
            other_account: None,
            last_used: used.map(|u| u.last_used),
            count: used.map_or(0, |u| u.count),
        });
    }

    // `history` is newest first, so the first use of a text on another
    // account is the one shown.
    let others = history.iter().filter(|u| u.account != account);
    for u in own.into_iter().chain(others) {
        if !seen.insert(normalize(&u.text)) {
            continue;
        }
        ranked.push(Suggestion {
            text: u.text.clone(),
            favorite: false,
            other_account: (u.account != account).then(|| u.account.clone()),
            last_used: Some(u.last_used),
            count: u.count,
        });
    }
    ranked
}

/// Whether every word of `query` occurs in `text`, ignoring case and order.
pub fn matches_query(text: &str, query: &str) -> bool {
    let text = text.to_lowercase();
    query
        .to_lowercase()
        .split_whitespace()
        .all(|word| text.contains(word))
}

/// Indices into `ranked` to show for `query`. With a query: every match, on
/// any account. Without one: all favorites and the `RECENT_LIMIT` newest
/// descriptions of the draft's own account — or, for an account with neither,
/// the newest descriptions of other accounts, so the list is never empty.
pub fn visible_suggestions(ranked: &[Suggestion], query: &str) -> Vec<usize> {
    if !query.trim().is_empty() {
        return ranked
            .iter()
            .enumerate()
            .filter(|(_, s)| matches_query(&s.text, query))
            .map(|(i, _)| i)
            .collect();
    }
    let indices = |keep: fn(&Suggestion) -> bool| ranked.iter().enumerate().filter(move |(_, s)| keep(s));
    let mut visible: Vec<usize> = indices(|s| s.favorite).map(|(i, _)| i).collect();
    visible.extend(
        indices(|s| !s.favorite && s.other_account.is_none())
            .take(RECENT_LIMIT)
            .map(|(i, _)| i),
    );
    if visible.is_empty() {
        visible.extend(indices(|s| s.other_account.is_some()).take(RECENT_LIMIT).map(|(i, _)| i));
    }
    visible
}

#[cfg(test)]
mod tests {
    use super::*;

    use crate::model::{EntryId, TimeEntry};

    fn date(day: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(2026, 9, day).unwrap()
    }

    fn entry(account: &str, description: &str) -> TimeEntry {
        TimeEntry {
            id: EntryId::fresh(),
            project: "P".into(),
            account: account.into(),
            start: "09:00".into(),
            end_time: Some("10:00".into()),
            break_mins: 0,
            billable: true,
            description: description.into(),
            tags: Vec::new(),
        }
    }

    fn file(days: Vec<(u32, Vec<TimeEntry>)>) -> TimesheetFile {
        TimesheetFile {
            days: days.into_iter().map(|(d, e)| (date(d), e)).collect(),
        }
    }

    fn texts(suggestions: &[Suggestion]) -> Vec<&str> {
        suggestions.iter().map(|s| s.text.as_str()).collect()
    }

    #[test]
    fn history_counts_per_account_and_keeps_latest_spelling() {
        let f = file(vec![
            (1, vec![entry("A", "bugfixing "), entry("B", "Bugfixing")]),
            (3, vec![entry("A", "Bugfixing")]),
            (2, vec![entry("A", ""), entry("A", "Review")]),
        ]);
        let history = collect_description_history(&f);
        assert_eq!(
            history,
            vec![
                DescriptionUse {
                    text: "Bugfixing".into(),
                    account: "A".into(),
                    last_used: date(3),
                    count: 2,
                },
                DescriptionUse {
                    text: "Review".into(),
                    account: "A".into(),
                    last_used: date(2),
                    count: 1,
                },
                DescriptionUse {
                    text: "Bugfixing".into(),
                    account: "B".into(),
                    last_used: date(1),
                    count: 1,
                },
            ]
        );
    }

    #[test]
    fn ranking_puts_favorites_then_own_account_then_others() {
        let f = file(vec![
            (1, vec![entry("A", "Old own")]),
            (5, vec![entry("B", "Other newest")]),
            (4, vec![entry("A", "Daily"), entry("A", "New own")]),
        ]);
        let history = collect_description_history(&f);
        let ranked = rank_suggestions(&history, &["Weekly".into(), "daily".into()], "A");
        assert_eq!(
            texts(&ranked),
            vec!["Weekly", "daily", "New own", "Old own", "Other newest"]
        );
        // A favorite that was used on this account carries its stats.
        assert_eq!(ranked[1].last_used, Some(date(4)));
        assert_eq!(ranked[1].count, 1);
        assert!(ranked[0].favorite && ranked[0].last_used.is_none());
        assert_eq!(ranked[4].other_account.as_deref(), Some("B"));
        assert_eq!(ranked[2].other_account, None);
    }

    #[test]
    fn ranking_shows_a_text_used_on_several_accounts_once() {
        let f = file(vec![
            (1, vec![entry("B", "Review")]),
            (2, vec![entry("A", "REVIEW")]),
            (3, vec![entry("C", "review")]),
        ]);
        let ranked = rank_suggestions(&collect_description_history(&f), &[], "A");
        assert_eq!(texts(&ranked), vec!["REVIEW"]);

        let ranked = rank_suggestions(&collect_description_history(&f), &[], "Z");
        assert_eq!(texts(&ranked), vec!["review"]);
        assert_eq!(ranked[0].other_account.as_deref(), Some("C"));
    }

    #[test]
    fn query_matches_all_words_in_any_order_ignoring_case() {
        assert!(matches_query("Ticket 4711 analysiert", "4711 ticket"));
        assert!(matches_query("Störung am Wochenende", "STÖR"));
        assert!(!matches_query("Ticket 4711 analysiert", "4712 ticket"));
        assert!(matches_query("anything", "   "));
    }

    #[test]
    fn empty_query_limits_history_but_keeps_all_favorites() {
        let mut ranked: Vec<Suggestion> = (0..RECENT_LIMIT + 5)
            .map(|i| Suggestion {
                text: format!("used {i}"),
                favorite: false,
                other_account: None,
                last_used: None,
                count: 1,
            })
            .collect();
        for i in 0..3 {
            ranked.insert(
                0,
                Suggestion {
                    text: format!("fav {i}"),
                    favorite: true,
                    other_account: None,
                    last_used: None,
                    count: 0,
                },
            );
        }
        assert_eq!(visible_suggestions(&ranked, "").len(), 3 + RECENT_LIMIT);
        // A query searches beyond the limit.
        assert_eq!(visible_suggestions(&ranked, "used 14"), vec![3 + 14]);
    }

    #[test]
    fn other_accounts_appear_only_when_searching_or_when_the_account_has_nothing() {
        let f = file(vec![
            (1, vec![entry("A", "Own review")]),
            (2, vec![entry("B", "Foreign review")]),
        ]);
        let history = collect_description_history(&f);

        let ranked = rank_suggestions(&history, &[], "A");
        let shown = |query| -> Vec<&str> {
            visible_suggestions(&ranked, query)
                .into_iter()
                .map(|i| ranked[i].text.as_str())
                .collect()
        };
        assert_eq!(shown(""), vec!["Own review"]);
        assert_eq!(shown("review"), vec!["Own review", "Foreign review"]);

        let fresh = rank_suggestions(&history, &[], "NEW");
        let shown: Vec<&str> = visible_suggestions(&fresh, "")
            .into_iter()
            .map(|i| fresh[i].text.as_str())
            .collect();
        assert_eq!(shown, vec!["Foreign review", "Own review"]);
    }
}
