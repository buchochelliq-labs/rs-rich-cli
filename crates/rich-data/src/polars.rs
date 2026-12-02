//! Polars `DataFrame`s as rows, and Polars schemas in the format-neutral
//! model (the `polars` feature; `LazyFrame`s behind `polars-lazy`).
//!
//! [`schema`] maps a Polars schema into [`Schema`]: integers of every width
//! are `integer`, floats `float`, `Date` is `date`, `Datetime` is
//! `timestamp` keeping its time zone, `Decimal(p, s)` is `decimal(p,s)`, and
//! lists nest. Each field keeps Polars' own type name as its
//! [native type](Field::native_type) (`Int32`, `String`,
//! `Datetime('ms', 'UTC')`; `List` for a list, whose `item` child says the
//! rest). Polars columns have no nullability flag, so every field is
//! nullable and none is required. Types the model has no name for
//! (durations, times, categoricals, structs, arrays, objects) are
//! `unknown`, with the native type saying what they are.
//!
//! [`rows`] reads a whole frame, and [`FrameSource`] yields its rows one at
//! a time. With `polars-lazy`, [`LazySource`] collects a `LazyFrame` a chunk
//! of rows at a time. Cells are [`Value::Int`] and [`Value::Float`] for
//! numbers (a `UInt64` past `i64::MAX` becomes a float), [`Value::Null`] for
//! nulls, and text for the rest, written as the `arrow` adapter writes it:
//! booleans as `true`/`false`, dates as `YYYY-MM-DD`, datetimes as
//! `YYYY-MM-DDTHH:MM:SS[.fff]` in UTC (with a `Z` when the type has a time
//! zone), times as `HH:MM:SS[.fff]`, binary as `0x…` hex and lists as
//! compact JSON. Durations are their count of the type's unit, as in
//! `arrow`. Decimals, categoricals and enums are their text (a cast to
//! `String`), and any other type Polars' own display of the value.
//!
//! The feature compiles Polars with no default features and none of its
//! `dtype-*` features (each of which also builds `polars-io`): dates,
//! datetimes and the rest are read through their physical values, so they
//! work whenever the application has enabled them in Polars.
//!
//! ```
//! use polars::prelude::*;
//! use rich_data::{polars as pl, Value};
//!
//! let frame = DataFrame::new(vec![
//!     Column::new("id".into(), [Some(1i32), None]),
//!     Column::new("name".into(), ["ada", "alan"]),
//! ])
//! .unwrap();
//! let rows = pl::rows(&frame);
//! assert_eq!(rows.columns(), ["id", "name"]);
//! assert_eq!(rows.rows()[1], [Value::Null, Value::from("alan")]);
//! let id = &rows.schema().unwrap().fields()[0];
//! assert_eq!((id.data_type().to_string(), id.native_type()), ("integer".into(), Some("Int32")));
//! ```

use polars::prelude::{
    AnyValue, Column, DataFrame, DataType as Polars, Schema as PolarsSchema, Series, TimeUnit,
};
use serde_json::Value as Json;

use rich_ext::schema::{SchemaDiff, SchemaTree};

use crate::record::MAX_DEPTH;
use crate::text::{self, date, hex, time};
use crate::{DataError, DataType, Field, Row, RowSource, Rows, Schema, Value};

/// A Polars schema in the format-neutral model.
pub fn schema(schema: &PolarsSchema) -> Schema {
    Schema::new(
        schema
            .iter()
            .map(|(name, dtype)| field(name.as_str(), dtype, 0)),
    )
}

/// One Polars column (its name and type) in the model.
pub fn field(name: &str, dtype: &Polars, depth: usize) -> Field {
    Field::new(name, data_type(dtype, depth))
        .nullable(true)
        .with_native_type(native_type(dtype))
}

/// Polars' name for a type: its own for scalars (`Int32`, `String`,
/// `Datetime('ms', 'UTC')`, `Decimal(10, 2)`), and only `List` for a list,
/// whose item is a field of its own.
pub fn native_type(dtype: &Polars) -> String {
    match dtype {
        Polars::List(_) => "List".into(),
        other => format!("{other:?}"),
    }
}

