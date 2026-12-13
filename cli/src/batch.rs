//! Sequential multi-query search with inter-query pacing and a persistent local cache.
use crate::{
    client::{SearchResult, SearchSort},
    protocol::{Photo, RateLimit},
    search::DateRange,
};
use anyhow::{anyhow, bail, Context, Result};
use chrono::{DateTime, NaiveDate, Utc};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet, HashSet},
    io::Write,
    path::{Path, PathBuf},
    time::Duration,
};

pub const CACHE_VERSION: u32 = 1;
pub const DEFAULT_LIMIT: usize = 30;
pub const DEFAULT_DELAY_MS: u64 = 2500;
pub const DEFAULT_MAX_SECONDS: u64 = 20;
pub const DEFAULT_CACHE_TTL_HOURS: u64 = 24;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SearchCache {
    pub version: u32,
    pub updated_at: String,
    pub queries: BTreeMap<String, CachedQuery>,
    pub items: BTreeMap<String, CachedPhoto>,
}

impl Default for SearchCache {
    fn default() -> Self {
        Self::new()
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CachedQuery {
    pub query: String,
    pub sort: String,
    pub limit: usize,
    pub fetched_at: String,
    pub complete: bool,
    pub stop_reason: String,
    pub next_page_token: Option<String>,
    pub item_ids: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CachedPhoto {
    pub id: String,
    pub filename: Option<String>,
    pub taken_at: Option<String>,
    pub width: Option<u64>,
    pub height: Option<u64>,
    pub media_type: String,
    pub url: String,
    #[serde(default)]
    pub matched_queries: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct BatchPhoto {
    pub id: String,
    pub filename: Option<String>,
    pub taken_at: Option<String>,
    pub width: Option<u64>,
    pub height: Option<u64>,
    pub media_type: String,
    pub url: String,
    pub hit_count: usize,
    pub matched_queries: Vec<String>,
}

#[derive(Debug, Clone)]
pub struct BatchConfig {
    pub queries: Vec<String>,
    pub sort: SearchSort,
    pub limit: usize,
    pub delay_ms: u64,
    pub max_seconds: u64,
    pub dates: DateRange,
    pub min_hits: usize,
    pub cache_ttl_hours: u64,
    pub refresh: bool,
    pub cache_only: bool,
    pub no_cache: bool,
    pub cache_path: Option<PathBuf>,
}

#[derive(Debug, Clone, Serialize)]
pub struct BatchReport {
    pub cache_path: Option<PathBuf>,
    pub cache_only: bool,
    pub sort: String,
    pub limit: usize,
    pub delay_ms: u64,
    pub from: Option<String>,
    pub to: Option<String>,
    pub min_hits: usize,
    pub total_matched: usize,
    pub completed_queries: Vec<String>,
    pub cache_hit_queries: Vec<String>,
    pub live_queries: Vec<String>,
    pub remaining_queries: Vec<String>,
    pub rate_limited: bool,
    pub rate_limit_error: Option<String>,
    pub items: Vec<BatchPhoto>,
}

pub fn sort_name(sort: SearchSort) -> &'static str {
    match sort {
        SearchSort::Recent => "recent",
        SearchSort::Relevant => "relevant",
    }
}

pub fn cache_key(sort: SearchSort, limit: usize, effective_query: &str) -> String {
    format!("{}|{}|{}", sort_name(sort), limit, effective_query)
}

pub fn default_cache_path() -> Result<PathBuf> {
    let dir = dirs::cache_dir()
        .context("Cannot locate your cache directory; specify --cache PATH or --no-cache")?;
    Ok(dir.join("google-photos-web-cli").join("search-cache.json"))
}

pub fn validate_year(year: &str) -> Result<String> {
    let trimmed = year.trim();
    if trimmed.len() != 4 || !trimmed.bytes().all(|b| b.is_ascii_digit()) {
        bail!("--year must be a 4-digit year (e.g. 2024)");
    }
    Ok(trimmed.to_owned())
}

pub fn parse_query_lines(text: &str) -> Vec<String> {
    text.lines()
        .map(str::trim)
        .filter(|line| !line.is_empty() && !line.starts_with('#'))
        .map(str::to_owned)
        .collect()
}

pub fn load_queries(
    positional: &[String],
    query_file: Option<&Path>,
    year: Option<&str>,
) -> Result<Vec<String>> {
    let year = year.map(validate_year).transpose()?;
    let mut raw = Vec::new();
    for q in positional {
        let trimmed = q.trim();
        if !trimmed.is_empty() {
            raw.push(trimmed.to_owned());
        }
    }
    if let Some(path) = query_file {
        let text = std::fs::read_to_string(path)
            .with_context(|| format!("Cannot read query file {}", path.display()))?;
        raw.extend(parse_query_lines(&text));
    }
    let mut seen = HashSet::new();
    let mut effective = Vec::new();
    for q in raw {
        let formatted = match &year {
            Some(y) => format!("{q} {y}"),
            None => q,
        };
        if seen.insert(formatted.clone()) {
            effective.push(formatted);
        }
    }
    Ok(effective)
}

pub fn is_fresh(fetched_at: &str, ttl_hours: u64, now: DateTime<Utc>) -> bool {
    if ttl_hours == 0 {
        return false;
    }
    let Ok(fetched) = DateTime::parse_from_rfc3339(fetched_at) else {
        return false;
    };
    let age = now.signed_duration_since(fetched.with_timezone(&Utc));
    age <= chrono::Duration::hours(ttl_hours as i64)
}

pub fn is_rate_limit_error(err: &anyhow::Error) -> bool {
    if err.is::<RateLimit>() {
        return true;
    }
    let msg = format!("{err:#}");
    msg.contains("RESOURCE_EXHAUSTED")
        || msg.contains("RPC code 8")
        || msg.contains("HTTP 429")
        || msg.contains("limiting requests")
}

fn date_matches_local(range: &DateRange, taken_at: Option<&str>) -> bool {
    if !range.active() {
        return true;
    }
    if let Some(matched) = range.matches(taken_at) {
        return matched;
    }
    let Some(ts) = taken_at else {
        return false;
    };
    let Some(prefix) = ts.get(..10) else {
        return false;
    };
    let Ok(date) = NaiveDate::parse_from_str(prefix, "%Y-%m-%d") else {
        return false;
    };
    range.from.is_none_or(|d| date >= d) && range.to.is_none_or(|d| date <= d)
}

fn compare_taken_at_desc(a: Option<&str>, b: Option<&str>) -> std::cmp::Ordering {
    match (a, b) {
        (Some(sa), Some(sb)) => {
            let pa = DateTime::parse_from_rfc3339(sa).ok();
            let pb = DateTime::parse_from_rfc3339(sb).ok();
            match (pa, pb) {
                (Some(da), Some(db)) => db
                    .timestamp_millis()
                    .cmp(&da.timestamp_millis())
                    .then_with(|| sb.cmp(sa)),
                _ => sb.cmp(sa),
            }
        }
        (Some(_), None) => std::cmp::Ordering::Less,
        (None, Some(_)) => std::cmp::Ordering::Greater,
        (None, None) => std::cmp::Ordering::Equal,
    }
}

impl SearchCache {
    pub fn new() -> Self {
        Self {
            version: CACHE_VERSION,
            updated_at: Utc::now().to_rfc3339(),
            queries: BTreeMap::new(),
            items: BTreeMap::new(),
        }
    }

    pub fn load(path: &Path) -> Result<Self> {
        let text = match std::fs::read_to_string(path) {
            Ok(text) => text,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Self::new()),
            Err(e) => {
                return Err(e)
                    .with_context(|| format!("Cannot read search cache {}", path.display()))
            }
        };
        let cache: Self = serde_json::from_str(&text)
            .with_context(|| format!("Invalid JSON in search cache {}", path.display()))?;
        if cache.version != CACHE_VERSION {
            bail!(
                "Unsupported search cache version {} in {} (expected {})",
                cache.version,
                path.display(),
                CACHE_VERSION
            );
        }
        Ok(cache)
    }

    pub fn save_atomic(&mut self, path: &Path) -> Result<()> {
        self.version = CACHE_VERSION;
        self.updated_at = Utc::now().to_rfc3339();
        let parent = path
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or_else(|| Path::new("."));
        if !parent.exists() {
            std::fs::create_dir_all(parent)
                .with_context(|| format!("Cannot create cache directory {}", parent.display()))?;
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                std::fs::set_permissions(parent, std::fs::Permissions::from_mode(0o700))?;
            }
        }
        let mut tmp = tempfile::NamedTempFile::new_in(parent).with_context(|| {
            format!("Cannot create temporary cache file in {}", parent.display())
        })?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            tmp.as_file()
                .set_permissions(std::fs::Permissions::from_mode(0o600))?;
        }
        serde_json::to_writer_pretty(&mut tmp, self).context("Could not serialize search cache")?;
        tmp.write_all(b"\n")?;
        tmp.flush()?;
        tmp.as_file().sync_all()?;
        tmp.persist(path).map_err(|e| {
            anyhow!(
                "Cannot save search cache to {}: {}",
                path.display(),
                e.error
            )
        })?;
        Ok(())
    }

