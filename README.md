[![Quality gate status](https://sonarcloud.io/api/project_badges/measure?project=wuan_bo-srv-rs&metric=alert_status)](https://sonarcloud.io/summary/new_code?id=wuan_bo-srv-rs)
[![Lines of Code](https://sonarcloud.io/api/project_badges/measure?project=wuan_bo-srv-rs&metric=ncloc)](https://sonarcloud.io/summary/new_code?id=wuan_bo-srv-rs)
[![Coverage](https://sonarcloud.io/api/project_badges/measure?project=wuan_bo-srv-rs&metric=coverage)](https://sonarcloud.io/summary/new_code?id=wuan_bo-srv-rs)
[![Maintainability Rating](https://sonarcloud.io/api/project_badges/measure?project=wuan_bo-srv-rs&metric=sqale_rating)](https://sonarcloud.io/summary/new_code?id=wuan_bo-srv-rs)

# bo-srv-rs

Rust port of the [blitzortung](https://blitzortung.org) JSON-RPC webservice,
ported from the Python `blitzortung` package in
[bo-python](https://github.com/wuan/bo-python) (`blitzortung/service/base.py`
and friends; async I/O on Tokio instead of Twisted). bo-python is archived and
this project has moved on from it: source comments that cite a Python module
record where a behaviour came from, while the OpenSpec specs in `openspec/`
define current behaviour.

The port speaks JSON-RPC with the legacy pre-1.0 dialect for Android clients
(`treat_zero_id_as_pre1 = True`).  Two transports are supported: **HTTP/1.1**
(the default, matching the Python `twisted.web` service and the deployed Nginx
`proxy_pass`) and the original LSP-style `Content-Length` framing on a raw TCP
socket (opt-in, `--protocol lsp`).

## Build & test

```sh
cargo build
cargo test
```

The live PostgreSQL integration tests (`tests/postgres_integration.rs`) start an
ephemeral PostGIS [testcontainer](https://github.com/testcontainers/testcontainers-rs)
and apply the canonical `tests/schema/strikes.sql` (mirroring the Python
project's test suite), so no pre-provisioned database or `DATABASE_URL` is
needed. They are opt-in because they require a running Docker daemon:

```sh
cargo test --features db-integration --test postgres_integration -- --nocapture
```

Set `BLITZORTUNG_TEST_POSTGIS_IMAGE` to override the default
`imresamu/postgis:18-3.6` image.

### Linking tests to specs

Tests declare which OpenSpec requirements or scenarios (`openspec/specs/`) they
verify with the `#[verifies]` attribute from `crates/spec-link`:

```rust
use spec_link::verifies;

#[verifies("strike-clustering/transitive-overlap-merges-into-one-cluster")]
#[test]
fn merge_overlapping_is_transitive() { /* ... */ }
```

IDs are `<capability>/<slug>`: the slug is the lowercased `#### Scenario:` (or
`### Requirement:`) heading with every run of non-alphanumeric characters
replaced by `-`. Scenarios of active changes (`openspec/changes/<name>/specs/`)
can be linked before the change is archived. An unknown ID is a compile error
that suggests the closest existing ID, and editing a spec re-checks the tests
linking to it. The linked scenario text is added to the test's rustdoc, so it
shows on hover in the editor.

`kg lint` checks the other direction, which the attribute cannot see: every
scenario must be linked from at least one test. It also reports links in code
the current build does not compile (e.g. the `db-integration` suite), duplicate
links, and links to requirements an active change removes. It also checks
the authored knowledge in `kg/concepts/` (format: `kg/README.md`): every
reference there must resolve, e.g. to an OpenSpec requirement, a Rust item, a
doc heading or a `design.md` decision. CI runs it with `--deny-warnings`:

```sh
cargo run -p kg -- lint                  # report; fails on errors only
cargo run -p kg -- lint --deny-warnings  # as in CI
```

`kg impact` shows what a change to a concept touches: its requirements and
scenarios, the tests linked to them, past OpenSpec changes and their
decisions, code, docs and test fixtures, plus related concepts. It also takes
a file or reference and reports the concepts that list it:

```sh
cargo run -p kg -- impact servicelog-row
cargo run -p kg -- impact src/stats/parse.rs
```

## Run

```sh
cargo run --bin bo-webservice

# override the listening port (also: -p)
cargo run --bin bo-webservice -- --port 8300

# enable the usage log into a directory
cargo run --bin bo-webservice -- --servicelog /var/log/blitzortung

# override the GeoIP database used by the usage-log consumer
cargo run --bin bo-webservice -- --servicelog /var/log/blitzortung \
  --geoip-db /var/lib/GeoIP/GeoLite2-City.mmdb
```

The `bo-webservice` binary accepts `-p, --port <PORT>`, `--protocol <http|lsp>`,
`--servicelog <DIR>` and `--geoip-db <PATH>` (plus `-h/--help` and
`-V/--version`).  All settings resolve with the precedence
**CLI > env > config file > default**:

| Setting | CLI | env | INI (`[webservice]`) | default |
| --- | --- | --- | --- | --- |
| port | `--port`/`-p` | `BO_SERVICE_PORT` | `port` | `8080` |
| protocol | `--protocol` | `BO_SERVICE_PROTOCOL` | `protocol` | `http` |
| servicelog dir | `--servicelog` | `BO_SERVICE_SERVICELOG` | `servicelog` | disabled |
| GeoIP db | `--geoip-db` | `BO_GEOIP_DB` | `geoip_db` | `/var/lib/GeoIP/GeoLite2-City.mmdb` |

### HTTP mode (default) and Nginx

The default wire protocol is **HTTP/1.1** so the service is a drop-in
replacement behind the deployed Nginx `proxy_pass`.  It serves `POST /` (any
path) with the JSON-RPC document as the body — matching the Python service's
`twisted.web.server.Site` — plus `GET /?request=<json>` and JSONP
`?callback=<name>` (as `txjsonrpc_ng` does).  Responses are
`HTTP/1.1 200 OK` with `Content-Type: application/json` (or `text/javascript`
for JSONP) and `Content-Length`; keep-alive is supported.

Example Nginx upstream:

```nginx
location / {
    proxy_pass http://127.0.0.1:7081/;
}
```

For a full Ubuntu deployment — binary installation, `/etc/blitzortung.conf`,
the systemd unit, rsyslog routing and the log directory — see
[`doc/service_setup.md`](doc/service_setup.md).

### LSP framing mode (opt-in)

The original LSP-style `Content-Length` framing on a raw TCP socket is still
available for other consumers/tests:

```sh
cargo run --bin bo-webservice -- --protocol lsp
# or: BO_SERVICE_PROTOCOL=lsp
```

### Configuration

At startup a `blitzortung.conf` INI file is searched in `./blitzortung.conf`
then `/etc/blitzortung.conf` (mirroring `blitzortung/config.py`); a file that
exists but cannot be read is skipped with a warning naming it.  Set
`BO_CONFIG=/path/to/file` to point at an explicit file instead.  The file has
these sections (every key has a built-in default; `[auth]` is needed for the
protected data feeds):

> **Note:** the tools read **only** the INI `blitzortung.conf`.  The legacy
> YAML `config.yml`/`config.yaml` (with `blitzortung:` / `database:` keys, see
> `.gitignore`) is **not** read; a missing/absent config file produces a clear
> warning and the built-in defaults are used.

```ini
[webservice]
port = 8300

[db]
host = localhost
port = 5432
dbname = blitzortung
username = blitzortung
password = secret
connection_count = 3

[auth]
username = <blitzortung.org account>
password = <blitzortung.org password>

[statsd]
host = localhost
port = 8125
prefix = org.blitzortung
```

The `[auth]` section holds the HTTP basic-auth credentials for the protected
data feeds (`data.blitzortung.org`), mirroring `Config.get_username()` /
`Config.get_password()`.

The optional `[statsd]` section points at the local StatsD receiver (default
`localhost:8125`, prefix `org.blitzortung`).  Each tool appends its own name
to the prefix: the service sends under `<prefix>.service`, the importer CLIs
(`bo-import`, `bo-import-websocket`, `bo-update`, and `bo-cluster --metrics`)
under `<prefix>.import`, so the defaults are `org.blitzortung.service` and
`org.blitzortung.import` as in the Python implementation.  An empty prefix
leaves only the tool name (`service.…`, `import.…`).

> **Upgrading:** `prefix` used to hold the service's full prefix.  A config
> with `prefix = org.blitzortung.service` (or `BO_STATSD_PREFIX` set to it)
> now sends `org.blitzortung.service.service.…`; remove the setting or set
> it to `org.blitzortung`.

Environment variables supplement/override the file (explicit env vars win):

| Variable | Default | Meaning |
| --- | --- | --- |
| `BO_CONFIG` | *(none)* | explicit INI path (bypasses the `.` / `/etc/` search) |
| `BO_SERVICE_PORT` | `8080` | TCP listen port |
| `BO_SERVICE_PROTOCOL` | `http` | wire protocol: `http` or `lsp` |
| `BO_DB_HOST` | `localhost` | PostgreSQL host |
| `BO_DB_PORT` | `5432` | PostgreSQL port |
| `BO_DB_NAME` | `blitzortung` | database name |
| `BO_DB_USER` | `blitzortung` | database user |
| `BO_DB_PASSWORD` | *(empty)* | database password |
| `BO_DB_CONNECTION_COUNT` | `3` | database connection pool size |
| `BO_BLITZORTUNG_USERNAME` | *(empty)* | `[auth]` username |
| `BO_BLITZORTUNG_PASSWORD` | *(empty)* | `[auth]` password |
| `BO_STATSD_HOST` | `localhost` | StatsD receiver host |
| `BO_STATSD_PORT` | `8125` | StatsD receiver UDP port |
| `BO_STATSD_PREFIX` | `org.blitzortung` | StatsD metric name prefix; the service appends `.service`, the importers `.import` |
| `BO_SERVICE_SERVICELOG` | *(disabled)* | usage-log **directory** (empty disables it); alias `BO_SERVICE_LOG_DIR` |
| `BO_GEOIP_DB` | `/var/lib/GeoIP/GeoLite2-City.mmdb` | GeoIP database for the usage-log consumer; alias `BO_SERVICE_GEOIP_DB` |

The PostgreSQL schema is the normal blitzortung one; the service only reads
`strikes` rows (the `strikes` table with a `geog` geography column, a
`"timestamp"` column, and a `region` column).  The canonical schema declares
`strikes` as a RANGE-partitioned table (one partition per UTC day) so retention
is an O(1) partition drop; see `tests/schema/strikes.sql` and
`doc/database_setup.md` for the maintenance functions and the migration of an
existing non-partitioned table.

## Logging

The service logs one **access line per JSON-RPC request** through the `log`
crate, mirroring the Python `base.py` `log.msg` lines (method + a compact,
size-bounded params summary + client + user agent + handler duration):

```text
INFO  blitzortung_srv::transport] get_strikes_grid({"minute_length":60,...}) id=1 client=127.0.0.1 ua=bo-android-190 17.5ms
WARN  blitzortung_srv::transport] get_strikes_grid(...) BLOCKED (invalid user agent "Mozilla/5.0") id=2 client=127.0.0.1 ua=Mozilla/5.0 0.1ms
WARN  blitzortung_srv::transport] nope([]) fault -32601 "function nope not found" id=3 client=127.0.0.1 ua=bo-android-190 0.0ms
```

* Success and faults are `INFO`; a fault carries the JSON-RPC code/message.
* Rejected data requests log an explicit `BLOCKED` line at `WARN` with the
  reason (blocked IP, invalid user agent, bad content type, referer, an
  out-of-range grid baseline, or an argument that is not an integer).
* Request **bodies/credentials are never logged**; only the method, id, and a
  params summary truncated to 160 characters.

The level defaults to `INFO` so these lines are visible out of the box;
override with `RUST_LOG` (e.g. `RUST_LOG=debug`, or `RUST_LOG=warn` to hide the
access lines).

When the service runs under systemd its output is written as **structured
journal entries** instead of formatted text: journald then owns the timestamp,
PID and priority, so `journalctl` does not show a duplicated
`Sep 25 ... bo-webservice[pid]:` prefix on top of an env-logger
`[timestamp LEVEL target]` header. Run `journalctl -u bo-webservice` (add
`-p warning`, `-o verbose` or `-o json` to filter or inspect fields). Anywhere
else (interactive shell, the macOS dev machine) logging falls back to the usual
`env_logger` output on stderr.

## Usage logging

Besides the access lines above, the service keeps the Python `base.py`
**per-request usage aggregation** (`Blitzortung.current_data`) — but instead of
the Python two-step design (per-minute JSON reports plus the separate
`bo-webservice-insertlog` tool), the transform runs **in-process**:

1. every *successful* `get_strikes_grid` / `get_global_strikes_grid` /
   `get_local_strikes_grid` / `get_global_clusters` / `get_local_clusters`
   call is pushed onto a **bounded queue** (blocked or invalid requests are
   never recorded);
2. a dedicated **background OS thread** consumes the queue, enriches each entry
   (GeoIP country/city, client platform/version) and appends
   one tab-separated line per request to `{log_dir}/servicelog_{YYYY-MM-DD}`.

**No `*.json` files are produced or consumed.**

### Enabling and location

Servicelog writing is **off unless a directory is explicitly configured**.
There is **no implicit default**: nothing is written (no consumer thread, no
file opened, no warnings) when no directory is set, even if
`/var/log/blitzortung` exists.  Enable it with the usual precedence
**CLI > env > config**:

1. `--servicelog <DIR>` (CLI);
2. `BO_SERVICE_SERVICELOG` env var (alias `BO_SERVICE_LOG_DIR`);
3. `[webservice] servicelog = /path` in `blitzortung.conf` (alias
   `log_directory`);
4. otherwise: **disabled quiet** (no queue and no consumer thread are created).

`<path>` is a **directory** that will contain the daily
`servicelog_YYYY-MM-DD` files (matching the Python layout).  If a
`--servicelog` path looks like a file — it has an extension, e.g.
`/var/log/blitzortung/servicelog.log` — its parent directory is used.  This
applies to the command-line option only; environment and config-file values
are used as given.

An **explicitly configured** directory must exist **and be writable** by the
service user; existence alone is not enough (`/var/log/blitzortung` often exists
but is not writable).  An unusable explicit directory — missing, not a
directory (a regular file), or not writable — disables the consumer with a
**single** `WARN` at startup
naming the path and the reason.  Explicit-but-unusable is **warn-and-disable**,
not a startup failure, so a bad value never prevents the service from running.
An empty env value disables it quietly.  When enabled the service logs
`writing per-request usage log to <dir>` at startup.

### File format

Rows are appended to `{log_dir}/servicelog_{YYYY-MM-DD}`, 15 logical fields (one
line per request).  Tabs are shown as `\t` here; the file contains real tab
characters:

```text
22:13:20.500\tDE\tBerlin\t\t\t\tA\t190\tG\t0\t60\t10000\t3\t0\t-\t-\t-\t3.420
```

**City padding (tabs).** The `city` field is padded with **tab characters**, not
spaces.  The field reserves four 8-column tab stops (`CITY_TABS = 4`,
`TAB_STOP = 8`): `pad_city(city)` emits four tabs for a city shorter than one
tab block and one tab less for every further full block, never below a single
separator tab.  A city that fits the reservation therefore pushes `platform` to
the same column, while a longer city is never truncated and simply pushes the
following columns further right.

> **Consequence:** because the padding is made of tabs, splitting a line on
> `'\t'` yields **empty fields**.  The line therefore no longer has a fixed
> 15-element index layout.  Consumers must split on tabs and **ignore empty
> segments** (the 15 logical fields are still all present and in order), or treat
> the column positions as display-only.

| # | Logical field | Notes |
| --- | --- | --- |
| 1 | `timestamp` | request time as the UTC wall-clock time of day, `HH:MM:SS.nnn` (millisecond precision); the date is carried by the daily file name |
| 2 | country | GeoIP ISO code, else `-` |
| 3 | city | GeoIP English city name, else `-`; always followed by two tabs (never truncated) |
| 4 | platform | `A` for the Android client, `I` for the iOS client, else `-` |
| 5 | version | `bo-android-<n>` / `bo-ios-<n>` client version, else `None` |
| 6 | `query_type` | `G` for a grid request, `C` for a cluster request |
| 7 | `minute_offset` | |
| 8 | `minute_length` | cluster requests: `interval_count * 10` (the total minutes covered by the 10-minute cluster intervals) |
| 9 | `grid_baselength` | the **pre-clamp** `original_grid_base_length`; `-` for cluster requests |
| 10 | `region` | `0` global, clamped region for the region grid, `-1` local (also `0`/`-1` for global/local cluster requests) |
| 11 | `count_threshold` | `-` for cluster requests |
| 12 | `x` | local centre `x`, else `-` |
| 13 | `y` | local centre `y`, else `-` |
| 14 | `data_area` | local data area, else `-` |
| 15 | `fill` | percentage of filled raster cells (`filled / (xc * yc) * 100`), three decimals; `-` for cluster requests |

The raw client IP is never written.  For the global/region flavours fields
12–14 are `-`; a local request carries its `x`/`y`/`data_area` values and is
also distinguishable by `region == -1`.  The `platform`
marker recognises the versioned Blitzortung clients: the Android client yields
`A`, the iOS client (`bo-ios-<n>`) yields `I`.  A missing user agent, a bare
`bo-ios` and any non-client user agent yield `-` and their version stays
`None`.

The file is opened in **append** mode and stays open across days; when an
entry's UTC date changes (e.g. the first request after `00:00` UTC) the writer
flushes and switches to the new day's file, so one process run can span many
days.

### GeoIP

Country/city come from a pure-Rust MaxMind DB reader (`maxminddb`).  The default
database is `/var/lib/GeoIP/GeoLite2-City.mmdb`, overridable with
`--geoip-db <PATH>` / `[webservice] geoip_db` / `BO_GEOIP_DB` (alias
`BO_SERVICE_GEOIP_DB`).  GeoIP is **best-effort**: a
missing or unreadable database, an unparseable address, or an address that is
not found all yield `-` and never fail the consumer (the Python tool aborts when
the database is missing).

### Backpressure

The queue is **bounded**.  The request path uses `try_send`: when the queue is
full the entry is **dropped** and a single `WARN` is logged (not one per drop).
Requests therefore never block, fail or hang because of usage logging; under
sustained overload some usage rows are lost instead of slowing the service down.

### Write failures

A directory that becomes unwritable at runtime (permissions change, disk full,
...) does **not** produce one error per row.  The first write failure is logged
once at `WARN`; then writing is disabled for the rest of that UTC day (further
rows are silently dropped) with a single summary at shutdown.  The next UTC day
clears the state and retries once.  Requests are never affected.

### Shutdown and flush

On `SIGINT`/`SIGTERM` the service stops accepting requests, the usage-log sender
is dropped so the consumer **drains the remaining queued entries and flushes the
file**, and the process then joins the consumer thread before exiting.  Entries
queued at shutdown are not lost.  (A hard `SIGKILL`, power loss, or a process
crash cannot be handled — the OS reclaims the process before the drain runs.)

### Metrics (optional)

When the service's StatsD sender is configured, the consumer also emits the
Python tool's `access,<tags>` counter under the service prefix
(`org.blitzortung.service` by default):

```text
org.blitzortung.service.access,version=190,region=3,minutes=60,offset=0,grid=10000,data_area=101x202-5,country=DE:1|c
```

### Statistics from the log files

`bo-servicelog-stats` (there is no Python counterpart; see issue #24) reads the
daily `servicelog_YYYY-MM-DD` files back and reports, per day:

* **total requests**, plus the unknown geo/version counts;
* **query matrix** — the single request breakdown: request counts as a
  grid/cluster x local/global/region matrix (rows `grid`/`cluster` by
  `query_type == 'G'`/`'C'`, columns `local query`/`global query`/`region
  query` by `region == -1`/`0`/`> 0`, each with a `sum` column/row; the grand
  total equals the total requests), shown in the text, JSON and HTML reports,
  e.g. in text:

  ```text
  query matrix (rows: grid/cluster, columns: local/global/region query):
               local query  global query  region query       sum
        grid             2             1             1         4
     cluster             3             0             0         3
         sum             5             1             1         7
  ```

* **top countries**, **top cities** and **top client versions** (each `--top N`
  entries, default 10; ties are broken alphabetically for a stable order);
* **`data_area` distribution** over the local queries — how many requests used
  each `data_area` (tile size in degrees), listed ascending so the histogram
  reads fine → coarse from left to right);
* **local query locations** — the `(x, y, data_area, grid_baselength)` of every
  local request, for plotting an overlay.  The `--format map` output renders
  these onto a **72 x 36 ASCII world raster** of 5-degree cells: a query with
  `data_area=5` marks one cell, `10` a `2x2` block, `15` a `3x3` and `20` a
  `4x4` block (every covered cell is incremented, so overlapping queries
  accumulate), anchored at the local-grid origin
  `((x-1) * data_area, (y-1) * data_area)`.

  Two maps are produced: one for the **background/offline** queries — grid
  queries with a fixed 10-minute window (`minute_length == 10`) — and one for
  the **interactive** queries (everything else: cluster queries, even with a
  10-minute window, and grid queries with any other window).

  ![servicelog stats map](doc/servicelog_stats_map.png)

  The report also lists the
  offline/interactive counts next to the query matrix, and each JSON
  `local_queries` entry carries `minute_length`, `query_type` and an
  `interactive` flag.
```sh
bo-servicelog-stats [--dir <DIR|FILE>] [--date YYYY-MM-DD] [--all] [--top N] \
                    [--format text|json|svg|map|html] [--output FILE] \
                    [--width N] [--height N]
```

`--dir` may be the log directory or a single `servicelog_YYYY-MM-DD` file.  It
defaults to the configured servicelog directory
(`BO_SERVICE_SERVICELOG`/`[webservice] servicelog`), else
`/var/log/blitzortung`.  The report covers **today (UTC)** by default; `--date`
selects another day and `--all` reports every file in the directory.  When no
file matches, a short "nothing to report" note is printed instead of an empty
report.

`--format text` (the default) prints a readable summary **including the offline
and interactive ASCII world maps**, `--format json` the same data as JSON,
`--format svg` a standalone scatter of the local query coordinates (a
value-range normalised plot, not a geographic projection — it needs no map
dependency) and `--format map` (`ascii` is accepted as an alias) the north-up
ASCII world maps alone.

`--format html` (see issue #28) produces a **standalone static HTML report**: a
self-contained document (inline stylesheet, no external resources) with the
summary cards, the top lists and the `data_area` distribution as tables.  Each
top list (countries, cities and client versions) renders as label/count column
pairs of up to ten entries each, placed side by side; a list of ten or fewer
entries uses a single pair and a longer `--top N` adds one pair per further ten
entries (`--top 40` yields four pairs, spanning the full report width), so the
report stays compact.  The document also carries
**two SVG world maps** — one for the background/offline queries and one for the
interactive queries.  Each map is an equirectangular projection of a light-gray
landmass basemap (very light gray water, light gray land) — enough to give the
local-query data a geographic frame without a GIS dependency — with the
statistics aggregated onto a **single 72x36 raster of 5-degree cells** drawn on
top.  Every local query increments the cells its `data_area` footprint covers
(a `data_area=10` query fills a `2x2` block, `15` a `3x3`, ...), and each cell is
rendered as a **semi-transparent rectangle shaded by its query count** (so the
basemap stays visible and denser cells read darker), with the cell's **total
query count printed at its centre** in a small, uniform size that becomes
readable as the SVG is zoomed in (hovering a cell still shows the same count).
Use `--output report.html`
to write the document to a file (otherwise it goes to stdout, as with the other
formats).

The basemap is derived from the **Natural Earth** 1:110m "Land" physical vectors
(public domain) and embedded from `assets/world-110m-land.geojson` via
`include_str!`, so the report stays self-contained and needs no GIS dependency.

```sh
bo-servicelog-stats --format html --output report.html
```

Parsing splits each line on tabs and **ignores the empty segments** produced by
the tab-padded `city` column, recovering the 15 logical fields; a line that
does not yield 15 parseable fields is counted as malformed and skipped (the
parser never panics on a truncated or hand-edited file).  The `-` placeholder
for unknown country/city is normalised to "unknown" and never appears as a
"top" entry.

## Metrics

Like the Python service (`blitzortung/service/metrics.py`), the service sends
counters, gauges and timings to a **local StatsD receiver** over UDP —
`localhost:8125` by default, under the `org.blitzortung.service` prefix
(`[statsd]` / `BO_STATSD_*` override host, port and the `org.blitzortung` part
of the prefix).  The payloads are
plain StatsD lines (`<name>:<value>|<type>`), e.g.:

```text
org.blitzortung.service.strikes_grid.total_count:1|c
org.blitzortung.service.strikes_grid.total_count.<region>:1|c
org.blitzortung.service.strikes_grid.cache_hits:0.5|g
org.blitzortung.service.strikes_grid_query.count:1|c
org.blitzortung.service.strikes_grid.total:17|ms
org.blitzortung.service.global_strikes_grid.total_count:1|c
org.blitzortung.service.global_strikes_grid.total:23|ms
org.blitzortung.service.local_strikes_grid.data_area.<area>:1|c
org.blitzortung.service.histogram.query.count:1|c
org.blitzortung.service.histogram.cache_hits:0.75|g
org.blitzortung.service.histogram.size:4|g
org.blitzortung.service.db.pool_wait:12|ms
```

The metric names and counts match the Python implementation, plus a
`strikes_grid_query.count` / `histogram.query.count` counter pair that counts
the actual DB queries behind each cache miss:

The query metrics form a grid/cluster x local/global matrix:

| | local query | global query |
| --- | --- | --- |
| **grid** | `get_local_strikes_grid`: `strikes_grid.total_count`, `local_strikes_grid.total_count`, `local_strikes_grid.data_area.<area>`, `local_strikes_grid.cache_hits` gauge, `strikes_grid_query.count` counter, `strikes_grid.total` timing (>= 1ms); at 10 minutes also both `bg_count`s | `get_global_strikes_grid`: `strikes_grid.total_count`, `global_strikes_grid.total_count`, `global_strikes_grid.cache_hits` gauge, `strikes_grid_query.count` counter, `global_strikes_grid.total` timing (>= 1ms); at 10 minutes also both `bg_count`s |
| **cluster** | `get_local_clusters`: `clusters.total_count`, `local_clusters.total_count`, `local_clusters.data_area.<area>`, `local_clusters.cache_hits` gauge, `clusters_query.count` counter, `clusters.total` timing (>= 1ms); at 10 minutes also both `bg_count`s | `get_global_clusters`: `clusters.total_count`, `global_clusters.total_count`, `global_clusters.cache_hits` gauge, `clusters_query.count` counter, `global_clusters.total` timing (>= 1ms); at 10 minutes also both `bg_count`s |

The region handler and the non-query metrics sit outside the matrix:

| Handler | Metrics |
| --- | --- |
| `get_strikes_grid` (region query) | `strikes_grid.total_count` (+ `.<region>`), `strikes_grid.cache_hits` gauge, `strikes_grid_query.count` counter (one per DB query), `strikes_grid.total` timing (>= 1ms); at a 10-minute length also `strikes_grid.bg_count` (+ `.<region>`) |
| histogram cache | `histogram.query.count` counter (one per DB query), `histogram.cache_hits` gauge, `histogram.size` gauge |
| DB pool wait | `db.pool_wait` timing in milliseconds (at least `1`) |

The `*_total` timings measure how long a cache-miss grid producer took from
building its query to the fully assembled response (a cache hit records no
timing, matching `StrikeGridState.log_timing`/`GlobalStrikeGridQuery`).

StatsD is fire-and-forget: if the socket cannot be created the service logs a
warning and continues with metrics disabled, and a missing/failing daemon never
affects request handling.

### Importer metrics

The importer CLIs report to the same receiver under the import prefix
(`<prefix>.import`, `org.blitzortung.import` by default), matching the Python
tools:

| Tool | Metrics |
| --- | --- |
| `bo-import` (`cli/imprt.py`) | per region `strikes.<region>` counter, `strikes.<region>.count` gauge, `strikes.<region>.get` and `strikes.<region>.insert` timings (ms, at least `1`); after the run `strikes.error_count` gauge |
| `bo-import-websocket` (`cli/imprt_websocket.py`) | `strikes` counter and `strikes.delay` gauge (local delay in seconds) per received strike |
| `bo-update` (`cli/update.py`) | `strikes.imported` gauge with the number of inserted strikes |
| `bo-cluster --metrics` | `clusters.strikes` gauge (strikes selected), `clusters.produced` gauge (clusters built), `clusters.calculate` timing (ms, at least `1`); with `--insert` also `clusters.inserted` gauge and `clusters.insert` timing (ms) |

`bo-cluster` emits nothing unless `--metrics` is given, and shares the importer
prefix/receiver (`org.blitzortung.import` by default).  `clusters.calculate` times only the
clustering algorithm (not the strike `SELECT`); `clusters.insert` times the
`--insert` database phase.

For example:

```text
org.blitzortung.import.strikes.3:1|c
org.blitzortung.import.strikes.3.count:42|g
org.blitzortung.import.strikes.3.get:12|ms
org.blitzortung.import.strikes.3.insert:1|ms
org.blitzortung.import.strikes.error_count:0|g
org.blitzortung.import.strikes.delay:4.5|g
org.blitzortung.import.strikes.imported:3|g
```

If the socket cannot be created the importers log a warning and continue with
metrics disabled, so a missing daemon never blocks an import.

## Protocol

### HTTP/1.1 (default)

`POST /` (any path) with the JSON-RPC document as the body; also `GET
/?request=<json>` and JSONP `?callback=<name>`.  Responses are
`HTTP/1.1 200 OK`, `Content-Type: application/json` (or `text/javascript` for
JSONP), `Content-Length`, keep-alive supported.  See the deployment note above.

### LSP-style framing (opt-in, `--protocol lsp`)

Requests and responses use LSP-style framing:

```text
Content-Length: <n>\r\n\r\n<json body of exactly n bytes>
```

In both transports the HTTP-style headers (`User-Agent`, `Content-Type`,
`Referer`, `X-Forwarded-For`) are parsed into the service request object so the
`base.py` validation rules apply; a peer that sends no such headers is blocked
(invalid user agent).

### Envelope dialects (txjsonrpc_ng semantics)

Applies to every response, mirroring `JSONRPC._select_version` with
`treat_zero_id_as_pre1 = True`:

- explicit `jsonrpc` version field → versioned dict:
  `{"jsonrpc": "2.0", "result": .., "id": ..}`
- no version field and id `0`/missing/falsy → pre-1.0 bare array `[result]`
- no version field and a truthy id → JSON-RPC 1.0 dict
  `{"result": .., "error": null, "id": ..}`

Faults use the matching dialect (`{"faultCode": .., "faultString": ..,
"fault": "Fault"}` pre-1.0, `{"result": null, "error": {...}, "id": ..}` v1,
`{"jsonrpc": "2.0", "error": {...}, "id": ..}` v2).  txjsonrpc always responds
— even to notification-like id-less requests — and non-object bodies (e.g.
batches) are rejected with an invalid-request (-32600) fault in the pre-1.0
dialect, as are missing/unparseable `jsonrpc` version fields.  Faults raised
before `id`/version selection (bad `params` type, missing `method`) always
render as bare pre-1.0 dicts; a missing required argument raises the Python
`TypeError`, which txjsonrpc maps to its generic `FAILURE` (8002) fault code.

### Methods

Full per-method reference — every parameter, its default, validation and result
shape, with worked request/response examples — is in
[`doc/jsonrpc_methods.md`](doc/jsonrpc_methods.md).

| Method | Params (defaults) | Result |
| --- | --- | --- |
| `check` | `()` | `{"count": n}` |
| `get_strikes` | `(minute_length, id_or_offset = 0)` | `null` (blocked, log-only) |
| `get_strikes_grid` / `get_strikes_raster` / `get_strokes_raster` | `(minute_length, grid_base_length = 10000, minute_offset = 0, region = 1, count_threshold = 0)` | grid object |
| `get_global_strikes_grid` | `(minute_length, grid_base_length = 25000, minute_offset = 0, count_threshold = 0)` | grid object |
| `get_local_strikes_grid` | `(x, y, grid_base_length = 10000, minute_length = 60, minute_offset = 0, count_threshold = 0, data_area = 5)` | grid object |
| `get_global_clusters` | `(minute_length, minute_offset = 0, interval_count = 1)` | cluster object |
| `get_local_clusters` | `(x, y, minute_length = 60, minute_offset = 0, data_area = 5, interval_count = 1)` | cluster object |

The two cluster methods read **stored** clusters from `strike_clusters` (they do
not cluster on the fly); clustering was library-only in Python, so these methods
are new.  They mirror the grid endpoint validation minus the `region` and
`grid_base_length` rules: `__to_int` coercion, the client checks (blocked IP,
user agent, content type, referer), `minute_length`/`minute_offset` clamping,
`data_area = max(5, ..)` for the local flavour and `interval_count = max(1, ..)`.

The detection window is `end = now (truncated to the minute, matching the
bo-cluster producer) + minute_offset`, `start = end - minute_length`.  The
minute alignment matters because the cluster query matches stored
`strike_clusters."timestamp"` values exactly.  `end` is the primary interval;
the `interval_count - 1` earlier intervals step back by `minute_length` each.
This maps to `StrikeClusterDb::select(timestamp = end, interval_duration =
minute_length minutes, interval_count, interval_offset = minute_length, area)`.
The local flavour passes the `LocalGrid { data_area, x, y }` neighbourhood
envelope as the geometry filter; the global flavour has no area filter.

**Anchor snapping.**  The producers only store a cluster for the minutes they
actually ran, so the current minute may have no row.  Before selecting, when the
request asks for "now" (`minute_offset == 0`) the service asks for the newest
stored cluster timestamp in `[end - lookback, end]` (`interval_seconds =
minute_length * 60`) and uses it as the interval end when present; otherwise the
requested `end` is kept.  A non-zero `minute_offset` disables the snap (the
client explicitly wants that past interval).  The lookback is `minute_length *
interval_count` capped at one day, so the anchor never shifts more than the
requested window.  This makes a request such as `minute_length=10,
interval_count=6` at `14:32:12` still return the latest 10-minute series (for
example `14:30, 14:20, ...` when the producer last stored at `14:30`, or `14:31,
14:21, ...` after it stored at `14:31`).  The response's `t` reports the snapped
(actually returned) interval end.  The local flavour applies the same area
filter to the anchor lookup, so a tile snaps to the latest cluster *within its
neighbourhood*.

Cluster result keys: `t, dt, clusters`.  `t` is `%Y%m%dT%H:%M:%S` of the interval
end and `dt` the interval length in seconds (same conventions as the grid
response); each element of `clusters` is
`{id, timestamp, interval_seconds, strike_count, area, shape}` with `shape` a
list of `[lon, lat]` pairs.

Grid result keys (all endpoints): `r, xd, yd, x0, y1, xc, yc, t, dt, h`.
`r` is the strike rows `[rx, ry, count, age]` (region grids flip and filter
the y axis; the global grid uses `ry = -ry - 1`), `xd`/`yd`/`x0`/`y1` are the
rounded grid parameters (`%.6f`/`%.4f`), `t` is `%Y%m%dT%H:%M:%S` of the
interval end, `dt` the interval length in seconds, and `h` the 5-minute
histogram bins (empty when `minute_length <= 10`).

### Validation (base.py order)

- `__to_int` coercion: booleans → 1/0, floats truncate, strings parse,
  anything else (incl. `null` for a required argument) → blocked request
  (`{}` result, logged as `BLOCKED`). An optional argument sent as `null`
  takes its default.
- `is_forbidden`: blocked client IP, user agent not a versioned first-party
  client (`bo-android-<int>` or `bo-ios-<int>`),
  content type ≠ `text/json`, non-empty referer, `grid_base_length` below the
  endpoint minimum (5000 region/local, 25000 global) or not one of the valid
  sizes — checked on the *unclamped* value.
- `grid_base_length = max(minimum, grid_base_length)`.
- `minute_constraints.enforce`: `minute_length` clamped to `[0, 1440]`
  (0 → 60), `minute_offset` clamped to `[-(1440 - minute_length), 0]`.
- `region` clamped to `[1, 7]`, `count_threshold = max(0, ..)`,
  `data_area = max(5, ..)`.
- `fix_bad_accept_header`: `Accept-Encoding` is stripped for
  `bo-android-<version>` with `1 <= version <= 177`.  The downgrade is
  Android-only; iOS clients keep their `Accept-Encoding`.
- Response compression (HTTP transport) mirrors
  `txjsonrpc_ng.web.render.Renderer.handle_compression`: the response is
  gzipped (with `Content-Encoding: gzip`) when the request advertises
  `Accept-Encoding: gzip` **and** the rendered body is at least 1000 bytes.
  Old Android clients (`<= 177`) never receive gzip because
  `fix_bad_accept_header` strips their `Accept-Encoding` first.
- Results are cached in a `ServiceCache` (short TTL 20 s, long 60 s, local
  caps 100/400, cleanup 300 s) keyed like the Python producer args.  A miss
  stores the **in-flight computation**: the first request claims the key and
  runs the (async) producer, and concurrent requests for the same key await the
  same shared cell ("single-flight").  This removes the duplicate cold-cache
  query burst and the lock contention that used to freeze the runtime (see
  `cache.rs` `get_result`).

## Architecture

- `config` — `blitzortung.conf` loading (`.` then `/etc/`) + env overrides;
  make_dsn-compatible connection-string quoting
- `executor` — the **async** `QueryExecutor` trait (`async fn query(sql,
  params) -> rows`) the service layer awaits; `async-trait` keeps it usable as
  `Arc<dyn QueryExecutor>`
- `mock` — in-memory, async executor for tests (no PostgreSQL needed)
- `postgres` — production executor over a `deadpool-postgres` connection pool
  (sized from `db_connection_count`; connections are created on demand and dead
  sockets are recycled).  Statements are prepared through each connection's
  cache (`prepare_cached`), so repeated queries skip re-planning.  Queries are
  awaited directly, so the executor never blocks a runtime worker thread; each
  request checks out a connection and reports the wait as `db.pool_wait`
- `cache` — `ObjectCache` (TTL + optional LRU size + in-flight single-flight
  coalescing) and the `ServiceCache` layout
- `query` — SQL generation matching `blitzortung/db/query.py` /
  `query_builder.py` byte-for-byte in psycopg2 `%(name)s` form and converted
  to `$1..$N` positional parameters
- `service` — the JSON-RPC method handlers with Python-identical validation,
  response shapes, caching and metrics reporting
- `service_log` — the in-process usage-log pipeline: the bounded queue, the
  background consumer thread, row formatting and best-effort GeoIP
- `service_log_stats` — parsing and aggregation of the daily `servicelog_*`
  files (totals, top countries/cities/versions, local-query overlay) used by
  the `bo-servicelog-stats` tool
- `jsonrpc` — JSON-RPC parsing/dispatch and the pre-1.0 / v1 / v2 envelope
  dialects
- `metrics` — the `Metrics` trait, the service and importer metric helpers, the
  StatsD sender (with a no-op fallback when the socket can't be created) and a
  recording impl for tests
- `transport` — LSP-style `Content-Length` framing, header parsing, and the TCP
  accept loop
- `http` — HTTP/1.1 transport (`POST /`, `GET ?request=`, JSONP, keep-alive,
  HEAD/405) used by default so the service works behind an Nginx `proxy_pass`
- `geom` — the grid/envelope machinery and a UTM converter ported from
  PROJ's Poder/Engsager (`etmerc`) implementation, used by the grid factory
- `round` — CPython-compatible `round()` and `%.Nf` formatting
- `wkb` — WKB encoding of the grid envelope ring / polygons
- `data` — `Timestamp` (nanosecond precision), `Strike` and `GridData`
  (arcgrid/map output), ported from `blitzortung/data.py`
- `builder` — `Strike.from_line` (protected logs) and `Strike.from_json`
- `db` — `StrikeDb` (insert_many/get_latest_time/select/select_strike_keys/
  select_grid) over the `QueryExecutor` trait
- `dataimport` — protected-log URL paths, HTTP/file transports and the strike
  provider
- `websocket` — the Blitzortung live-message `decode()` decompressor
- `util` — `Timer`, `round_time` and `time_intervals`
- `cli` — shared CLI helpers (arg parsing, time zones, file locking) and the
  tool implementations

## CLI tools

Four binaries are ported from the Python `blitzortung/cli` package.  Their
names match bo-python's `pyproject.toml` `[project.scripts]` entries:

| Binary | Python source | Purpose |
| --- | --- | --- |
| `bo-db` | `cli/db.py` | Query strikes as text or a grid (arcgrid/ascii map) |
| `bo-import` | `cli/imprt.py` | Import protected ten-minute strike logs |
| `bo-update` | `cli/update.py` | Import recent strikes from `last_strikes.php` |
| `bo-import-websocket` | `cli/imprt_websocket.py` | Live websocket strike import |
| `bo-servicelog-stats` | — (new, see `#24`) | Daily statistics from the `servicelog_*` files |

```sh
# last hour, UTC, text output
cargo run --bin bo-db
# explicit interval and area, ECDF-like grid
cargo run --bin bo-db -- --startdate 20250101 --starttime 1200 \
  --enddate 20250101 --endtime 1300 --area "POLYGON((8 45,10 45,10 47,8 47,8 45))" \
  --grid 0.1 --map

# import from data.blitzortung.org (needs [auth] credentials)
cargo run --bin bo-import -- --startdate 20250101
cargo run --bin bo-import -- --update        # now - 30min window
cargo run --bin bo-update -- --hours 2
cargo run --bin bo-import-websocket -- -v
cargo run --bin bo-import-websocket -- -t    # connection test, no DB writes

# daily servicelog statistics for today (default), including the text world map
cargo run --bin bo-servicelog-stats
# a specific day, the top 10 only, or every file in the directory
cargo run --bin bo-servicelog-stats -- --date 2023-11-14 --top 10
cargo run --bin bo-servicelog-stats -- --all
# JSON, the ASCII world map alone, or an SVG local-query overlay
cargo run --bin bo-servicelog-stats -- --format json
cargo run --bin bo-servicelog-stats -- --format map
cargo run --bin bo-servicelog-stats -- --date 2023-11-14 --format svg > local-queries.svg
# a standalone static HTML report with an SVG world map
cargo run --bin bo-servicelog-stats -- --date 2023-11-14 --format html \
  --output report.html
```

## Documented differences from the Python implementation

- **No `TimingState` object.** Timings are recorded directly through the
  `Metrics` trait (`strikes_grid.total`, `db.pool_wait`, ...) at the points the
  Python `TimingState.log_timing` would, without a separate timing-state helper.
- **Sequential per-connection handling.** Requests on one connection are
  answered strictly in order; the Twisted service's deferred scheduling is
  not reproduced.  Database work uses a `deadpool-postgres` pool sized from
  `connection_count`; each request checks out a connection (created on demand
  and recycled when its socket dies), so a missing database does not crash the
  service.
- **Async database path.** `QueryExecutor` is asynchronous (`async fn
  query`/`execute`) and the service handlers `.await` it, so a slow query never
  pins a runtime worker thread and concurrency is not capped by the worker
  count.  The cache coalesces concurrent misses for the same key onto one
  in-flight computation, so a cold-cache burst runs the producer once instead
  of once per request.  The synchronous CLI tools drive the same async code by
  `block_on`-ing it at their `main` boundary.
- **Blocks data requests with no headers.** The Twisted service also blocks
  them (invalid user agent), but over plain TCP the Rust transport reads the
  validation headers from the frame header block, so a bare frame is treated
  as a header-less request.
- **`age` uses total seconds.** The strike age reproduces
  `-int((end_time - timestamp).total_seconds())` without the modulo-86400
  wrapping of `timedelta.seconds`.
- **Python `round()` is round-half-even on the exact binary value**, not the
  simple multiply-by-10 trick; `round::py_round` uses exact decimal
  formatting to match CPython (`round(0.025, 2)` is `0.03`).
- **WKB is 2D** little-endian (as produced by `shapely.wkb.dumps(...)`); no Z
  or SRID wrapper.  Geometry envelopes are encoded as Polygons, not
  `LinearRing`s: the grid/histogram `&& geog` pre-filter casts the envelope to
  `geography`, and a ring cast to geography bounds only its boundary line, so
  strikes in the middle of an envelope spanning the equator / prime meridian
  were dropped.
- **Fixed region table.** The 7-region grid layout is compiled into
  `geom::REGIONS` exactly as defined in `blitzortung/gis/constants.py`.
- **Overlapping same-timestamp cluster areas are merged.** The Python
  `blitzortung.clustering` step splits clusters only by strike-to-strike
  distance, so two clusters of one interval can be farther apart than the
  linkage cut yet have overlapping *buffered* areas (an elongated or enclosing
  hull reaches over a separate group), and both are emitted.  The Rust
  `bo-cluster` producer instead merges every same-interval cluster whose
  buffered area overlaps, by polygon union, falling back to the combined convex
  hull when the union has a hole or several rings (which a single closed ring
  cannot represent).  Only the producer changes: the `strike_clusters` schema,
  the `get_global_clusters`/`get_local_clusters` responses and the previously
  stored rows are untouched.
- **No `utm` crate.** The original port plan used the Rust `utm` crate; its
  accuracy does not match PROJ's etmerc output used by pyproj, so the grid
  factory uses the direct PROJ algorithm port in `geom.rs`, verified to
  `1e-12` against pyproj-generated reference values for all 7 regions.
- **CLI option handling.** The tools use `clap` (derive) instead of `optparse`
  but preserve the Python long/short option names and defaults.  `clap`
  provides `-h`/`--help` and `-V`/`--version` (exit 0) and exits non-zero (2)
  on unknown options or invalid values.
- **Explicit parameter casts for tokio-postgres.** PostgreSQL cannot infer the
  type of some placeholders (e.g. `ST_Transform(geog::geometry, $1)` is
  ambiguous between the `integer` and `text` overloads; `ST_MakePoint($1, $2)`
  between `float8` and `float4`), and defaults them to `text`.  tokio-postgres
  then sends the numeric value in binary form and the server rejects the NUL
  byte with `invalid byte sequence for encoding "UTF8": 0x00` (psycopg2 is
  unaffected because it sends text).  The PostgreSQL rendering therefore adds
  explicit casts (`$1::integer`, `$2::timestamptz`, `$3::smallint`,
  `ST_MakePoint($1::double precision, ...)`); the psycopg2-form SQL from
  `Query::to_sql()` is unchanged and stays byte-for-byte Python-identical.
  The histogram envelope is a related case: `CAST($n AS geometry)` is ambiguous
  because PostGIS registers both a `bytea -> geometry` and a `text -> geometry`
  cast, so the placeholder gets an explicit `::bytea` (`CAST($n::bytea AS
  geometry)`).  Without it tokio-postgres fails with
  `error serializing parameter 4` and every region/local histogram request
  returns `null`.
- **CLI error reporting.** Database errors print the full causal chain
  (`cli::format_error_chain`), including the server-side `severity`/`message`/
  `detail`/`hint` from `tokio_postgres::Error::as_db_error()`, instead of
  tokio-postgres' unhelpful `"db error"` display.  Example:
  `error: db error` / `caused by: ERROR: relation "strikes" does not exist`.
- **Missing configuration is diagnosed.** When no `blitzortung.conf` is found,
  the CLI tools print a prominent warning naming the searched paths and the
  defaults in use (`Config::from_env`), rather than silently using defaults.
  The Python `ConfigModule` raises `No configuration file found` instead; the
  Rust port keeps running with defaults to remain non-breaking.
- **Importer statsd metrics.** The Rust importers now report the same StatsD
  metrics as the Python tools (`org.blitzortung.import` prefix), through the
  shared `Metrics` trait; a missing daemon leaves them disabled without failing
  the import.
- **Per-region timeout is cooperative.** Python wraps each `bo-import` region
  in `stopit.SignalTimeout(300)`; the Rust port checks the deadline between log
  downloads and uses a 10 second per-request HTTP timeout.
- **Missing log files are skipped.** A log file that is not on the server (HTTP
  404) or that the server never answers (request timeout) is logged at `DEBUG`
  and skipped; it does not abort the region, so the importer no longer restarts
  a region from the beginning because of a single missing ten-minute log.
- **Write transactions.** `QueryExecutor::execute` runs each statement in its
  own implicit transaction (tokio-postgres autocommit); `commit()`/`rollback()`
  are accepted for compatibility (`insert_many` is already a single
  multi-value `INSERT`).
- **Streaming vs. buffered downloads.** The Python provider yields strikes
  lazily while streaming each log; the Rust provider collects the lines for a
  region into memory before inserting.
- **`bo-db` grid output.** Python's `db.Strike.select_grid` returns the
  `build_grid_result` tuple, which has no `to_map()`/`to_arcgrid()` (the
  `cli/db.py` grid path only works against a mocked result). The Rust port
  builds a `data.GridData` directly and renders the arcgrid/ascii map as
  `cli/db.py` intends.
- **Usage logging runs in-process.** Instead of the Python two-step design
  (per-minute JSON reports written by `base.py` plus the `bo-webservice-insertlog`
  follow-up tool), the Rust port transforms and appends rows on a background
  thread fed by a bounded queue.  There are no intermediate JSON files and no
standalone tool to schedule.  The row is a 13-column format: the timestamp is
  the UTC wall-clock time of day as `HH:MM:SS.nnn` (milliseconds; the daily file
  name carries the date), the masked client-IP
  column is dropped, a client **platform** marker (`A` for Android, `I` for
  iOS) is added,
  and the local `x`/`y`/`data_area` columns carry the local request values (or
  `-` for the global/region flavours; a local request is also
  identified by `region == -1`).  The `city` field is padded with tabs (four
8-column tab stops, one tab less per full block, at least one) so the following
columns line up (never truncated); as a result a naive tab split yields empty
segments that consumers must ignore.
Backpressure policy: a full queue drops entries with a single `WARN` (requests
never block).  The servicelog directory must be writable beyond merely existing
(a common `/var/log/blitzortung` on a locked down server), and a runtime write
failure is reported once and then suppressed for the rest of the day instead
of erroring per row.  GeoIP is best-effort (missing/unreadable db or not-found
address -> `-`), where Python aborts on a missing db.
- **Usage-log directory and GeoIP path.** The Python service hard-codes
  `/var/log/blitzortung` (used only when it exists).  The Rust port instead
  requires an explicit directory via `--servicelog` / `BO_SERVICE_SERVICELOG` /
  `[webservice] servicelog` (aliases `BO_SERVICE_LOG_DIR` / `log_directory`) and
  is **disabled when nothing is configured** — there is no implicit
  `/var/log/blitzortung` fallback.  The GeoIP path is `--geoip-db` /
  `BO_GEOIP_DB` / `[webservice] geoip_db`, with precedence CLI > env > config.
