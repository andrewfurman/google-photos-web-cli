# google-photos-web-cli

An unofficial **Rust CLI for Google Photos**. Search your library the way you would in Google Photos,
inspect camera/location/people metadata and every detected face, tag an untagged face with an existing
person, download full-size photos and videos, upload files from your computer, create albums, and change
when photos were taken.
The command is `google-photos-web-cli`.

**macOS, Linux, and Windows** support portable session and cookie-file imports.
Direct import from Chrome's encrypted cookie database is currently macOS-only.
The project is not affiliated with or endorsed by Google.

## Install

> v0.6.0 adds `auth keepalive`, which rotates Google's short-lived sign-in cookie so a session used only
> by this CLI can last for months. See [Keeping a session alive](docs/SESSION_REFRESH.md).

> Renamed in v0.5.0: the repo was `google-photos-CLI` and the command was `gphotos`. Sessions saved in
> `~/.config/gphotos/.env` are still found, and `GPHOTOS_SESSION` / `GPHOTOS_SESSION_FILE` keep their names.
> New sessions are saved in `~/.config/google-photos-web-cli/.env` (the platform config directory).

Install a current stable Rust toolchain from [rustup.rs](https://rustup.rs/), then:

```bash
cargo install --locked --git https://github.com/andrewfurman/google-photos-web-cli
```

Cargo places `google-photos-web-cli` in `~/.cargo/bin` (`%USERPROFILE%\.cargo\bin` on Windows).
Add that directory to your PATH if needed. From a checkout:

```bash
cargo install --locked --path cli
```

## Authenticate once

Choose one method. No Google Cloud project, API key, or Google password is needed.

### Import Chrome on macOS

Sign in at [Google Photos](https://photos.google.com/) in Chrome, then:

```bash
google-photos-web-cli auth chrome
```

macOS may ask for **Chrome Safe Storage** access to decrypt the browser cookies.
Searches may also need this permission when refreshing an expired session.
The validated session is saved in a private `.env` file.

For a different Chrome profile or Google account:

```bash
google-photos-web-cli auth chrome --profile "Profile 1" --account 1
```

`--profile` is the Chrome profile directory shown at `chrome://version`.
`--account` is independently the `N` in `photos.google.com/u/N/`; it defaults to 0.

### Import browser cookies on any platform

Export your own Google Photos cookies in the **Netscape `cookies.txt` format**
using a browser tool you trust, then:

```bash
google-photos-web-cli auth cookies /path/to/cookies.txt
```

This works on macOS, Linux, and Windows. Only unexpired cookies applicable to
Google Photos are imported. The source file is not deleted; remove it yourself
if no longer needed. Chrome/Google session protections may prevent reuse in some
cases; the CLI reports authentication failure rather than bypassing protections.

### Copy one session value to another machine

After authenticating on one machine:

```bash
google-photos-web-cli auth export --output session.env
```

Copy that file securely to your other machine, install `google-photos-web-cli`, and run:

```bash
google-photos-web-cli auth import /path/to/session.env
google-photos-web-cli auth status
```

The file has **one value**:

```dotenv
GPHOTOS_SESSION=gphotos_v1_REPLACE_WITH_YOUR_EXPORTED_SESSION
```

This is an encoded bundle of cookies and account selection, **not a permanent
Google API token**. Encoding is not encryption. Possession of the value grants
session access. Google may expire it, rotate cookies, or require verification
after a change of machine or IP address. A copied session is not guaranteed to
work forever or on every machine. The CLI fetches its current request token from
Google Photos when it connects.

For quick clipboard copying, `google-photos-web-cli auth export --token` prints only the value:

```bash
# macOS; on Linux use wl-copy/xclip, or on Windows use clip/Set-Clipboard
google-photos-web-cli auth export --token | pbcopy
```

A file containing just that value can also be imported with `google-photos-web-cli auth import`.
Normal commands never print the value. Avoid sharing it in issues or shell history.

## Search, inspect, and download

Pass a single phrase to `google-photos-web-cli search`, just like typing into the Google Photos
search bar. Use names, places, dates, objects, or a mix of them.

```bash
google-photos-web-cli search "birthday cake"
google-photos-web-cli search "Philadelphia October 2026"
google-photos-web-cli search "Emma and Lucy at the beach"
```

Use a photo ID from the results to inspect its metadata or download it:

```bash
google-photos-web-cli inspect PHOTO_ID
google-photos-web-cli inspect PHOTO_ID --json
google-photos-web-cli download PHOTO_ID --dir ./photos
google-photos-web-cli download PHOTO_ID --output ./exact-filename.jpg --json

# Download each displayed search result
google-photos-web-cli search "Paris 2025" --limit 10 --download ./photos
```

### Batch search with pacing and a persistent local cache

For multi-query sweeps (such as searching several keywords or a query list file across a year),
use `search-batch`. It runs queries strictly sequentially in one reused session with a default
2.5-second pause (`--delay-ms 2500`) between live queries, caches results locally
(`<cache_dir>/google-photos-web-cli/search-cache.json`, 24-hour TTL by default), and stops
immediately on `RESOURCE_EXHAUSTED` / HTTP 429 while preserving completed queries in the cache.

```bash
# Run multiple queries scoped to a year, paced at 2.5s between live queries
google-photos-web-cli search-batch "receipt" "invoice" --year 2024 --json

# Read queries from a file (one per line; blank lines and # comments ignored)
google-photos-web-cli search-batch --query-file queries.txt --delay-ms 2500 --limit 30 --json

# Filter capture dates locally and require photos that matched at least 2 queries
google-photos-web-cli search-batch "vacation" "beach" --from 2024-06-01 --to 2024-08-31 --min-hits 2

# Query and filter the local cache offline with zero network RPCs
google-photos-web-cli search-batch --cache-only --from 2024-01-01 --to 2024-12-31 --json

# Force a live refresh while merging new results into the cache
google-photos-web-cli search-batch "receipt" --year 2024 --refresh
```

Results are deduplicated by photo ID and ranked by `hit_count` descending (multi-query matches
first), then `taken_at` descending. `--from` and `--to` filter `taken_at` locally after fetching
or cache lookup so they never trigger slow server-side per-photo metadata verification.

## Advanced search options

### Add text terms in scripts

Free-form query meaning and synonyms are Google's. The CLI does not geocode a
place name, expand "Philly" itself, or run its own image-content classifier.
For clearer scripts, these flags add text to the same Google query:

```bash
google-photos-web-cli search --location "Philadelphia, Pennsylvania"
google-photos-web-cli search --location Philly --tag "birthday cake"
```

`--tag` means a content/tag **search phrase**, not a separate Google custom-tag
API or a guaranteed exact object predicate. Repeated `--tag` terms are joined
with the other query text. `--location` is not a strict GPS boundary filter.

### Tagged people: require everyone in the same photo

`--person` resolves a unique full or partial name from Google's **People & Pets
face groups**. Repeat it for **AND**, not OR: every selected person must be tagged
in each returned photo. Example people below are placeholders; use the names
shown by `google-photos-web-cli people` for your own library.

```bash
google-photos-web-cli people --name Emma
google-photos-web-cli search --person "Emma Example" --person "Lucy Example" --all --limit 500
google-photos-web-cli search beach --person "Emma Example" --person "Lucy Example" --all
```

Ambiguous names produce an error instead of choosing someone silently. Use the
full name or exact IDs; repeated `--person-id` filters also require **all** IDs.
Duplicate constraints are removed. `--include-unnamed` on `people` lists unnamed
groups too. That command reports the groups Google returned, not a guaranteed
exhaustive inventory.

People-only searches start from a Google face-group result set. Multiple-person
searches verify the exact IDs in each photo's metadata. Person+keyword searches
verify the selected IDs on keyword results, since Google's combined filter is
unreliable. Metadata is fetched in read-only batches of at most 20 photos to make
long lists practical. Unknown people metadata is excluded and counted; no names
are inferred from image recognition, filenames, captions, or photo ownership.

### Explicit date ranges

Date phrases can be part of the browser-style query. For exact inclusive bounds:

```bash
google-photos-web-cli search --from 2026-10-01 --to 2026-10-31 --all
google-photos-web-cli search Philly --from 2026-01-01 --to 2026-12-31 --all
google-photos-web-cli search --person "Emma Example" --person "Lucy Example" --from 2026-10-01 --to 2026-10-31 --all
```

Bounds must be valid `YYYY-MM-DD` dates, with `--from` on or before `--to`. The CLI
checks **capture dates in each photo's returned timezone**; it does not use upload
dates. A missing capture date is excluded and counted. Google Photos may group
very early-morning photos under the prior day in its UI; the explicit CLI bounds
use the returned calendar date.

When only dates and/or people are specified, the CLI reads Google's descending
capture-date timeline, positioned near `--to`, and verifies the selected dates and
people. When query/location/content text is present, Google supplies matching
photos and the CLI verifies the date bounds on those results. Dates and people
are strict checks; text/place/content interpretation remains Google's.

### Photo metadata

`google-photos-web-cli inspect PHOTO_ID --json` returns the metadata exposed by the web API:

- Filename, caption (`caption`, also preserved as `description`), capture/upload date/time with timezone, dimensions, file size, and media type.
- Camera manufacturer/model, lens when available, focal length, aperture, ISO, and exposure time.
- Latitude/longitude and Google Photos' location labels when available.
- Tagged face groups, albums, upload source, favorites/archive flags, storage quality and usage.
- Every detected face (`faces`), tagged or not: a left-to-right `index`, the stable `face_id`,
  a normalized `box` (`left`/`top`/`right`/`bottom`, 0–1), `box_px` in pixels, and the
  assigned face group (`person`, `tagged`). `faces_status=not_returned` means Google sent no face list.
- Video duration and Live Photo presence when returned.

Missing values remain `null`; unavailable fields are not guessed. These fields
are Google's metadata, not a promise to expose every possible EXIF/IPTC tag.
A location may have been estimated or edited in Google Photos.

### Add photos to an album

```bash
google-photos-web-cli search "watercolor" --json
google-photos-web-cli albums
google-photos-web-cli album-add AF1QipExamplePhoto --album "Artwork" --dry-run
google-photos-web-cli album-add AF1QipExamplePhoto AF1QipSecondPhoto --album "Artwork" --yes
```

Pass photo IDs from search and an exact album title. If the title is shared by
multiple albums, pass the ID from `albums` using `--album-id` instead. Adding a
photo preserves its library and other album memberships. People with access to
a shared destination album can see photos added to it. Both commands support
`--json`. The CLI sends one write and checks Google's response for every
requested photo. If any are unconfirmed, check the destination before retrying.

### Upload photos and videos

```bash
google-photos-web-cli upload IMG_0001.jpg clip.mp4 --dry-run
google-photos-web-cli upload IMG_0001.jpg clip.mp4
google-photos-web-cli upload ./trip/*.jpg --album "Trip 2026" --create-album --json
```

`upload` does what "Import photos from your computer" does on photos.google.com, with
the same web session (no API key): a resumable upload to
`/_/upload/uploadmedia/interactive`, then one `mdpdU` request that creates the item.
For each file it reports the media key (the `PHOTO_ID` other commands take) and whether
it was a duplicate. Before uploading, the file's SHA-1 is checked against your library
(`swbisb`), and a file that is already there is not sent again, so re-running a batch is
safe. One failed file doesn't stop the others; the exit code is then 1. A rate limit or
expired session stops the remaining files.

- **Formats:** JPEG, PNG, GIF, WebP, HEIC/AVIF, BMP, TIFF/raw, MP4, MOV, AVI,
  MKV/WebM, WMV and MPEG, recognized by content.
- **Dates:** Google uses the file's EXIF capture date. Without one, it uses the
  file's modified time, so set the mtime first (`touch -d`) if it matters.
- **Quality:** uploads follow the account's backup quality setting. With
  Storage saver, Google stores a recompressed copy, not the original bytes.
- **Albums:** `--album TITLE` (exact, case-sensitive) or `--album-id ID` adds
  every uploaded or duplicate file after the uploads. `--create-album` creates the
  title if no album has it, and never makes a second album with the same title.
- **`--dry-run`** hashes the files and checks for duplicates and the album, but
  uploads and creates nothing.

### Create an album

```bash
google-photos-web-cli album-create "Trip 2026" --dry-run
google-photos-web-cli album-create "Trip 2026" AF1QipExamplePhoto --json
```

Creates an album with that exact title. If exactly one album already has the title,
that album is reused (JSON `created: false`). If several do, nothing changes. Photo
IDs given after the name are added to it.

### Rename an album

```bash
google-photos-web-cli album-rename --album "Family Photos 2026" "Family Photos 2025" --dry-run
google-photos-web-cli album-rename --album-id ALBUM_ID "Family Photos 2025" --json
```

The same edit as clicking an album's title on photos.google.com, typing, and pressing
Done (one `uF3Orb` request). Pick the album by its exact, case-sensitive title
(`--album`; refused if several albums have it) or by ID (`--album-id`: the ID from
`albums`, or the one in a `photos.google.com/album/ID` link; `albums --json` shows
both as `id` and `alt_id`). The rename is refused if another album already has exactly
the new title, unless `--allow-duplicate`; an album that already has it is left
unchanged. Afterwards the album list is read again and the command exits 1 if the
title did not change. Members of a shared album see the new title. There is no undo;
rename it back to the `old_title` printed (JSON: `status`, `album_id`, `alt_id`,
`old_title`, `title`).

### Change when photos were taken

```bash
google-photos-web-cli set-date PHOTO_ID --date 2026-11-22T10:00 --dry-run
google-photos-web-cli set-date PHOTO_ID_1 PHOTO_ID_2 --date "2026-11-22 10:00" --tz America/New_York
google-photos-web-cli set-date --album "Trip 2026" --date 2026-11-22T10:00 --keep-spacing --dry-run
google-photos-web-cli set-date --album-id ALBUM_ID --shift +1y --json
google-photos-web-cli set-date PHOTO_ID --date 2025-11-29T18:54:30-05:00     # put an old time back
```

The same edit as Info → Edit date & time on photos.google.com (one `DaSgWe` request per
50 photos). Pick photos by ID, or every item of one album with `--album TITLE` /
`--album-id ID`, and exactly one of:

- **`--date YYYY-MM-DD[THH:MM[:SS]]`** gives every photo that wall-clock time (a date
  alone means 00:00). The UTC offset comes from an offset written in the date
  (`-05:00`, `Z`), else `--offset ±HH:MM`, else `--tz ZONE` (IANA name; daylight saving
  applied for that date), else each photo keeps its current offset.
- **`--date … --keep-spacing`** moves the earliest photo to `--date` and every other
  photo by the same amount, like editing several selected photos at once in the web app.
- **`--shift AMOUNT`** moves each photo's own clock: `+1y`, `-1y2mo`, `+3d`, `-2h30m`,
  `+90s` (units `y`, `mo`, `w`, `d`, `h`, `m`, `s`); offsets stay as they are.

Each photo is listed with its old time, new time and status (`changed`, `unchanged`,
`would_change` with `--dry-run`, `failed`). After writing, every changed photo is read
back and compared with the requested time and offset; any mismatch is `failed` and the
exit code is 1. Photos already at the new time are not written. Google stores whole
seconds. There is no undo command: set the `old_taken_at` value printed for each photo.

### Tag a face with an existing person

`google-photos-web-cli tag` assigns one
detected face to an existing face group, the same edit as Info → People → Edit
faces → Add → person → Done on photos.google.com.

```bash
google-photos-web-cli inspect PHOTO_ID                                   # faces: [index] box  person|untagged
google-photos-web-cli tag PHOTO_ID --face 0 --person "Emma Example" --dry-run
google-photos-web-cli tag PHOTO_ID --face 0 --person "Emma Example"
google-photos-web-cli tag PHOTO_ID --face-id FACE_ID --person-id GROUP_ID --json
```

- `--person` must match exactly one named face group (same rules as `search --person`);
  ambiguous or unknown names fail. `--person-id` must be a group ID from `google-photos-web-cli people`.
- A face that is already tagged is refused unless `--force`; one already tagged with
  the same person is left alone. New people cannot be created or named here.
- `--dry-run` prints the exact request (`k9FTge` payload) and sends nothing.
- The write is sent once (never retried) and confirmed from Google's response.
- **Google Photos limitation (no manual face-box creation):** Neither the Google Photos web UI nor the `k9FTge` backend RPC supports drawing or creating a new face bounding box at custom coordinates. You can only tag faces that Google Photos' server-side detector has already boxed (returned in `inspect` with a `face_id`). If a person appears in a photo without a detected face box, the only workaround is to include their full name in the photo's description so Google Photos text search can still find it. *(Manually verified in the Google Photos web UI by Andrew Furman on Thursday, December 3, 2026.)*

### Pagination and long result lists

```bash
# Fetch a page, then use its next_page_token with the identical filters
google-photos-web-cli search "birthday cake" --limit 100 --json
google-photos-web-cli search "birthday cake" --limit 100 --json --page-token TOKEN

# Follow pages automatically; suitable for hundreds of matching photos
google-photos-web-cli search --person "Emma Example" --person "Lucy Example" --all --limit 500 --json

# Allow a longer run, or continue an interrupted/limited bulk search
google-photos-web-cli search --location Philly --all --limit 1000 --max-seconds 300 --json
google-photos-web-cli search --location Philly --all --limit 1000 --max-seconds 300 --json --page-token TOKEN
```

Without `--all`, the default is 20 matches, at most 50 pages, and up to 100
candidates when local verification is needed. With `--all`, the default caps are
10,000 matches, 1,000 Google pages, and a 120-second search time budget.
`--limit` accepts 1–10000; `--max-seconds` accepts 1–86400. Search requests and retry waits share this budget. If it runs out,
the CLI returns collected matches and a continuation token for remaining pages.

See [Google Photos rate limits and timeouts](docs/RATE_LIMITS.md) for observed
server responses (`RPC code 8: RESOURCE_EXHAUSTED`), CLI limits, how to retry
or resume, and batch-search patterns for staying under the search quota.

Text searches default to `--sort relevant`. Use `--sort recent` for Google's
recent matching set. These are separate result sets, like the sections in Chrome.
`--all` raises scan limits with either sort. To reproduce the old text-search
behavior of `--all`, use `--sort recent --all`. People-only and date-only
searches use recent capture-date ordering.

JSON includes `items`, `people`, `person_match: "all"`, `ordering`, `date_range`,
`candidates_checked`, missing-metadata counts, `complete`, `stop_reason`,
`pages_fetched`, and `next_page_token`. The legacy single `person` field is
preserved when one person is selected. A stopped search returns its collected
matches; `complete: false` and a cursor indicate more may be available. Reasons
include `result_limit`, `candidate_limit`, `time_limit`, and `page_limit`.

The CLI prints the stop reason and resume flags to stderr. Continue with the same
query, people, dates, account, and sort. You can change `--all` or the limits when
resuming. For a cursor from an older text search with `--all`, use `--sort recent`. Tokens
preserve offsets within a page and cannot be reused for different filters.
Duplicate results are removed within each run. Google's changing library/search
results can affect pagination between commands; this is not a snapshot or a
promise to enumerate every possible match. Missing metadata may exclude photos
even when the selected source result set is completely scanned.

### Downloads

Downloads prefer Google's **original** URL, falling back to its **full-size** URL.
A thumbnail is never substituted. JSON reports `representation`, saved absolute
path, byte count, and SHA-256. Storage Saver media can only be downloaded at the
quality Google currently stores; Live Photo motion components are not exported
separately. Some videos have no direct full-size URL in the response; those
return an explicit download error.

Files stream through a private temporary file and existing files are never
overwritten. Empty/truncated transfers are rejected. Filename collisions need a
different `--output` path. `search --download` retains successes, reports each
failure, and exits nonzero if any failed. JSON adds `downloads` and
`download_errors`; progress/errors go to stderr.

## Summarize a day or search with DeepSeek

`summary` (alias `day-summary`) opens `photos.google.com` in headless Chrome using your saved CLI
session cookies, zooms out so a dense single-page grid fits cleanly in one screenshot, and sends
that screenshot to OpenRouter for a ~300-word summary of the highlights.

```bash
# Summarize today's photos (default)
google-photos-web-cli summary
google-photos-web-cli day-summary --date 2026-12-04
google-photos-web-cli summary --date yesterday --json

# Summarize any search query or date range
google-photos-web-cli summary "December 2005"
google-photos-web-cli summary --query "December 2005" --zoom 0.45
google-photos-web-cli summary --from 2026-11-01 --to 2026-11-07 --json
```

Useful flags:

- `--date today|yesterday|YYYY-MM-DD`: summarize a single day (defaults to `today` when no query or range is given).
- `--from YYYY-MM-DD` / `--to YYYY-MM-DD`: summarize a date range (can also be combined with a query).
- `--zoom FLOAT` (default `0.5`) and `--viewport WIDTHxHEIGHT` (default `1920x1400`): adjust grid density.
- `--save-screenshot PATH`: optionally write the captured PNG screenshot to disk.
- `--chrome PATH` (or `GPHOTOS_CHROME_BIN`): override the Chrome/Chromium executable path.
- `--json`: return structured JSON with `query`, `date`, `from`, `to`, `url`, `model`, `provider`, `upstream_provider`, `latency_ms`, `screenshot_bytes`, and `analysis`.

Configuration (read from environment variables first, then from the CLI's `.env` file):

- `OPENROUTER_API_KEY` (required): your OpenRouter API key.
- `OPENROUTER_VISION_MODEL` (optional, default `deepseek/deepseek-v4.1-flash-1017`): vision model ID.
- `OPENROUTER_VISION_PROVIDER` (optional, default `baseten/fast`): pins OpenRouter provider routing with `allow_fallbacks: false` (set to `""` to let OpenRouter choose automatically, or pass a JSON object).
- `OPENROUTER_VISION_REASONING` (optional, default `off`): sends `{"enabled": false}` by default (set to `""` to omit, an effort like `low`, or a JSON object).

## Session file and sample.env

The root [sample.env](sample.env) contains placeholder settings for
`GPHOTOS_SESSION`, `OPENROUTER_API_KEY`, and optional `OPENROUTER_VISION_*`
overrides. It does not contain usable credentials.

The default saved session file is:

| Platform | Location |
| --- | --- |
| macOS | `~/Library/Application Support/google-photos-web-cli/.env` |
| Linux | `$XDG_CONFIG_HOME/google-photos-web-cli/.env`, or `~/.config/google-photos-web-cli/.env` |
| Windows | `%APPDATA%\google-photos-web-cli\.env` |

Unix files are created with mode `0600`; Windows exports restrict the file ACL
to the current user. These files contain credentials in plaintext and should be
kept private. There is no telemetry or project backend; requests go directly to
Google. Session files, cookie files, account captures, and photos are never part
of the public repository.

To keep an ignored `.env` beside your checkout instead:

```bash
cp sample.env .env
google-photos-web-cli --session-file .env auth chrome  # macOS
# Or: google-photos-web-cli --session-file .env auth cookies /path/to/cookies.txt
google-photos-web-cli --session-file .env search "birthday cake"
```

Use `--session-file PATH` for each command, or set `GPHOTOS_SESSION_FILE` once in
your shell. A local `.env` is not automatically discovered from arbitrary working
directories. `GPHOTOS_SESSION` can also be supplied directly as an environment
variable for ephemeral use; cookie updates cannot be written back to the parent
shell's environment variable.

### Session lifetime and refresh

There is **no reliable single lifetime** for `GPHOTOS_SESSION`. It packages cookies
with different expiry rules, and Google can expire or revoke access earlier than
any listed cookie expiry. It is not a permanent API token. This browser-session
method has no supported OAuth refresh token or guaranteed renewal endpoint.
`google-photos-web-cli auth status` checks current usability rather than promising a future
expiry date.

On macOS, a search can refresh a session saved by `google-photos-web-cli auth chrome`. It
tries once when Google reports an authentication failure, using the saved Chrome
profile and verifying the Google account before saving. Chrome must still be
signed in, and macOS may prompt for Chrome Safe Storage access. Run
`google-photos-web-cli auth chrome` once after upgrading to enable this for an older session.
Cookie-file imports, portable imports, and sessions supplied via the environment
use manual refresh.

If automatic refresh is unavailable or fails:

1. Open Google Photos in your browser and sign in or complete Google's verification.
2. Import fresh cookies: `google-photos-web-cli auth chrome` on macOS, or `google-photos-web-cli auth cookies FILE` on any supported platform.
3. Run `google-photos-web-cli auth status` to verify access.
4. Export a new file with `google-photos-web-cli auth export --output new-session.env`; import it on the other machine with `google-photos-web-cli auth import new-session.env`.

Normal file-based commands persist cookie updates. Browser activity does not
guarantee an imported copy stays valid: a copy shared with a still-open, signed-in
browser is typically signed out within minutes, because both rotate the same
short-lived `__Secure-1PSIDTS` cookie. If it expires, sign in in your browser and
import fresh cookies/session data.

For a long-lived session, give the CLI its own sign-in (a separate browser profile
that you close after importing; on a Linux server use
[`scripts/novnc-signin.sh`](scripts/novnc-signin.sh)) and run
`google-photos-web-cli auth keepalive --quiet` every ~10 minutes from cron or a
systemd timer. It POSTs Google's `RotateCookies` endpoint, saves the renewed
cookies atomically, and runs the `auth status` check. Details, sources and caveats:
[Keeping a session alive](docs/SESSION_REFRESH.md).

```bash
google-photos-web-cli auth status
google-photos-web-cli auth keepalive --quiet   # every ~10 minutes; see docs/SESSION_REFRESH.md
google-photos-web-cli logout
```

Logout clears the selected local session file; it does not revoke exported copies
or sign your browser out. Unset `GPHOTOS_SESSION` too if you supplied it in your shell.
For users upgrading from version 0.1, `google-photos-web-cli auth migrate-keychain` performs a
one-time macOS Keychain import. Search uses Chrome Safe Storage only when
refreshing an expired local Chrome session.

## Help

Help works offline and never reads session credentials. Every command has an
`Examples:` section and documents every flag.

```bash
google-photos-web-cli              # same as --help: setup, commands, examples
google-photos-web-cli help search  # or: google-photos-web-cli search --help
google-photos-web-cli help tag
google-photos-web-cli help auth export
```

Quick examples (placeholder values):

```bash
google-photos-web-cli auth chrome                       # macOS; any OS: auth cookies cookies.txt
google-photos-web-cli auth status
google-photos-web-cli search "birthday cake"
google-photos-web-cli search --person "Jane Doe" --from 2026-10-01 --to 2026-10-31
google-photos-web-cli search beach --all --json > results.json
google-photos-web-cli inspect AF1QipExamplePhotoId --json
google-photos-web-cli download AF1QipExamplePhotoId --dir ./photos
google-photos-web-cli tag AF1QipExamplePhotoId --face 0 --person "Jane Doe" --dry-run
google-photos-web-cli upload IMG_0001.jpg --album "Trip 2026" --create-album --dry-run
google-photos-web-cli set-date --album "Trip 2026" --date 2026-11-22T10:00 --keep-spacing --dry-run
```

Exit codes: 0 success, 1 runtime error, 2 bad command line (the error ends with
a pointer to the relevant `--help`). Only `upload`, `album-create`, `album-add`,
`album-rename`, `tag` and `set-date` change your library; preview them with `--dry-run`.

| Command | Purpose |
| --- | --- |
| `auth chrome` | Import Chrome cookies on macOS |
| `auth cookies FILE` | Import Netscape cookies on any supported platform |
| `auth import FILE` | Import an exported `.env` or session-value file |
| `auth export --output FILE` | Export one portable value to a new private file |
| `auth export --token` | Explicitly print the copyable session value |
| `auth status [--json]` | Validate authentication without displaying credentials |
| `auth keepalive [--quiet]` | Rotate the short-lived sign-in cookies, save them, and verify (cron every ~10 min) |
| `auth migrate-keychain` | Migrate an existing 0.1 session on macOS |
| `logout` / `auth logout` | Clear the selected local session file |
| `people [--name NAME]` | List Google's returned face groups |
| `search [QUERY]` | One search interface for text, repeated people, locations, content phrases, dates, and pagination |
| `inspect PHOTO_ID` | Read photo metadata, people tags, and every detected face |
| `tag PHOTO_ID --face N --person NAME` | Tag one detected face with an existing person (writes; `--dry-run` available) |
| `download PHOTO_ID` | Save full-size media |
| `albums [--json]` | List albums offered by the Add to album picker |
| `album-add PHOTO_ID... --album TITLE --yes` | Add photos to an existing album (writes; `--dry-run` available) |
| `album-create NAME [PHOTO_ID...]` | Create an album, or reuse the one with that exact title (writes; `--dry-run` available) |
| `album-rename (--album TITLE \| --album-id ID) NEW_TITLE` | Rename an album; refuses ambiguous titles and duplicates, verified by reading back (writes; `--dry-run` available) |
| `upload FILE... [--album TITLE [--create-album]]` | Upload photos/videos; reports media key and duplicate per file (writes; `--dry-run` available) |
| `set-date PHOTO_ID... \| --album TITLE (--date DATETIME [--keep-spacing] \| --shift AMOUNT)` | Change capture date/time; verified by reading back (writes; `--dry-run` available) |

## Limitations and troubleshooting

This uses Google's undocumented web API because the official Library API does
not provide general reading/search access to an existing library. Google can
change it without notice. Automated access may be restricted under
[Google's terms](https://policies.google.com/terms).

- **Authentication expired:** sign in in your browser and import again. A portable bundle is not a permanent API token.
- **Chrome import fails:** check profile, macOS file permissions, and Chrome Safe Storage permission. Linux/Windows users should import a cookie file or exported session instead.
- **Person not found:** check `google-photos-web-cli people --name NAME` and Google's face grouping. Only groups returned by Google can be resolved by name; use a known `--person-id` if necessary.
- **Metadata missing:** inspect reports null/unknown instead of inferring values.
- **Search rate limits:** the CLI retries HTTP 429 and RPC code 8 within the search time budget. It uses Google’s `Retry-After` when available and exponential backoff otherwise.
- **Destination exists:** choose another output filename; existing data is preserved.

### When Google changes its responses (fix it with a coding agent)

Google's web API is undocumented and changes without notice. Typical signs: album titles print as
`https://photos.fife.usercontent.google.com/...` links, a write reports "did not confirm", or a command fails
with "Unexpected Google Photos ...". The fix is usually a small parser change. To have Claude Code or a similar
coding agent repair it:

1. **Capture one raw reply.** Temporarily `eprintln!("{data}")` the response in the matching `parse_*` /
   `confirm_*` function in `cli/src/protocol.rs` (the RPC IDs are listed in [docs/PROTOCOL.md](docs/PROTOCOL.md)),
   build, and run the failing command once. Look only at the shape; never commit or paste real IDs, titles, URLs or cookies.
2. **Update the parser to accept the new shape and keep the old one** (Google rolls changes out gradually).
3. **Add a synthetic test** for the new shape next to the existing one, and note the new field positions in `docs/PROTOCOL.md`.
4. **Remove the debug print**, run the three checks below, bump the patch version in `cli/Cargo.toml`,
   then branch, open a pull request, and merge once CI passes. Reinstall with `cargo install --path cli --locked`.

Writes are safe to retry after a fix: re-adding a photo to an album returns the same album item, so no duplicates.

## Repository, contributor, and agent instructions

Keep Rust source, `Cargo.toml`, and `Cargo.lock` under **`cli/`**, supporting
documentation under **`docs/`**, and setup and repository instructions in this
README. Cargo does not require its files at the repository root.

Changes after the initial bootstrap go through **branch → pull request → merge**;
do not push changes directly to `main`. Maintainers may merge their own PRs
immediately after relevant validation passes, with no mandatory waiting period.

Before merging, run these checks from the repository root:

```bash
cargo fmt --manifest-path cli/Cargo.toml --check
cargo clippy --manifest-path cli/Cargo.toml --locked --all-targets -- -D warnings
cargo test --manifest-path cli/Cargo.toml --locked
```

CI defines offline build/test jobs for Linux, Windows, and macOS.
See [Contributing](docs/CONTRIBUTING.md) for additional guidance and [Testing](docs/TESTING.md) for coverage and opt-in live verification.

- Use synthetic test data. Never commit session values, cookie files, account captures, real locations, face-group data, or downloaded media.
- Keep `sample.env` to one placeholder session value and keep populated `.env` files ignored.
- Do not infer tagged people from filenames, ownership, descriptions, or search keywords. Use Google's face-group IDs and per-photo face-group metadata.

License: [MIT](LICENSE). Upstream attribution is preserved in
[Third-party notices](docs/THIRD_PARTY_NOTICES.md).