/// One Polars type in the model.
pub fn data_type(dtype: &Polars, depth: usize) -> DataType {
    if depth >= MAX_DEPTH {
        return DataType::Any;
    }
    match dtype {
        Polars::Boolean => DataType::Boolean,
        Polars::Int8
        | Polars::Int16
        | Polars::Int32
        | Polars::Int64
        | Polars::Int128
        | Polars::UInt8
        | Polars::UInt16
        | Polars::UInt32
        | Polars::UInt64
        | Polars::UInt128 => DataType::Integer,
        Polars::Float32 | Polars::Float64 => DataType::Float,
        Polars::String => DataType::String,
        Polars::Binary | Polars::BinaryOffset => DataType::Binary,
        Polars::Date => DataType::Date,
        Polars::Datetime(_, timezone) => DataType::Timestamp {
            timezone: timezone.as_ref().map(|tz| tz.to_string()),
        },
        Polars::List(item) => DataType::List(Box::new(field("item", item, depth + 1))),
        other if other.is_decimal() => decimal(other),
        _ => DataType::Unknown,
    }
}

/// A decimal's precision and scale, read from Polars' name for the type
/// (`Decimal(10, 2)`): the variant only exists with Polars'
/// `dtype-decimal`, which this crate does not enable.
fn decimal(dtype: &Polars) -> DataType {
    let name = format!("{dtype:?}");
    let parts = name
        .strip_prefix("Decimal(")
        .and_then(|rest| rest.strip_suffix(')'))
        .and_then(|inner| inner.split_once(','));
    let number = |text: &str| text.trim().parse().ok();
    DataType::Decimal {
        precision: parts.and_then(|(p, _)| number(p)),
        scale: parts
            .and_then(|(_, s)| number(s))
            .and_then(|s: u32| s.try_into().ok()),
    }
}

/// A Polars schema drawn as a tree: each field with its Polars type, and a
/// list's item under it.
///
/// ```
/// use polars::prelude::{DataType, Field, Schema, TimeUnit};
/// use rich::Console;
///
/// let schema = Schema::from_iter([
///     Field::new("id".into(), DataType::Int64),
///     Field::new("at".into(), DataType::Datetime(TimeUnit::Milliseconds, None)),
///     Field::new("tags".into(), DataType::List(Box::new(DataType::String))),
/// ]);
/// let console = Console::builder().width(60).color_system(None).build();
/// assert_eq!(
///     console.render_to_string(&rich_data::polars::tree(&schema)),
///     "schema  3 fields\n\
///      ├── id  Int64\n\
///      ├── at  Datetime('ms')\n\
///      └── tags  List\n    \
///          └── item  String"
/// );
/// ```
pub fn tree(polars: &PolarsSchema) -> SchemaTree {
    SchemaTree::from_model(schema(polars))
}

/// What changed between two Polars schemas: columns added and removed, and
/// type changes, with breaking changes marked.
pub fn diff(old: &PolarsSchema, new: &PolarsSchema) -> SchemaDiff {
    SchemaDiff::models(&schema(old), &schema(new))
}

/// A whole frame as rows, with its schema.
pub fn rows(frame: &DataFrame) -> Rows {
    let mut source = FrameSource::new(frame);
    let mut rows = Rows::new(source.columns.clone()).with_schema(source.schema.clone());
    while let Some(row) = source.next() {
        rows.push(row);
    }
    rows
}

/// A [`RowSource`] over one `DataFrame`'s rows, in order. The frame's
/// columns are shared, not copied: cloning a `DataFrame` is cheap.
#[derive(Debug)]
pub struct FrameSource {
    columns: Vec<String>,
    schema: Schema,
    readers: Vec<Reader>,
    height: usize,
    row: usize,
}

impl FrameSource {
    /// Read `frame`.
    pub fn new(frame: &DataFrame) -> Self {
        FrameSource {
            columns: frame
                .get_columns()
                .iter()
                .map(|c| c.name().to_string())
                .collect(),
            schema: schema(frame.schema()),
            readers: frame.get_columns().iter().map(Reader::column).collect(),
            height: frame.height(),
            row: 0,
        }
    }

