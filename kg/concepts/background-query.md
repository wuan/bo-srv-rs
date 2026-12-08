---
id: con:background-query
type: Concept
title: Background vs. interactive query
defined_by:
  - fn:stats::aggregate::LocalQuery::is_offline
  - fn:stats::aggregate::LocalQuery::is_interactive
  - const:stats::aggregate::OFFLINE_MINUTE_LENGTH
consumed_by:
  - file:src/map/ascii.rs
  - file:src/map/svg.rs
  - file:src/stats/render.rs
  - file:src/stats/mod.rs
  - bin:bo-servicelog-stats
documented_in:
  - doc:README.md#statistics-from-the-log-files
fixtures_in:
  - file:src/stats/tests.rs
  - file:tests/servicelog_stats.rs
related:
  - con:servicelog-row
---

The statistics split local queries into **background** (offline) traffic,
which is the cached app widget refreshing a fixed 10-minute grid, and
**interactive** traffic, which is everything a user actively requested. The
split drives the two world maps (ASCII and SVG) and the background/interactive
counts in the text and JSON reports.

Rule: a query is background only if it is a **grid** query (`query_type` `G`)
with `minute_length == 10`. Cluster queries are always interactive, even with
a 10-minute window.

The rule exists in code only (`LocalQuery::is_offline`); no OpenSpec
requirement pins it. Doc comments in the map modules, in the `stats` module
docs and in `bo-servicelog-stats` restate it; the `servicelog-query-type` change had to
update all of them, so change them together with the rule.
