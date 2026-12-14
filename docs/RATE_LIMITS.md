# Google Photos rate limits and timeouts

The CLI uses Google Photos' web endpoints. The figures below describe the CLI
and observed responses from those endpoints. Google did not disclose a numeric
search quota, how it is scoped, or when it resets.

## Observed on November 9, 2026

- During live testing, keyword searches in both sort modes began returning HTTP
  200 with a framed RPC error, code 8 (`RESOURCE_EXHAUSTED`). Multiple keywords
  failed while the signed-in session and people lookup still worked.
- Importing the Chrome session again did not restore keyword search. Both modes
  were still limited after a 45-second cooldown. The cooldown was a test
  interval. Google supplied no reset time.

## Observed on December 12, 2026

- Running ~20-30 distinct keyword searches back-to-back, especially with
  multi-page pagination (3-5 pages per query, roughly 60-100+ search RPCs over
  a few minutes), triggered `RPC code 8: RESOURCE_EXHAUSTED` across subsequent
  keyword searches.
- Launching multiple `google-photos-web-cli search` processes in parallel
  (6-8 concurrent subprocesses) accelerated throttling and caused per-command
  timeouts. The CLI's built-in 350 ms RPC spacing only applies within a single
  process, not across concurrent processes.
- Combining a text query with `--from` / `--to` multiplies RPC work because the
  CLI verifies capture-date metadata locally across up to 100 candidates per
  query.
- Very broad single-word terms (for example `"medical"` or `"pharmacy"`) can
  stall and hit `stop_reason: time_limit` with 0 items under `--sort recent`,
  whereas `--sort relevant` returns results quickly.
- **Downloads stayed unaffected:** While keyword search returned
  `RESOURCE_EXHAUSTED`, full-size `download` calls continued working without
  throttling (70+ consecutive downloads succeeded with 0 errors).
- **Cooldown duration:** After tripping `RESOURCE_EXHAUSTED`, a single small
  query (`--limit 10`) briefly succeeded ~25 minutes later, but immediately
  starting another batch tripped `RESOURCE_EXHAUSTED` again on the first query.
  Follow-up testing on December 13-14, 2026 showed keyword searches were still
  returning `RESOURCE_EXHAUSTED` **17.5 hours** after the burst, and recovered
  after **24+ hours**. Plan on a 24-hour (or longer) rolling cooldown once the
  account-level keyword-search quota is exhausted.
- **Date-only timeline scans use a separate quota:** Even while keyword search
  was returning `RESOURCE_EXHAUSTED` (17.5 hours into the cooldown), date-only
  chronological scans (`search --from YYYY-MM-DD --to YYYY-MM-DD --limit 5`,
  with no keyword) succeeded normally in ~3 seconds.
- **Long multi-word phrases + year under `--sort recent`:** Across December
  12-14, 2026, 2-word queries (`"<vendor> 2025"`, `"<portal> 2024"`) succeeded
  immediately, while 4-word phrase + year queries (`"after visit summary 2025"`,
  `"explanation of benefits 2025"`) immediately returned `RPC code 8:
  RESOURCE_EXHAUSTED` under `--sort recent`, even after a 27-hour wait. Keep
  year-scoped `--sort recent` queries short (1-2 words plus the year).

## Staying under the search quota

For multi-query or multi-year sweeps, prefer `google-photos-web-cli search-batch`:

```bash
google-photos-web-cli search-batch "receipt" "invoice" --year 2024 --delay-ms 2500 --json
google-photos-web-cli search-batch --cache-only --from 2024-01-01 --to 2024-12-31 --json
```

`search-batch` automates the cache-first workflow: it reuses one session, paces live queries
sequentially (default `--delay-ms 2500`), serves fresh cached `(query, sort, limit)` entries
with zero RPCs, filters `--from` / `--to` locally on `taken_at`, and stops immediately on
`RESOURCE_EXHAUSTED` / HTTP 429 while saving already-completed queries to disk.

When scripting multi-query or multi-year sweeps, follow these patterns to avoid
tripping `RESOURCE_EXHAUSTED`:

1. **Run searches sequentially, never in parallel.** Use a single worker and
   sleep **2-5 seconds** between separate CLI invocations (the CLI's 350 ms
   spacing only applies inside one process).
2. **Stop immediately on `RESOURCE_EXHAUSTED` or empty pages.** If stderr
   reports `RPC code 8` / `RESOURCE_EXHAUSTED`, or a paginated response returns
   `items: []`, abort the remaining queries right away instead of retrying or
   continuing to paginate.
3. **Avoid `--from` / `--to` on text searches.** Run text queries with
   `--sort recent --limit 30 --json` (no date flags) and filter `taken_at`
   locally in your script. For short recent windows (for example the last 7-30
   days), prefer a single **date-only** timeline search
   (`search --from YYYY-MM-DD --to YYYY-MM-DD --all --json`), which uses
   Google's chronological feed (100 items per page) instead of running dozens of
   keyword RPCs.
4. **Scope deep historical searches server-side with year terms.** Instead of
   paginating 5-10 pages backward through recent years, include the year in the
   query (for example `"receipt 2024"` or `"statement 2024"`) and fetch one
   page (`--limit 30`).
5. **Use specific entity or phrase queries under `--sort recent`.** Specific
   multi-word phrases and vendor/organization names return in 2-5 seconds and
   often reach years back in a single page. Reserve `--sort relevant` for
   broader single-word terms that stall under `--sort recent`.
6. **Cache raw search JSON to disk.** One `--limit 30` pass on specific queries
   often surfaces matches from prior years. Saving the raw JSON lets you triage
   and download older items later with zero additional search RPCs.
7. **Cap batch sizes per session.** Keep a single run to roughly **15-20 search
   RPCs** (one page per query), and split multi-year backfills across separate
   sessions or days.

## How searches retry

Searches retry RPC code 8 and HTTP 429. They honor `Retry-After` in seconds or as
an HTTP date. Without a usable header, waits start at 1 second, double after each
rejection, and cap at 30 seconds. If a wait would consume the remaining search
budget, the CLI stops and returns collected matches and a page token, even when
the first page was limited. If resolving a person's name takes the full budget,
retry with the same filters and reuse any token supplied to that command.

Resume with the same query, filters, account, and sort, plus `--page-token TOKEN`.
Searches may omit filenames when their time budget expires. Authentication setup
and media downloads have separate timeouts.

## CLI limits

| Setting | Value |
| --- | --- |
| Spacing between web RPCs | At least 350 ms within one CLI process |
| Connection timeout | 20 seconds |
| HTTP request timeout | 120 seconds |
| Search time budget | 120 seconds by default, adjustable with `--max-seconds` |
| Normal search | Up to 50 pages, 20 results by default, and 100 candidates when local filtering is needed |
| Search with `--all` | Up to 1,000 pages and 10,000 results by default, subject to the time budget |

The search budget covers search requests and retry delays. The CLI can stop early
when Google asks it to wait longer than the remaining budget. Google applies its
own limits independently.

Google publishes separate [Picker and Library API quotas](https://developers.google.com/photos/overview/api-limits-quotas)
for OAuth projects. Those quotas apply to the public developer APIs. This CLI
uses the browser's search endpoint, whose quota is unknown.