    /// The next row, without the `Result` a [`RowSource`] wraps it in:
    /// reading a frame in memory cannot fail.
    fn next(&mut self) -> Option<Row> {
        if self.row >= self.height {
            return None;
        }
        let row = self.readers.iter().map(|r| r.cell(self.row)).collect();
        self.row += 1;
        Some(row)
    }
}

impl RowSource for FrameSource {
    fn columns(&self) -> &[String] {
        &self.columns
    }

    fn schema(&self) -> Option<&Schema> {
        Some(&self.schema)
    }

    fn next_row(&mut self) -> Option<Result<Row, DataError>> {
        self.next().map(Ok)
    }
}

/// A [`RowSource`] over a `LazyFrame`, collected `chunk` rows at a time
/// (the `polars-lazy` feature).
///
/// Each chunk is the query with a slice on the end (`slice(offset,
/// chunk)`), collected when the rows before it have been read, so at most
/// one chunk is in memory and a reader that stops early never runs the
/// rest. Polars pushes the slice down into scans where it can; a query
/// that must see every row to give any (a sort, a group-by) does that work
/// again for each chunk, so collect such a query once and read it with
/// [`FrameSource`] instead.
///
/// ```
/// use polars::prelude::*;
/// use rich_data::{polars::LazySource, RowSource, Value};
///
/// let frame = DataFrame::new(vec![Column::new("n".into(), (0..5i64).collect::<Vec<_>>())]).unwrap();
/// let source = LazySource::new(frame.lazy(), 2).unwrap();
/// let rows = source.collect_rows().unwrap();
/// assert_eq!(rows.len(), 5);
/// assert_eq!(rows.rows()[4], [Value::Int(4)]);
/// ```
#[cfg(feature = "polars-lazy")]
pub struct LazySource {
    frame: polars::prelude::LazyFrame,
    chunk: polars::prelude::IdxSize,
    offset: i64,
    columns: Vec<String>,
    schema: Schema,
    polars_schema: polars::prelude::SchemaRef,
    current: Option<FrameSource>,
    done: bool,
}

#[cfg(feature = "polars-lazy")]
impl std::fmt::Debug for LazySource {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LazySource")
            .field("chunk", &self.chunk)
            .field("offset", &self.offset)
            .field("columns", &self.columns)
            .field("done", &self.done)
            .finish_non_exhaustive()
    }
}

#[cfg(feature = "polars-lazy")]
impl LazySource {
    /// Read `frame`, `chunk` rows at a time (at least one). Resolving the
    /// query's schema is the only work done here, and the only error.
    pub fn new(mut frame: polars::prelude::LazyFrame, chunk: usize) -> Result<Self, DataError> {
        let polars_schema = frame.collect_schema().map_err(polars_error)?;
        let chunk = polars::prelude::IdxSize::try_from(chunk.max(1))
            .unwrap_or(polars::prelude::IdxSize::MAX);
        Ok(LazySource {
            frame,
            chunk,
            offset: 0,
            columns: polars_schema.iter_names().map(|n| n.to_string()).collect(),
            schema: schema(&polars_schema),
            polars_schema,
            current: None,
            done: false,
        })
    }

    /// Collect the next chunk; `false` when there are no more rows.
    fn advance(&mut self) -> Result<bool, DataError> {
        let frame = self
            .frame
            .clone()
            .slice(self.offset, self.chunk)
            .collect()
            .map_err(polars_error)?;
        let height = frame.height();
        self.offset = self.offset.saturating_add(height as i64);
        if (height as u64) < u64::from(self.chunk) {
            self.done = true;
        }
        if frame
            .schema()
            .iter_names()
            .ne(self.polars_schema.iter_names())
        {
            self.done = true;
            return Err(DataError::new(
                "a collected chunk's columns differ from the query's schema",
            ));
        }
        self.current = Some(FrameSource::new(&frame));
        Ok(height > 0)
    }
}

#[cfg(feature = "polars-lazy")]
impl RowSource for LazySource {
    fn columns(&self) -> &[String] {
        &self.columns
    }

