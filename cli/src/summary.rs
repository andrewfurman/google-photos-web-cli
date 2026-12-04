//! Target planning and URL building for `summary` / `day-summary`.
use anyhow::{anyhow, bail, Result};
use chrono::{Duration, Local, NaiveDate};
use serde::Serialize;

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SummaryTarget {
    /// Human-readable description of what is being summarized (used in prompt and output).
    pub label: String,
    /// Google Photos web search query string.
    pub search_query: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub query: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub date: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub from: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub to: Option<String>,
}

impl SummaryTarget {
    pub fn photos_url(&self, account_index: u32) -> Result<String> {
        let mut url = url::Url::parse("https://photos.google.com/")?;
        {
            let mut segs = url
                .path_segments_mut()
                .map_err(|_| anyhow!("Could not construct Google Photos URL"))?;
            segs.push("u");
            segs.push(&account_index.to_string());
            segs.push("search");
            segs.push(&self.search_query);
        }
        Ok(url.to_string())
    }
}

/// Resolve CLI arguments into a concrete `SummaryTarget`.
/// Defaults to today's date (`today`) when no query, `--date`, `--from`, or `--to` is given.
pub fn resolve_target(
    positional_query: Option<&str>,
    flag_query: Option<&str>,
    date: Option<&str>,
    from: Option<&str>,
    to: Option<&str>,
    today: NaiveDate,
) -> Result<SummaryTarget> {
    if positional_query.is_some() && flag_query.is_some() {
        bail!("Pass either a positional QUERY or --query, not both");
    }
    let query = positional_query
        .or(flag_query)
        .map(str::trim)
        .map(|s| {
            if s.is_empty() {
                bail!("Search query cannot be empty");
            }
            Ok(s.to_owned())
        })
        .transpose()?;

    if date.is_some() && (from.is_some() || to.is_some()) {
        bail!("Cannot combine --date with --from or --to");
    }

    if let Some(date_raw) = date {
        let parsed = parse_day_spec(date_raw, today)?;
        let iso = parsed.format("%Y-%m-%d").to_string();
        let human = format_google_date(parsed);
        let search_query = match &query {
            Some(q) => format!("{q} {human}"),
            None => human.clone(),
        };
        let label = match &query {
            Some(q) => format!("{q} on {human} ({iso})"),
            None => format!("{human} ({iso})"),
        };
        return Ok(SummaryTarget {
            label,
            search_query,
            query,
            date: Some(iso),
            from: None,
            to: None,
        });
    }

    if from.is_some() || to.is_some() {
        let from_date = from.map(|s| parse_day_spec(s, today)).transpose()?;
        let to_date = to.map(|s| parse_day_spec(s, today)).transpose()?;
        if let (Some(f), Some(t)) = (from_date, to_date) {
            if f > t {
                bail!(
                    "--from ({}) must not be after --to ({})",
                    f.format("%Y-%m-%d"),
                    t.format("%Y-%m-%d")
                );
            }
        }
        let date_clause = match (from_date, to_date) {
            (Some(f), Some(t)) if f == t => format_google_date(f),
            (Some(f), Some(t)) => format!("{} to {}", format_google_date(f), format_google_date(t)),
            (Some(f), None) => format!("after {}", format_google_date(f)),
            (None, Some(t)) => format!("before {}", format_google_date(t)),
            (None, None) => unreachable!(),
        };
        let search_query = match &query {
            Some(q) => format!("{q} {date_clause}"),
            None => date_clause.clone(),
        };
        let label = match &query {
            Some(q) => format!("{q} ({date_clause})"),
            None => date_clause,
        };
        return Ok(SummaryTarget {
            label,
            search_query,
            query,
            date: None,
            from: from_date.map(|d| d.format("%Y-%m-%d").to_string()),
            to: to_date.map(|d| d.format("%Y-%m-%d").to_string()),
        });
    }

    if let Some(q) = query {
        return Ok(SummaryTarget {
            label: q.clone(),
            search_query: q.clone(),
            query: Some(q),
            date: None,
            from: None,
            to: None,
        });
    }

    // Default: today.
    let iso = today.format("%Y-%m-%d").to_string();
    let human = format_google_date(today);
    Ok(SummaryTarget {
        label: format!("today, {human} ({iso})"),
        search_query: human,
        query: None,
        date: Some(iso),
        from: None,
        to: None,
    })
}

