---
id: con:servicelog-row
type: Concept
title: Servicelog row
specified_by:
  - spec:servicelog/every-servicelog-row-carries-a-query-type-at-column-6
  - spec:servicelog/cluster-requests-are-recorded-in-the-servicelog
  - spec:servicelog/cluster-rows-map-their-parameters-onto-the-grid-columns
  - spec:servicelog/the-access-metric-key-tags-the-query-type
  - spec:client-user-agent/usage-log-records-the-client-platform-and-version
produced_by:
  - type:service_log::ServiceLogEntry
  - fn:service_log::build_row
  - fn:service_log::access_metric_key
  - fn:service::Service::record_usage
  - bin:bo-webservice
consumed_by:
  - fn:stats::parse::parse_row
  - type:stats::parse::ServiceLogRow
  - const:stats::parse::SERVICELOG_FIELDS
  - bin:bo-servicelog-stats
documented_in:
  - doc:README.md#file-format
  - doc:README.md#usage-logging
  - doc:README.md#metrics-optional
  - doc:README.md#usage-logging-runs-in-process
  - doc:doc/service_setup.md#logs
  - doc:doc/jsonrpc_methods.md#get_global_clusters
  - doc:doc/jsonrpc_methods.md#get_local_clusters
not_documented_in:
  - doc:README.md#methods
  - doc:README.md#metrics
  - doc:doc/jsonrpc_methods.md#method-index
  - doc:doc/jsonrpc_methods.md#validation-rules
fixtures_in:
  - file:src/service_log.rs
  - file:src/stats/tests.rs
  - file:src/map/svg.rs
  - file:tests/servicelog_stats.rs
decided_in:
  - dec:2026-10-30-servicelog-query-type/query-type-as-column-6-not-appended-at-the-end
  - dec:2026-10-30-servicelog-query-type/query-type-carried-on-servicelogentry-not-passed-to-build-row
  - dec:2026-10-30-servicelog-query-type/cluster-minute-length-logged-as-interval-count-10
  - dec:2026-10-30-servicelog-query-type/grid-only-fields-are-on-cluster-rows-region-reused-as-0-1
  - dec:2026-10-30-servicelog-query-type/parser-accepts-in-the-numeric-grid-only-fields
  - dec:2026-10-30-servicelog-query-type/metric-tag-type-g-c-on-the-access-key
related:
  - con:background-query
---

One tab-separated line per successful data request (grid and cluster
methods), appended by a background thread in `bo-webservice` to
`{servicelog_dir}/servicelog_YYYY-MM-DD` and read back only by
`bo-servicelog-stats`. 15 logical fields; the full column table is in the
README (*File format*). The requirements pin only the `query_type` column,
the cluster-row mapping and the platform/version columns, so the README table
is the de-facto specification of the rest.

Before changing it:

- **Writer and parser change in the same commit.** `build_row` and `parse_row` are not connected by any call; only this concept ties them together. The parser skips any line whose field count is not `SERVICELOG_FIELDS` and only counts it as malformed, so a mismatch turns every row into a skipped line instead of an error.
- **Count logical fields, not tabs.** `city` is tab-padded, so consumers split on `'\t'` and drop empty segments; column positions in docs and tests are logical positions.
- **Literal rows live in tests** (see `fixtures_in`), including the SVG map tests; they all need the new layout.
- **The StatsD `access` key mirrors the row's tags** (`access_metric_key`), so a new row column usually wants a new metric tag too.
- **Row changes reach the statistics.** The parsed row feeds the aggregation, the maps and the reports, which classify queries by `query_type` and `minute_length` (`con:background-query`).
- **Compatibility is a decision, not a default.** The last change broke compatibility deliberately (old 14-field rows are rejected). Any new change has to decide again, in its `design.md`, whether old log files must stay readable.

Origin (history): in the archived Python implementation, the service
aggregated usage per minute into JSON reports (`base.py`,
`Blitzortung.current_data`) that the separate `bo-webservice-insertlog` tool
turned into rows. This service writes rows directly, and the masked-IP column
of the Python format is gone. The Python format is no constraint any more.