    fn schema(&self) -> Option<&Schema> {
        Some(&self.schema)
    }

    fn next_row(&mut self) -> Option<Result<Row, DataError>> {
        loop {
            if let Some(row) = self.current.as_mut().and_then(FrameSource::next) {
                return Some(Ok(row));
            }
            if self.done {
                return None;
            }
            match self.advance() {
                Ok(true) => {}
                Ok(false) => return None,
                Err(err) => return Some(Err(err)),
            }
        }
    }
}

#[cfg(feature = "polars-lazy")]
fn polars_error(err: polars::prelude::PolarsError) -> DataError {
    DataError::new(err.to_string())
}

/// How a column's cells are read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    /// Numbers, booleans, strings and binary: the values themselves.
    Plain,
    /// Days since the epoch.
    Date,
    /// Units since the epoch, `digits` places below a second.
    Datetime { digits: u32, zoned: bool },
    /// A count of the type's unit.
    Duration,
    /// Nanoseconds since midnight.
    Time,
    /// A list of values, as JSON.
    List,
    /// Text: a cast to `String` (decimals, categoricals, enums), or Polars'
    /// display of the value when there is no such cast.
    Text,
}

/// One column, ready to read cells from: its physical values for temporal
/// types, a `String` cast for [`Kind::Text`], one chunk either way.
#[derive(Debug)]
struct Reader {
    kind: Kind,
    series: Series,
    /// The list's item type, for [`Kind::List`].
    item: Option<Polars>,
}

impl Reader {
    fn column(column: &Column) -> Self {
        Reader::series(column.as_materialized_series())
    }

    fn series(series: &Series) -> Self {
        let dtype = series.dtype();
        let kind = kind(dtype);
        let item = match dtype {
            Polars::List(item) => Some(item.as_ref().clone()),
            _ => None,
        };
        let series = match kind {
            Kind::Date | Kind::Datetime { .. } | Kind::Duration | Kind::Time => {
                series.to_physical_repr().into_owned()
            }
            Kind::Text => series
                .cast(&Polars::String)
                .unwrap_or_else(|_| series.clone()),
            Kind::Plain | Kind::List => series.clone(),
        };
        Reader {
            kind,
            series: series.rechunk(),
            item,
        }
    }

    fn cell(&self, index: usize) -> Value {
        let Ok(value) = self.series.get(index) else {
            return Value::Null;
        };
        if matches!(value, AnyValue::Null) {
            return Value::Null;
        }
        match self.kind {
            Kind::Plain => plain(&value),
            Kind::Date => match integer(&value) {
                Some(days) => Value::Str(date(days as i64)),
                None => plain(&value),
            },
            Kind::Datetime { digits, zoned } => match integer(&value) {
                Some(raw) => Value::Str(text::timestamp(raw, digits, zoned)),
                None => plain(&value),
            },
            Kind::Duration => plain(&value),
            Kind::Time => match integer(&value) {
                Some(raw) => {
                    let (seconds, fraction) = text::split(raw, 9);
                    Value::Str(time(seconds, fraction))
                }
                None => plain(&value),
            },
            Kind::List => Value::Str(self.json(&value, 0).to_string()),
            Kind::Text => match value {
                AnyValue::String(s) => Value::Str(s.to_string()),
                AnyValue::StringOwned(s) => Value::Str(s.to_string()),
                other => Value::Str(other.to_string()),
            },
        }
    }

    /// A list cell's items as a JSON array.
    fn json(&self, value: &AnyValue<'_>, depth: usize) -> Json {
        let AnyValue::List(items) = value else {
            return Json::String(value.to_string());
        };
        if depth >= MAX_DEPTH {
            return Json::String("…".into());
        }
        let items = match &self.item {
            Some(item) if items.dtype() != item => items.cast(item).unwrap_or(items.clone()),
            _ => items.clone(),
        };
        let reader = Reader::series(&items);
        Json::Array(
            (0..items.len())
                .map(|i| reader.item_json(i, depth + 1))
                .collect(),
        )
    }