pub fn local_today() -> NaiveDate {
    Local::now().date_naive()
}

pub fn parse_day_spec(raw: &str, today: NaiveDate) -> Result<NaiveDate> {
    let trimmed = raw.trim();
    match trimmed.to_ascii_lowercase().as_str() {
        "today" => Ok(today),
        "yesterday" => Ok(today - Duration::days(1)),
        _ => NaiveDate::parse_from_str(trimmed, "%Y-%m-%d")
            .map_err(|_| anyhow!("Invalid date {raw:?}: use YYYY-MM-DD, 'today', or 'yesterday'")),
    }
}

fn format_google_date(date: NaiveDate) -> String {
    date.format("%B %-d, %Y").to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn d(y: i32, m: u32, day: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(y, m, day).unwrap()
    }

    #[test]
    fn defaults_to_today() {
        let target = resolve_target(None, None, None, None, None, d(2026, 12, 4)).unwrap();
        assert_eq!(target.date.as_deref(), Some("2026-12-04"));
        assert_eq!(target.search_query, "December 4, 2026");
        assert!(target.label.contains("December 4, 2026"));
        assert_eq!(
            target.photos_url(0).unwrap(),
            "https://photos.google.com/u/0/search/December%204,%202026"
        );
    }

    #[test]
    fn supports_explicit_date_yesterday_and_ranges() {
        let yest =
            resolve_target(None, None, Some("yesterday"), None, None, d(2026, 12, 4)).unwrap();
        assert_eq!(yest.date.as_deref(), Some("2026-12-03"));
        assert_eq!(yest.search_query, "December 3, 2026");

        let range = resolve_target(
            None,
            None,
            None,
            Some("2026-11-01"),
            Some("2026-11-07"),
            d(2026, 12, 4),
        )
        .unwrap();
        assert_eq!(range.from.as_deref(), Some("2026-11-01"));
        assert_eq!(range.to.as_deref(), Some("2026-11-07"));
        assert_eq!(range.search_query, "November 1, 2026 to November 7, 2026");

        let same = resolve_target(
            None,
            None,
            None,
            Some("2026-11-01"),
            Some("2026-11-01"),
            d(2026, 12, 4),
        )
        .unwrap();
        assert_eq!(same.search_query, "November 1, 2026");
    }

    #[test]
    fn supports_positional_and_flag_query_with_optional_dates() {
        let pos = resolve_target(
            Some("December 2005"),
            None,
            None,
            None,
            None,
            d(2026, 12, 4),
        )
        .unwrap();
        assert_eq!(pos.query.as_deref(), Some("December 2005"));
        assert_eq!(pos.search_query, "December 2005");
        assert_eq!(
            pos.photos_url(1).unwrap(),
            "https://photos.google.com/u/1/search/December%202005"
        );

        let flag = resolve_target(
            None,
            Some("beach"),
            None,
            Some("2026-07-01"),
            Some("2026-07-31"),
            d(2026, 12, 4),
        )
        .unwrap();
        assert_eq!(flag.search_query, "beach July 1, 2026 to July 31, 2026");
    }

    #[test]
    fn rejects_invalid_combinations_and_dates() {
        assert!(resolve_target(Some("a"), Some("b"), None, None, None, d(2026, 12, 4)).is_err());
        assert!(resolve_target(
            None,
            None,
            Some("2026-12-04"),
            Some("2026-12-01"),
            None,
            d(2026, 12, 4)
        )
        .is_err());
        assert!(resolve_target(
            None,
            None,
            None,
            Some("2026-12-05"),
            Some("2026-12-01"),
            d(2026, 12, 4)
        )
        .is_err());
        assert!(resolve_target(Some("   "), None, None, None, None, d(2026, 12, 4)).is_err());
        assert!(
            resolve_target(None, None, Some("12/04/2026"), None, None, d(2026, 12, 4)).is_err()
        );
    }
}