    pub fn merge_query_result(
        &mut self,
        effective_query: &str,
        sort: SearchSort,
        limit: usize,
        result: &SearchResult,
        now: DateTime<Utc>,
    ) {
        let key = cache_key(sort, limit, effective_query);
        let mut item_ids = Vec::with_capacity(result.items.len());
        for photo in &result.items {
            item_ids.push(photo.id.clone());
            self.upsert_photo(photo, effective_query);
        }
        self.queries.insert(
            key,
            CachedQuery {
                query: effective_query.to_owned(),
                sort: sort_name(sort).to_owned(),
                limit,
                fetched_at: now.to_rfc3339(),
                complete: result.complete,
                stop_reason: result.stop_reason.clone(),
                next_page_token: result.next_page_token.clone(),
                item_ids,
            },
        );
        self.updated_at = now.to_rfc3339();
    }

    fn upsert_photo(&mut self, photo: &Photo, effective_query: &str) {
        match self.items.get_mut(&photo.id) {
            Some(existing) => {
                if photo.filename.is_some() {
                    existing.filename = photo.filename.clone();
                }
                if photo.taken_at.is_some() {
                    existing.taken_at = photo.taken_at.clone();
                }
                if photo.width.is_some() {
                    existing.width = photo.width;
                }
                if photo.height.is_some() {
                    existing.height = photo.height;
                }
                if !photo.media_type.is_empty() {
                    existing.media_type = photo.media_type.clone();
                }
                if !photo.url.is_empty() {
                    existing.url = photo.url.clone();
                }
                if !existing
                    .matched_queries
                    .iter()
                    .any(|q| q == effective_query)
                {
                    existing.matched_queries.push(effective_query.to_owned());
                    existing.matched_queries.sort();
                }
            }
            None => {
                self.items.insert(
                    photo.id.clone(),
                    CachedPhoto {
                        id: photo.id.clone(),
                        filename: photo.filename.clone(),
                        taken_at: photo.taken_at.clone(),
                        width: photo.width,
                        height: photo.height,
                        media_type: photo.media_type.clone(),
                        url: photo.url.clone(),
                        matched_queries: vec![effective_query.to_owned()],
                    },
                );
            }
        }
    }