    /// One item of a list as JSON.
    fn item_json(&self, index: usize, depth: usize) -> Json {
        if self.kind == Kind::List {
            return match self.series.get(index) {
                Ok(AnyValue::Null) | Err(_) => Json::Null,
                Ok(value) => self.json(&value, depth),
            };
        }
        match self.cell(index) {
            Value::Null => Json::Null,
            Value::Int(n) => Json::from(n),
            Value::Float(f) => serde_json::Number::from_f64(f).map_or(Json::Null, Json::Number),
            Value::Str(s) if self.series.dtype() == &Polars::Boolean => Json::Bool(s == "true"),
            other => Json::String(other.plain()),
        }
    }
}

/// How cells of `dtype` are read.
fn kind(dtype: &Polars) -> Kind {
    match dtype {
        Polars::Null
        | Polars::Boolean
        | Polars::Int8
        | Polars::Int16
        | Polars::Int32
        | Polars::Int64
        | Polars::Int128
        | Polars::UInt8
        | Polars::UInt16
        | Polars::UInt32
        | Polars::UInt64
        | Polars::UInt128
        | Polars::Float32
        | Polars::Float64
        | Polars::String
        | Polars::Binary
        | Polars::BinaryOffset => Kind::Plain,
        Polars::Date => Kind::Date,
        Polars::Datetime(unit, timezone) => Kind::Datetime {
            digits: digits(*unit),
            zoned: timezone.is_some(),
        },
        Polars::Duration(_) => Kind::Duration,
        Polars::Time => Kind::Time,
        Polars::List(_) => Kind::List,
        _ => Kind::Text,
    }
}

/// How many decimal places below a second `unit` is.
fn digits(unit: TimeUnit) -> u32 {
    match unit {
        TimeUnit::Milliseconds => 3,
        TimeUnit::Microseconds => 6,
        TimeUnit::Nanoseconds => 9,
    }
}

/// An integer value of any width.
fn integer(value: &AnyValue<'_>) -> Option<i128> {
    Some(match *value {
        AnyValue::Int8(n) => i128::from(n),
        AnyValue::Int16(n) => i128::from(n),
        AnyValue::Int32(n) => i128::from(n),
        AnyValue::Int64(n) => i128::from(n),
        AnyValue::Int128(n) => n,
        AnyValue::UInt8(n) => i128::from(n),
        AnyValue::UInt16(n) => i128::from(n),
        AnyValue::UInt32(n) => i128::from(n),
        AnyValue::UInt64(n) => i128::from(n),
        AnyValue::UInt128(n) => i128::try_from(n).unwrap_or(i128::MAX),
        _ => return None,
    })
}

