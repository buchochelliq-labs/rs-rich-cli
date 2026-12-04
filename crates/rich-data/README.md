# rs-rich-data

<img src="https://raw.githubusercontent.com/buchochelliq-labs/rs-rich-cli/main/docs/assets/intuituive/mascot/crates/rs-rich-data.svg" width="96" align="right" alt="Memo the elephant arranging the cells of a table">

Tabular data for [rs-rich](https://github.com/buchochelliq-labs/rs-rich-cli),
the Rust port of Python's `rich`: one row source contract with adapters
behind it, so a file, a stream of records or a query result becomes a table
without hand-written glue. This crate is an rs-rich addition, not a port:
`rich` reads no data files. It builds on
[`rs-rich-ext`](https://crates.io/crates/rs-rich-ext)'s public API.

- **Row sources.** `RowSource` yields column names, an optional schema (in
  `rich_ext::schema`'s format-neutral model) and rows of
  `rich_ext::table::Value`, one at a time. `Rows` holds them in memory and
  becomes a `rich_ext::table::TableData` to sort, group, total or style.
- **Adapters.** CSV and TSV through the port of Python's `csv` sniffer and
  reader that `rich --csv` uses, JSON Lines, any `serde::Serialize` rows,
  Arrow `RecordBatch`es (and the schema of an Arrow IPC file or stream,
  `arrow::read_schema`) behind the off-by-default `arrow` feature, and
  Polars `DataFrame`s behind the off-by-default `polars` feature (a
  `LazyFrame` collected a chunk of rows at a time with `polars-lazy`).
- **Type inference**, on request: integers, floats, booleans, dates,
  timestamps, nulls and text per column, with the evidence (how many cells
  parsed as each type) and per-column overrides.
- **Column statistics**: count, nulls, distinct values, min, max, mean,
  median, quantiles and the most common values, as a table or as a summary
  under each column heading.
- **Large results** (`window`): `Rows` feed `rich_ext`'s virtualised
  `VirtualTable`, and `RowWindow` reads one window of any forward-only
  source in constant memory, with its row count.
- **SQL result sets** (`sql`): `ResultSet` renders a query result with
  typed alignment from the schema, `NULL` marked apart from empty text, and
  a `(3 rows, 12ms)` footer, windowed with `limit` and `offset`. No
  database connection: rows come from an adapter or the caller.

```rust
use rich::Console;
use rich_data::csv::CsvReader;
use rich_data::infer::Inferrer;
use rich_data::stats::Stats;

let mut rows = CsvReader::new()
    .read("service,p99,up\nweb,120,true\napi,35.5,false\ndb,8,true\n")
    .unwrap();
let inference = Inferrer::new().infer(&rows);
inference.apply(&mut rows); // p99 becomes numbers; `--csv` never does this

let console = Console::new();
console.print(&inference); // column, type, how many cells parsed, nulls
console.print(&rows.to_table_data());
console.print(&Stats::of(&rows));
```

Conditional styles for these tables (rules that style a cell, row or
column by value, from Rust predicates or TOML rule tables) are
`rich_ext::table::rules`.

## Profiling and data quality

A **profile** says what each column of any row source holds: its inferred
type, null count and rate, distinct values, min, max, mean, median and
quartiles, and a distribution (a histogram from `rich_ext::chart::Histogram`
for a numeric column, the most common values for any other), with a
missing-value map (`rich_ext::chart::Heatmap`) of where the nulls are, rows
bucketed in order against the columns. `rich profile` draws it.

```rust
use rich::Console;
use rich_data::csv::CsvReader;
use rich_data::profile::{Profile, ProfileOptions};

let file = std::io::BufReader::new(std::fs::File::open("orders.csv")?);
let source = CsvReader::new().source(file)?; // streamed, not read whole
let options = ProfileOptions { sample: 10_000, ..Default::default() };
let profile = Profile::from_source(source, options)?.with_name("orders.csv");
Console::new().print(&profile);
println!("{}", profile.to_json()); // the same model, as JSON
```

Profiles are bounded. A `Profiler` reads one row at a time and keeps a
uniform reservoir sample (Algorithm R with a fixed seed, so a profile is
reproducible) of at most `sample` rows, 10,000 by default: types, distinct
values, statistics and distributions describe the sample, while the row
count, null counts and the missing-value map (at most 20 buckets, merged as
rows arrive) count every row. The heading prints the sample size
(`sampled 10,000 of 3,000,000 rows`), and `Profile::sampled` says whether
there was one. `CsvReader::source` and `jsonl::source` stream from any
`BufRead`, so memory is the sample, whatever the input's size.

**Nested JSON** (0.0.3): `Profile::from_json_lines` (or a `JsonProfiler` fed
`serde_json::Value`s) profiles JSON records path by path rather than as rows
of their top-level keys: `user.plan`, `tags[]`, `items[].sku`, and
`["http.status"]` for a key holding a `.` (`profile::path_key`). Each path
counts the records that lack it apart from an explicit `null`, and the JSON
types its values had, so a field that is sometimes a number and sometimes a
string is flagged as mixed. The walk is bounded (`ProfileOptions::depth`, 4
steps; `max_paths`, 200, the rest named), each path keeps a sample of its
values, and a line that is not JSON is counted rather than fatal.
`rich profile` draws JSON Lines this way, `--flat` the old way.

**Conditional styles** for a profile's table of columns:
`Profile::style_rules(rules)` takes `rich_ext::table::rules::StyleRules`, naming its
headings (`table_headers()`) and comparing the profile's own values.

**Data quality results** are a model, not an engine: a `quality::CheckResult`
holds a check's name, its column, a status (pass, warn, fail or error),
what it observed and expected, a message and a sample of the failing rows.
`QualityReport` draws them as `rich_ext`'s test report draws a test run:
failures, errors and warnings first with their failing rows, then a table
of every check and a summary (`3 passed, 1 warned, 2 failed`).
`quality::not_null` and `quality::unique` are two small checks over `Rows`.

```rust
use rich_data::quality::{self, CheckResult, QualityReport, Status};

let report = QualityReport::new([
    quality::not_null(&rows, "email")?,
    quality::unique(&rows, "id")?,
    CheckResult::new("row_count", Status::Warn).observed("3").expected(">= 100"),
]);
console.print(&report);
```

Both draw with theme keys a console theme can override: `profile::STYLES`
(`profile.title`, `profile.column`, `profile.type`, `profile.note`,
`profile.null`, `profile.mixed`) and `quality::STYLES` (`quality.pass`, `quality.warn`,
`quality.fail`, `quality.error`, `quality.check`, `quality.dim`).

## Features

| Feature | Default | What it adds |
|---|---|---|
| `arrow` | no | `rich_data::arrow`: `RecordBatch` rows, a streaming `BatchSource`, Arrow schemas in the model, and the schema explorer (`tree`, `diff`) (`arrow-array` and `arrow-schema`) |
| `polars` | no | `rich_data::polars`: `DataFrame` rows, a `FrameSource`, Polars schemas in the model with Polars' type names, and `tree`/`diff` (Polars 0.52's core, no default or `dtype-*` features) |
| `polars-lazy` | no | `polars::LazySource`: a `LazyFrame` collected a chunk of rows at a time (adds Polars' `lazy` engine) |
| `er` | no | `rich_data::er`: ER diagrams of a schema or of SQL DDL (`model`, `from_sql`), through `rs-rich-diagram` |

## Limits

JSON Lines refuses a line longer than 64 MiB, and every adapter describes
nested values to 32 levels. Streaming sources choose their columns from
the first 1,000 records (configurable) and report keys seen later instead
of growing new columns. A window holds at most 10,000 rows, and samples at
most 10,000 rows for its column widths. A streamed CSV record (a line, or a
quoted field across lines) is refused past 64 MiB, and a profile holds at most
its sample.

The `polars` feature uses Polars 0.52: 0.54 and later need a Rust newer
than the workspace's minimum (1.90), and 0.53 caps `chrono` below the
version `rs-rich-ext` uses. A Polars `LazySource` re-runs its query with a
slice for each chunk, so collect a query that sorts or groups once and read
the frame with `FrameSource`.

Independent SemVer from 0.0.1; see the repository's `AGENTS.md`.