    fn find_cached_query_for_offline(
        &self,
        sort: SearchSort,
        limit: usize,
        effective_query: &str,
    ) -> Option<&CachedQuery> {
        let exact = cache_key(sort, limit, effective_query);
        if let Some(hit) = self.queries.get(&exact) {
            return Some(hit);
        }
        let wanted_sort = sort_name(sort);
        self.queries
            .values()
            .filter(|q| q.query == effective_query)
            .max_by_key(|q| (q.sort == wanted_sort, q.limit))
    }
}

/// Execute a batch search against `cache`, invoking `run_live_query` only for uncached or stale
/// queries when `config.cache_only` is false. Returns `(report, cache_modified)`.
pub fn execute_batch(
    config: &BatchConfig,
    cache: &mut SearchCache,
    now: DateTime<Utc>,
    mut run_live_query: impl FnMut(&str, SearchSort, usize, u64) -> Result<SearchResult>,
    mut sleep_fn: impl FnMut(Duration),
) -> Result<(BatchReport, bool)> {
    let mut completed_queries = Vec::new();
    let mut cache_hit_queries = Vec::new();
    let mut live_queries = Vec::new();
    let mut remaining_queries = Vec::new();
    let mut rate_limited = false;
    let mut rate_limit_error = None;
    let mut cache_modified = false;
    let mut matched_by_id: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();

    if config.cache_only {
        if config.queries.is_empty() {
            for (id, item) in &cache.items {
                let set: BTreeSet<String> = item.matched_queries.iter().cloned().collect();
                matched_by_id.insert(id.clone(), set);
            }
        } else {
            for query in &config.queries {
                if let Some(entry) =
                    cache.find_cached_query_for_offline(config.sort, config.limit, query)
                {
                    completed_queries.push(query.clone());
                    cache_hit_queries.push(query.clone());
                    for id in &entry.item_ids {
                        matched_by_id
                            .entry(id.clone())
                            .or_default()
                            .insert(query.clone());
                    }
                } else {
                    remaining_queries.push(query.clone());
                }
            }
        }
    } else {
        let mut did_live_query = false;
        for (idx, query) in config.queries.iter().enumerate() {
            let key = cache_key(config.sort, config.limit, query);
            if !config.no_cache && !config.refresh {
                if let Some(entry) = cache.queries.get(&key) {
                    if is_fresh(&entry.fetched_at, config.cache_ttl_hours, now) {
                        completed_queries.push(query.clone());
                        cache_hit_queries.push(query.clone());
                        for id in &entry.item_ids {
                            matched_by_id
                                .entry(id.clone())
                                .or_default()
                                .insert(query.clone());
                        }
                        continue;
                    }
                }
            }

            if did_live_query && config.delay_ms > 0 {
                sleep_fn(Duration::from_millis(config.delay_ms));
            }
            did_live_query = true;

            match run_live_query(query, config.sort, config.limit, config.max_seconds) {
                Ok(result) => {
                    if result.stop_reason == "time_limit" && result.items.is_empty() {
                        rate_limited = true;
                        rate_limit_error = Some(format!(
                            "Query {:?} stopped with time_limit and 0 items (likely rate limited or stalled)",
                            query
                        ));
                        remaining_queries = config.queries[idx..].to_vec();
                        break;
                    }
                    let fetch_time = Utc::now();
                    cache.merge_query_result(query, config.sort, config.limit, &result, fetch_time);
                    cache_modified = true;
                    completed_queries.push(query.clone());
                    live_queries.push(query.clone());
                    for photo in &result.items {
                        matched_by_id
                            .entry(photo.id.clone())
                            .or_default()
                            .insert(query.clone());
                    }
                }
                Err(err) if is_rate_limit_error(&err) => {
                    rate_limited = true;
                    rate_limit_error = Some(format!("{err:#}"));
                    remaining_queries = config.queries[idx..].to_vec();
                    break;
                }
                Err(err) => return Err(err),
            }
        }
    }

    let mut items = Vec::new();
    for (id, queries_set) in matched_by_id {
        let Some(stored) = cache.items.get(&id) else {
            continue;
        };
        if !date_matches_local(&config.dates, stored.taken_at.as_deref()) {
            continue;
        }
        let matched_queries: Vec<String> = queries_set.into_iter().collect();
        let hit_count = matched_queries.len();
        if hit_count < config.min_hits {
            continue;
        }
        items.push(BatchPhoto {
            id: stored.id.clone(),
            filename: stored.filename.clone(),
            taken_at: stored.taken_at.clone(),
            width: stored.width,
            height: stored.height,
            media_type: stored.media_type.clone(),
            url: stored.url.clone(),
            hit_count,
            matched_queries,
        });
    }

    items.sort_by(|a, b| {
        b.hit_count
            .cmp(&a.hit_count)
            .then_with(|| compare_taken_at_desc(a.taken_at.as_deref(), b.taken_at.as_deref()))
            .then_with(|| a.id.cmp(&b.id))
    });

    let report = BatchReport {
        cache_path: if config.no_cache {
            None
        } else {
            config.cache_path.clone()
        },
        cache_only: config.cache_only,
        sort: sort_name(config.sort).to_owned(),
        limit: config.limit,
        delay_ms: config.delay_ms,
        from: config.dates.from.map(|d| d.to_string()),
        to: config.dates.to.map(|d| d.to_string()),
        min_hits: config.min_hits,
        total_matched: items.len(),
        completed_queries,
        cache_hit_queries,
        live_queries,
        remaining_queries,
        rate_limited,
        rate_limit_error,
        items,
    };

    Ok((report, cache_modified))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::client::{PhotosClient, SearchOptions};
    use serde_json::json;
    use std::{
        io::{BufRead, BufReader, Read, Write},
        net::TcpListener,
    };

    fn sample_photo(id: &str, taken_at: Option<&str>, filename: Option<&str>) -> Photo {
        Photo {
            id: id.to_owned(),
            filename: filename.map(str::to_owned),
            taken_at: taken_at.map(str::to_owned),
            media_type: "image".to_owned(),
            width: Some(1200),
            height: Some(800),
            url: format!("https://photos.google.com/u/0/photo/{id}"),
        }
    }

    fn sample_result(query: &str, items: Vec<Photo>, stop_reason: &str) -> SearchResult {
        SearchResult {
            query: query.to_owned(),
            items,
            next_page_token: None,
            complete: stop_reason == "complete",
            pages_fetched: 1,
            person: None,
            ordering: "recent".to_owned(),
            candidates_checked: 0,
            people_metadata_unavailable: 0,
            person_filter: None,
            people: Vec::new(),
            person_match: "none".to_owned(),
            date_range: json!({"from": null, "to": null}),
            date_metadata_unavailable: 0,
            stop_reason: stop_reason.to_owned(),
        }
    }

    fn base_config(queries: Vec<&str>) -> BatchConfig {
        BatchConfig {
            queries: queries.into_iter().map(str::to_owned).collect(),
            sort: SearchSort::Recent,
            limit: 30,
            delay_ms: 2500,
            max_seconds: 20,
            dates: DateRange::default(),
            min_hits: 1,
            cache_ttl_hours: 24,
            refresh: false,
            cache_only: false,
            no_cache: false,
            cache_path: None,
        }
    }

    #[test]
    fn loads_queries_from_args_and_file_with_comments_dedup_and_year() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("queries.txt");
        std::fs::write(
            &file,
            "# Comment line\n\n  receipt  \ninvoice\n# Another comment\nreceipt\nvacation\n",
        )
        .unwrap();

        let queries = load_queries(
            &["invoice".into(), "  ".into(), "tax form".into()],
            Some(&file),
            Some("2024"),
        )
        .unwrap();
        assert_eq!(
            queries,
            vec![
                "invoice 2024",
                "tax form 2024",
                "receipt 2024",
                "vacation 2024"
            ]
        );

        assert!(load_queries(&["receipt".into()], None, Some("24")).is_err());
        assert!(load_queries(&["receipt".into()], None, Some("202a")).is_err());
    }

    #[test]
    fn cache_read_write_merge_ttl_refresh_and_cache_only() {
        let dir = tempfile::tempdir().unwrap();
        let cache_path = dir.path().join("nested").join("search-cache.json");
        let now = Utc::now();

        // First run: 2 live queries, sleeps once between them.
        let mut cache = SearchCache::load(&cache_path).unwrap();
        assert!(cache.queries.is_empty());
        let mut config = base_config(vec!["receipt 2024", "invoice 2024"]);
        config.cache_path = Some(cache_path.clone());

        let mut sleeps = Vec::new();
        let mut live_calls = Vec::new();
        let (report, modified) = execute_batch(
            &config,
            &mut cache,
            now,
            |q, _, _, _| {
                live_calls.push(q.to_owned());
                let items = match q {
                    "receipt 2024" => vec![
                        sample_photo("P1", Some("2024-05-10T10:00:00Z"), Some("r1.jpg")),
                        sample_photo("P2", Some("2024-03-01T08:00:00Z"), Some("r2.jpg")),
                    ],
                    _ => vec![sample_photo(
                        "P1",
                        Some("2024-05-10T10:00:00Z"),
                        Some("r1.jpg"),
                    )],
                };
                Ok(sample_result(q, items, "complete"))
            },
            |d| sleeps.push(d),
        )
        .unwrap();

        assert!(modified);
        assert_eq!(live_calls, vec!["receipt 2024", "invoice 2024"]);
        assert_eq!(sleeps, vec![Duration::from_millis(2500)]);
        assert_eq!(report.live_queries.len(), 2);
        assert!(report.cache_hit_queries.is_empty());
        assert_eq!(report.items[0].id, "P1");
        assert_eq!(report.items[0].hit_count, 2);

        cache.save_atomic(&cache_path).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&cache_path).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode, 0o600);
        }

        // Second run: reload cache, 100% cache hit, 0 live calls, 0 sleeps.
        let mut reloaded = SearchCache::load(&cache_path).unwrap();
        let mut sleeps2 = Vec::new();
        let mut live_calls2 = Vec::new();
        let (report2, modified2) = execute_batch(
            &config,
            &mut reloaded,
            now + chrono::Duration::hours(1),
            |q, _, _, _| {
                live_calls2.push(q.to_owned());
                unreachable!("should not run live query on fresh cache hit")
            },
            |d| sleeps2.push(d),
        )
        .unwrap();
        assert!(!modified2);
        assert!(live_calls2.is_empty());
        assert!(sleeps2.is_empty());
        assert_eq!(
            report2.cache_hit_queries,
            vec!["receipt 2024", "invoice 2024"]
        );
        assert_eq!(report2.items.len(), 2);

        // Third run: add a third query while keeping earlier cache entries intact (merge).
        let mut config3 = base_config(vec!["receipt 2024", "vacation 2024"]);
        let mut sleeps3 = Vec::new();
        let mut live_calls3 = Vec::new();
        let (report3, modified3) = execute_batch(
            &config3,
            &mut reloaded,
            now + chrono::Duration::hours(2),
            |q, _, _, _| {
                live_calls3.push(q.to_owned());
                Ok(sample_result(
                    q,
                    vec![sample_photo(
                        "P3",
                        Some("2024-08-15T12:00:00Z"),
                        Some("v3.jpg"),
                    )],
                    "complete",
                ))
            },
            |d| sleeps3.push(d),
        )
        .unwrap();
        assert!(modified3);
        assert_eq!(live_calls3, vec!["vacation 2024"]);
        assert!(sleeps3.is_empty(), "single live query must not sleep");
        assert_eq!(report3.cache_hit_queries, vec!["receipt 2024"]);
        assert_eq!(report3.live_queries, vec!["vacation 2024"]);
        assert!(
            reloaded.queries.contains_key("recent|30|invoice 2024"),
            "unrelated cached query must be preserved"
        );

        // Fourth run: TTL expired (30h > 24h) or --refresh forces live query.
        config3.queries = vec!["invoice 2024".into()];
        config3.refresh = true;
        let mut refreshed = false;
        let (_, modified4) = execute_batch(
            &config3,
            &mut reloaded,
            now + chrono::Duration::hours(3),
            |q, _, _, _| {
                refreshed = true;
                Ok(sample_result(
                    q,
                    vec![sample_photo(
                        "P1",
                        Some("2024-05-10T10:00:00Z"),
                        Some("r1.jpg"),
                    )],
                    "complete",
                ))
            },
            |_| {},
        )
        .unwrap();
        assert!(refreshed);
        assert!(modified4);

        // Fifth run: --cache-only with no queries returns all cached items with 0 network calls.
        let mut offline_cfg = base_config(vec![]);
        offline_cfg.cache_only = true;
        let (offline_report, offline_mod) = execute_batch(
            &offline_cfg,
            &mut reloaded,
            now + chrono::Duration::hours(100),
            |_, _, _, _| unreachable!("cache-only must never call network"),
            |_| unreachable!("cache-only must never sleep"),
        )
        .unwrap();
        assert!(!offline_mod);
        assert_eq!(offline_report.items.len(), 3);
        assert_eq!(offline_report.items[0].id, "P1");
        assert_eq!(offline_report.items[0].hit_count, 2);
    }

    #[test]
    fn filters_dates_locally_and_ranks_by_hits_then_newest_then_id() {
        let mut cache = SearchCache::new();
        let now = Utc::now();
        let mut config = base_config(vec!["q1", "q2", "q3"]);
        config.dates = DateRange::parse(Some("2024-04-01"), Some("2024-09-30")).unwrap();
        config.min_hits = 2;
        config.delay_ms = 0;

        let (report, _) = execute_batch(
            &config,
            &mut cache,
            now,
            |q, _, _, _| {
                let items = match q {
                    "q1" => vec![
                        sample_photo("B_OLD", Some("2024-05-01T10:00:00-04:00"), None),
                        sample_photo("A_NEW", Some("2024-08-01T10:00:00-04:00"), None),
                        sample_photo("C_SAME_TIME_B", Some("2024-08-01T10:00:00-04:00"), None),
                        sample_photo("OUT_OF_RANGE", Some("2023-12-31T23:59:59Z"), None),
                        sample_photo("NO_DATE", None, None),
                        sample_photo("ONE_HIT", Some("2024-06-01T10:00:00Z"), None),
                    ],
                    "q2" => vec![
                        sample_photo("B_OLD", Some("2024-05-01T10:00:00-04:00"), None),
                        sample_photo("A_NEW", Some("2024-08-01T10:00:00-04:00"), None),
                        sample_photo("C_SAME_TIME_B", Some("2024-08-01T10:00:00-04:00"), None),
                        sample_photo("OUT_OF_RANGE", Some("2023-12-31T23:59:59Z"), None),
                        sample_photo("NO_DATE", None, None),
                    ],
                    _ => vec![sample_photo(
                        "B_OLD",
                        Some("2024-05-01T10:00:00-04:00"),
                        None,
                    )],
                };
                Ok(sample_result(q, items, "complete"))
            },
            |_| {},
        )
        .unwrap();

        let ids: Vec<&str> = report.items.iter().map(|p| p.id.as_str()).collect();
        // B_OLD has 3 hits, so it ranks first even though it is older.
        // A_NEW and C_SAME_TIME_B both have 2 hits and identical timestamp -> sorted by id asc.
        // OUT_OF_RANGE, NO_DATE, and ONE_HIT are excluded.
        assert_eq!(ids, vec!["B_OLD", "A_NEW", "C_SAME_TIME_B"]);
        assert_eq!(report.items[0].hit_count, 3);
        assert_eq!(report.items[0].matched_queries, vec!["q1", "q2", "q3"]);
        assert_eq!(report.items[1].hit_count, 2);
    }

    #[test]
    fn stops_immediately_on_resource_exhausted_over_fake_server_and_saves_partial_cache() {
        let dir = tempfile::tempdir().unwrap();
        let cache_path = dir.path().join("partial-cache.json");

        // Fake server: query 1 succeeds (EzkLib + EWgK9e), query 2 returns RPC code 8.
        // Query 3 must NEVER be sent to the server.
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let endpoint = format!("http://{}", listener.local_addr().unwrap());

        let page1 = json!([[[
            "AF1QipSavedBeforeLimit",
            ["https://lh3.googleusercontent.com/test", 1200, 800],
            1_715_000_000_000_i64,
            null,
            0
        ]]]);
        let filenames1 = json!([[
            null,
            [[
                "AF1QipSavedBeforeLimit",
                [null, null, null, "receipt_2024.jpg"]
            ]]
        ]]);

        let server = std::thread::spawn(move || {
            let responses = [
                (
                    "EzkLib",
                    json!([["wrb.fr", "EzkLib", page1.to_string()]]).to_string(),
                ),
                (
                    "EWgK9e",
                    json!([["wrb.fr", "EWgK9e", filenames1.to_string()]]).to_string(),
                ),
                (
                    "EzkLib",
                    r#"[["wrb.fr","EzkLib",null,null,null,[8]]]"#.to_owned(),
                ),
            ];
            for (expected_rpc, body) in responses {
                let (mut stream, _) = listener.accept().unwrap();
                let mut reader = BufReader::new(&mut stream);
                let mut line = String::new();
                reader.read_line(&mut line).unwrap();
                assert!(
                    line.contains(&format!("rpcids={expected_rpc}")),
                    "unexpected request: {line}"
                );
                let mut length = 0;
                loop {
                    line.clear();
                    reader.read_line(&mut line).unwrap();
                    if line == "\r\n" {
                        break;
                    }
                    if let Some(v) = line.to_ascii_lowercase().strip_prefix("content-length:") {
                        length = v.trim().parse().unwrap();
                    }
                }
                let mut req_body = vec![0; length];
                reader.read_exact(&mut req_body).unwrap();
                write!(
                    stream,
                    "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                )
                .unwrap();
            }
        });

        let mut client = PhotosClient::new_for_test(endpoint);
        let mut cache = SearchCache::load(&cache_path).unwrap();
        let mut config = base_config(vec!["receipt 2024", "invoice 2024", "vacation 2024"]);
        config.cache_path = Some(cache_path.clone());
        config.delay_ms = 2500;

        let mut sleeps = Vec::new();
        let (report, modified) = execute_batch(
            &config,
            &mut cache,
            Utc::now(),
            |q, sort, limit, max_seconds| {
                client.search_people(
                    q,
                    &[],
                    &[],
                    SearchOptions {
                        limit,
                        all: false,
                        sort: Some(sort),
                        max_seconds,
                        dates: DateRange::default(),
                        fail_fast_on_rate_limit: true,
                    },
                    None,
                )
            },
            |d| sleeps.push(d),
        )
        .unwrap();

        server.join().unwrap();

        assert!(modified);
        assert!(report.rate_limited);
        assert!(report
            .rate_limit_error
            .as_deref()
            .unwrap_or("")
            .contains("RESOURCE_EXHAUSTED"));
        assert_eq!(report.completed_queries, vec!["receipt 2024"]);
        assert_eq!(report.live_queries, vec!["receipt 2024"]);
        assert_eq!(
            report.remaining_queries,
            vec!["invoice 2024", "vacation 2024"]
        );
        assert_eq!(report.items.len(), 1);
        assert_eq!(report.items[0].id, "AF1QipSavedBeforeLimit");
        assert_eq!(
            report.items[0].filename.as_deref(),
            Some("receipt_2024.jpg")
        );
        assert_eq!(sleeps, vec![Duration::from_millis(2500)]);

        // Partial cache save preserves query 1 so a later --cache-only run sees it.
        cache.save_atomic(&cache_path).unwrap();
        let reloaded = SearchCache::load(&cache_path).unwrap();
        assert!(reloaded.queries.contains_key("recent|30|receipt 2024"));
        assert!(!reloaded.queries.contains_key("recent|30|invoice 2024"));
        assert!(reloaded.items.contains_key("AF1QipSavedBeforeLimit"));
    }
}