/// A plain value: numbers as numbers, the rest as text.
fn plain(value: &AnyValue<'_>) -> Value {
    // Above `i128::MAX`, `integer` saturates, so read unsigned 128-bit values whole.
    if let AnyValue::UInt128(n) = *value {
        return i64::try_from(n).map_or(Value::Float(n as f64), Value::Int);
    }
    if let Some(n) = integer(value) {
        return i64::try_from(n).map_or(Value::Float(n as f64), Value::Int);
    }
    match value {
        AnyValue::Null => Value::Null,
        AnyValue::Float32(f) => Value::Float(f64::from(*f)),
        AnyValue::Float64(f) => Value::Float(*f),
        AnyValue::Boolean(b) => Value::Str(b.to_string()),
        AnyValue::String(s) => Value::Str(s.to_string()),
        AnyValue::StringOwned(s) => Value::Str(s.to_string()),
        AnyValue::Binary(b) => Value::Str(hex(b)),
        AnyValue::BinaryOwned(b) => Value::Str(hex(b)),
        other => Value::Str(other.to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use polars::prelude::{DataFrame, NamedFrom, TimeZone};

    fn frame(columns: Vec<Column>) -> DataFrame {
        DataFrame::new(columns).unwrap()
    }

    #[test]
    fn large_unsigned_128_bit_values_are_not_clamped() {
        assert_eq!(
            plain(&AnyValue::UInt128(u128::MAX)),
            Value::Float(u128::MAX as f64)
        );
        assert_eq!(
            plain(&AnyValue::UInt128(1 << 127)),
            Value::Float((1u128 << 127) as f64)
        );
        assert_eq!(plain(&AnyValue::UInt128(7)), Value::Int(7));
    }

    #[test]
    fn scalars_become_cells() {
        let frame = frame(vec![
            Column::new("i32".into(), [Some(-3i32), None]),
            Column::new("u64".into(), [u64::MAX, 7]),
            Column::new("f32".into(), [1.5f32, -0.25]),
            Column::new("ok".into(), [true, false]),
            Column::new("name".into(), [Some("ada"), None]),
            Column::new("blob".into(), [&b"\x00\xff"[..], &b"hi"[..]]),
        ]);
        let rows = rows(&frame);
        assert_eq!(
            rows.rows(),
            [
                vec![
                    Value::Int(-3),
                    Value::Float(u64::MAX as f64),
                    Value::Float(1.5),
                    Value::from("true"),
                    Value::from("ada"),
                    Value::from("0x00ff"),
                ],
                vec![
                    Value::Null,
                    Value::Int(7),
                    Value::Float(-0.25),
                    Value::from("false"),
                    Value::Null,
                    Value::from("0x6869"),
                ],
            ]
        );
    }

    #[test]
    fn schemas_keep_polars_names() {
        let schema = schema(&PolarsSchema::from_iter([
            polars::prelude::Field::new("id".into(), Polars::UInt32),
            polars::prelude::Field::new(
                "at".into(),
                Polars::Datetime(TimeUnit::Microseconds, Some(TimeZone::UTC)),
            ),
            polars::prelude::Field::new("day".into(), Polars::Date),
            polars::prelude::Field::new("took".into(), Polars::Duration(TimeUnit::Milliseconds)),
            polars::prelude::Field::new(
                "nested".into(),
                Polars::List(Box::new(Polars::List(Box::new(Polars::Float64)))),
            ),
        ]));
        let described: Vec<(String, String, Option<&str>, bool, bool)> = schema
            .fields()
            .iter()
            .map(|f| {
                (
                    f.name().to_string(),
                    f.data_type().to_string(),
                    f.native_type(),
                    f.is_nullable(),
                    f.is_required(),
                )
            })
            .collect();
        assert_eq!(
            described,
            [
                ("id".into(), "integer".into(), Some("UInt32"), true, false),
                (
                    "at".into(),
                    "timestamp[UTC]".into(),
                    Some("Datetime('μs', 'UTC')"),
                    true,
                    false
                ),
                ("day".into(), "date".into(), Some("Date"), true, false),
                (
                    "took".into(),
                    "unknown".into(),
                    Some("Duration('ms')"),
                    true,
                    false
                ),
                (
                    "nested".into(),
                    "list<list<float>>".into(),
                    Some("List"),
                    true,
                    false
                ),
            ]
        );
    }

    #[test]
    fn temporal_cells_format_from_physical_values() {
        let reader = |dtype: Polars, value: AnyValue<'static>| {
            let series = Series::from_any_values("x".into(), &[value], true).unwrap();
            Reader {
                kind: kind(&dtype),
                series,
                item: None,
            }
            .cell(0)
        };
        assert_eq!(
            reader(Polars::Date, AnyValue::Int32(20_000)),
            Value::from("2024-10-04")
        );
        assert_eq!(
            reader(Polars::Date, AnyValue::Int32(-1)),
            Value::from("1969-12-31")
        );
        assert_eq!(
            reader(
                Polars::Datetime(TimeUnit::Milliseconds, None),
                AnyValue::Int64(1_700_000_000_250)
            ),
            Value::from("2023-11-14T22:13:20.25")
        );
        assert_eq!(
            reader(
                Polars::Datetime(TimeUnit::Nanoseconds, Some(TimeZone::UTC)),
                AnyValue::Int64(-1)
            ),
            Value::from("1969-12-31T23:59:59.999999999Z")
        );
        assert_eq!(
            reader(Polars::Time, AnyValue::Int64(3_723_000_000_000)),
            Value::from("01:02:03")
        );
        assert_eq!(
            reader(
                Polars::Duration(TimeUnit::Microseconds),
                AnyValue::Int64(1_500)
            ),
            Value::Int(1_500)
        );
    }

    #[test]
    fn lists_are_json() {
        let inner = |values: &[Option<i64>]| Series::new("".into(), values);
        let list = Series::new("xs".into(), [inner(&[Some(1), None]), inner(&[])]);
        let flags = Series::new(
            "flags".into(),
            [
                Series::new("".into(), [true, false]),
                Series::new("".into(), [false, true]),
            ],
        );
        let names = Series::new(
            "names".into(),
            [
                Series::new("".into(), ["a\"b"]),
                Series::new("".into(), ["c"]),
            ],
        );
        let frame = frame(vec![list.into(), flags.into(), names.into()]);
        let rows = rows(&frame);
        assert_eq!(
            rows.rows(),
            [
                vec![
                    Value::from("[1,null]"),
                    Value::from("[true,false]"),
                    Value::from("[\"a\\\"b\"]")
                ],
                vec![
                    Value::from("[]"),
                    Value::from("[false,true]"),
                    Value::from("[\"c\"]")
                ],
            ]
        );
    }

    #[test]
    fn decimals_read_their_precision_and_scale_from_the_name() {
        assert_eq!(
            data_type(&Polars::Int8, MAX_DEPTH),
            DataType::Any,
            "nesting is bounded"
        );
        assert_eq!(
            decimal(&Polars::String),
            DataType::Decimal {
                precision: None,
                scale: None
            }
        );
    }

    #[test]
    fn a_frame_source_streams_rows_and_an_empty_frame_has_none() {
        let frame = frame(vec![Column::new("n".into(), [1i64, 2, 3])]);
        let mut source = FrameSource::new(&frame);
        assert_eq!(source.columns(), ["n"]);
        assert_eq!(source.next_row(), Some(Ok(vec![Value::Int(1)])));
        let rest = source.collect_rows().unwrap();
        assert_eq!(rest.len(), 2);
        let empty = DataFrame::empty();
        assert!(rows(&empty).is_empty());
    }

    #[test]
    fn numeric_columns_right_justify() {
        let frame = frame(vec![
            Column::new("service".into(), ["web", "api"]),
            Column::new("p99".into(), [120.0f64, 35.5]),
        ]);
        let console = rich::Console::builder()
            .width(30)
            .color_system(None)
            .build();
        let out = console.render_to_string(&rows(&frame).to_table_data());
        assert!(out.contains("│ web     │  120 │"), "{out}");
        assert!(out.contains("│ api     │ 35.5 │"), "{out}");
    }

    #[cfg(feature = "polars-lazy")]
    #[test]
    fn a_lazy_source_collects_in_chunks() {
        use polars::prelude::{IntoLazy, col, lit};
        let frame = frame(vec![
            Column::new("n".into(), (0..7i64).collect::<Vec<_>>()),
            Column::new(
                "half".into(),
                (0..7).map(|n| n as f64 / 2.0).collect::<Vec<_>>(),
            ),
        ]);
        for chunk in [1, 3, 7, 100] {
            let source = LazySource::new(frame.clone().lazy(), chunk).unwrap();
            assert_eq!(source.columns(), ["n", "half"]);
            let rows = source.collect_rows().unwrap();
            assert_eq!(rows.len(), 7, "chunk {chunk}");
            assert_eq!(rows.rows()[6], [Value::Int(6), Value::Float(3.0)]);
        }
        let filtered = frame.lazy().filter(col("n").gt(lit(4i64)));
        let mut source = LazySource::new(filtered, 1).unwrap();
        assert_eq!(
            source.next_row(),
            Some(Ok(vec![Value::Int(5), Value::Float(2.5)]))
        );
        assert_eq!(
            source.next_row(),
            Some(Ok(vec![Value::Int(6), Value::Float(3.0)]))
        );
        assert_eq!(source.next_row(), None);
        assert_eq!(source.next_row(), None);
    }
}
