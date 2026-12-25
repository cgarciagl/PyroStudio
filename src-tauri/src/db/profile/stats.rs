//! Column statistics computed on our side, row by row, so every engine gives the
//! same figures (MariaDB/MySQL, SQLite and Firebird have no percentile functions).
//!
//! Memory is bounded whatever the number of rows: percentiles and histograms come
//! from a reservoir, and distinct values are counted exactly up to a limit and
//! estimated from then on. [`ColumnProfile::approximate`] says when that happened.

use crate::db::backend::ExportCell;
use chrono::{DateTime, NaiveDate, NaiveDateTime, NaiveTime};
use serde::Serialize;
use serde_json::Value;
use std::collections::{HashMap, HashSet};
use std::hash::{BuildHasher, BuildHasherDefault, DefaultHasher, Hash, Hasher};

/// Values kept per column for percentiles and the histogram.
const RESERVOIR: usize = 50_000;
/// Hashes kept per column; more distinct values than this are estimated.
const DISTINCT_LIMIT: usize = 60_000;
/// Different values whose frequency is counted.
const COUNTED_VALUES: usize = 5_000;
const TOP_VALUES: usize = 12;
const HISTOGRAM_BINS: usize = 24;
/// Longer texts are cut when shown as a frequent value.
const MAX_SHOWN_CHARS: usize = 120;
const SECONDS_PER_DAY: f64 = 86_400.0;

/// What the declared type of a column allows its values to be read as.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DeclaredKind {
    Number,
    Date,
    Bool,
    /// Never read as numbers (codes such as `00123`), but SQLite keeps dates here.
    Text,
    /// Binary, documents and long texts: only whether there is a value.
    PresenceOnly,
    /// Query results: decided by the values.
    Unknown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ProfileKind {
    Number,
    Date,
    Bool,
    Text,
    Other,
    Empty,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ProfileNote {
    Unique,
    Constant,
    Empty,
    MostlyNull,
    Outliers,
}

#[derive(Debug, Clone, Serialize)]
pub struct HistogramBin {
    /// Number, or ISO text for dates.
    pub from: Value,
    pub to: Value,
    /// Whether values equal to `to` belong here (last bin of decimal values).
    pub includes_to: bool,
    pub count: u64,
}

#[derive(Debug, Clone, Serialize)]
pub struct FrequentValue {
    pub value: String,
    /// The text was cut, so it cannot be used to look for its rows.
    pub truncated: bool,
    pub count: u64,
}

#[derive(Debug, Clone, Serialize)]
pub struct Outliers {
    pub below: Option<Value>,
    pub above: Option<Value>,
    pub count: u64,
}

#[derive(Debug, Clone, Serialize)]
pub struct ColumnProfile {
    pub name: String,
    pub data_type: String,
    pub kind: ProfileKind,
    pub nulls: u64,
    /// `None` when only the presence of a value was read.
    pub distinct: Option<u64>,
    /// `distinct`, percentiles or the histogram are estimates.
    pub approximate: bool,
    pub min: Option<Value>,
    pub max: Option<Value>,
    pub mean: Option<f64>,
    pub std_dev: Option<f64>,
    pub p25: Option<Value>,
    pub median: Option<Value>,
    pub p75: Option<Value>,
    pub p95: Option<Value>,
    pub histogram: Vec<HistogramBin>,
    pub top_values: Vec<FrequentValue>,
    pub outliers: Option<Outliers>,
    pub notes: Vec<ProfileNote>,
}

/// Numeric reading of a column: exact extremes and moments, sampled percentiles.
#[derive(Default)]
struct Measure {
    count: u64,
    min: f64,
    max: f64,
    mean: f64,
    squares: f64,
    integral: bool,
    /// Dates: some value has a time of day.
    with_time: bool,
    reservoir: Vec<f64>,
}

impl Measure {
    fn add(&mut self, value: f64, random: &mut Random) {
        if self.count == 0 {
            (self.min, self.max, self.integral) = (value, value, true);
        }
        self.count += 1;
        self.min = self.min.min(value);
        self.max = self.max.max(value);
        self.integral &= value.fract() == 0.0;
        let delta = value - self.mean;
        self.mean += delta / self.count as f64;
        self.squares += delta * (value - self.mean);
        if self.reservoir.len() < RESERVOIR {
            self.reservoir.push(value);
        } else {
            let slot = random.below(self.count) as usize;
            if slot < RESERVOIR {
                self.reservoir[slot] = value;
            }
        }
    }
}

/// Exact up to [`DISTINCT_LIMIT`]; then keeps one hash of every 2, 4, 8… (adaptive
/// sampling), which estimates the count within about 1 %.
#[derive(Default)]
struct DistinctCounter {
    hashes: HashSet<u64, BuildHasherDefault<DefaultHasher>>,
    level: u32,
}

impl DistinctCounter {
    fn add(&mut self, hash: u64) {
        if hash.trailing_zeros() < self.level {
            return;
        }
        self.hashes.insert(hash);
        while self.hashes.len() > DISTINCT_LIMIT {
            self.level += 1;
            let level = self.level;
            self.hashes.retain(|h| h.trailing_zeros() >= level);
        }
    }

    fn estimate(&self) -> u64 {
        (self.hashes.len() as u64) << self.level
    }
}

/// SplitMix64: repeatable, so profiling twice the same data gives the same figures.
pub struct Random(u64);

impl Random {
    pub fn new(seed: u64) -> Self {
        Self(seed)
    }

    /// Uniform in `0..limit` (`limit` > 0).
    pub fn below(&mut self, limit: u64) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        (z ^ (z >> 31)) % limit.max(1)
    }
}

pub struct ColumnStats {
    name: String,
    data_type: String,
    declared: DeclaredKind,
    nulls: u64,
    present: u64,
    booleans: u64,
    distinct: DistinctCounter,
    counts: HashMap<String, u64>,
    counts_complete: bool,
    numbers: Measure,
    dates: Measure,
    random: Random,
}

impl ColumnStats {
    pub fn new(name: String, data_type: String, declared: DeclaredKind) -> Self {
        Self {
            name,
            data_type,
            declared,
            nulls: 0,
            present: 0,
            booleans: 0,
            distinct: DistinctCounter::default(),
            counts: HashMap::new(),
            counts_complete: true,
            numbers: Measure::default(),
            dates: Measure::default(),
            random: Random::new(0x5EED),
        }
    }

    pub fn add(&mut self, cell: &ExportCell) {
        if self.declared == DeclaredKind::PresenceOnly {
            // The query selects 1 when there is a value and 0 when it is NULL.
            match cell {
                ExportCell::Number(n) if *n != 0.0 => self.present += 1,
                ExportCell::Text { value, .. } if value.trim() != "0" => self.present += 1,
                ExportCell::Bool(true) => self.present += 1,
                _ => self.nulls += 1,
            }
            return;
        }
        let text = match cell {
            ExportCell::Blank => {
                self.nulls += 1;
                return;
            }
            ExportCell::Bool(flag) => {
                self.booleans += 1;
                flag.to_string()
            }
            ExportCell::Number(n) => n.to_string(),
            ExportCell::Text { value, .. } => value.clone(),
        };
        self.present += 1;
        self.distinct.add(hash_text(&text));

        // A column stops being read as numbers (or dates) at the first value that is not one.
        if self.reads_numbers() {
            let number = match cell {
                ExportCell::Number(n) => Some(*n),
                ExportCell::Text { value, .. } => {
                    parse_number(value, self.declared == DeclaredKind::Number)
                }
                _ => None,
            };
            if let Some(number) = number {
                self.numbers.add(number, &mut self.random);
            }
        }
        if self.reads_dates() {
            if let ExportCell::Text { value, .. } = cell {
                if let Some((seconds, with_time)) = parse_date(value) {
                    self.dates.with_time |= with_time;
                    self.dates.add(seconds, &mut self.random);
                }
            }
        }

        if let Some(count) = self.counts.get_mut(&text) {
            *count += 1;
        } else if self.counts.len() < COUNTED_VALUES {
            self.counts.insert(text, 1);
        } else {
            self.counts_complete = false;
        }
    }

    fn reads_numbers(&self) -> bool {
        matches!(self.declared, DeclaredKind::Number | DeclaredKind::Unknown)
            && self.numbers.count + 1 == self.present
    }

    fn reads_dates(&self) -> bool {
        matches!(
            self.declared,
            DeclaredKind::Date | DeclaredKind::Text | DeclaredKind::Unknown
        ) && self.dates.count + 1 == self.present
    }

    pub fn finish(self) -> ColumnProfile {
        let rows = self.nulls + self.present;
        let presence_only = self.declared == DeclaredKind::PresenceOnly;
        let kind = if self.present == 0 {
            ProfileKind::Empty
        } else if presence_only {
            ProfileKind::Other
        } else if self.booleans == self.present || self.declared == DeclaredKind::Bool {
            ProfileKind::Bool
        } else if self.numbers.count == self.present {
            ProfileKind::Number
        } else if self.dates.count == self.present {
            ProfileKind::Date
        } else {
            ProfileKind::Text
        };
        let distinct = self.distinct.estimate().min(self.present);
        let unique = !presence_only && rows > 1 && distinct == rows && self.distinct.level == 0;

        let mut notes = Vec::new();
        if self.present == 0 {
            notes.push(ProfileNote::Empty);
        } else if self.nulls * 10 >= rows * 9 {
            notes.push(ProfileNote::MostlyNull);
        }
        if unique {
            notes.push(ProfileNote::Unique);
        }
        if !presence_only && distinct == 1 && self.present > 1 {
            notes.push(ProfileNote::Constant);
        }

        let mut profile = ColumnProfile {
            name: self.name,
            data_type: self.data_type,
            kind,
            nulls: self.nulls,
            distinct: (!presence_only).then_some(distinct),
            approximate: self.distinct.level > 0,
            min: None,
            max: None,
            mean: None,
            std_dev: None,
            p25: None,
            median: None,
            p75: None,
            p95: None,
            histogram: Vec::new(),
            top_values: Vec::new(),
            outliers: None,
            notes,
        };

        let date = kind == ProfileKind::Date;
        let measure = if date { self.dates } else { self.numbers };
        if date || kind == ProfileKind::Number {
            describe(&mut profile, measure, date, unique);
        }
        // Values that appear once say nothing about the column.
        if self.counts_complete || self.counts.values().any(|&c| c > 1) {
            let mut top: Vec<(String, u64)> = self
                .counts
                .into_iter()
                .filter(|(_, c)| *c > 1 || distinct <= TOP_VALUES as u64)
                .collect();
            top.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
            top.truncate(TOP_VALUES);
            profile.top_values = top
                .into_iter()
                .map(|(value, count)| {
                    let truncated = value.chars().count() > MAX_SHOWN_CHARS;
                    FrequentValue {
                        value: if truncated {
                            value.chars().take(MAX_SHOWN_CHARS).collect()
                        } else {
                            value
                        },
                        truncated,
                        count,
                    }
                })
                .collect();
        }
        profile
    }
}

/// Extremes, percentiles, histogram and outliers of a numeric or date column.
fn describe(profile: &mut ColumnProfile, measure: Measure, date: bool, unique: bool) {
    let show = |value: f64| shown(value, date, measure.with_time);
    let mut sorted = measure.reservoir;
    sorted.sort_by(f64::total_cmp);
    let sampled = measure.count > sorted.len() as u64;
    let scale = measure.count as f64 / sorted.len() as f64;
    let (p25, p75) = (quantile(&sorted, 0.25), quantile(&sorted, 0.75));

    profile.approximate |= sampled;
    profile.min = Some(show(measure.min));
    profile.max = Some(show(measure.max));
    profile.p25 = Some(show(p25));
    profile.median = Some(show(quantile(&sorted, 0.5)));
    profile.p75 = Some(show(p75));
    profile.p95 = Some(show(quantile(&sorted, 0.95)));
    if !date {
        profile.mean = Some(measure.mean);
        profile.std_dev = Some((measure.squares / measure.count as f64).sqrt());
    }

    // Tukey's outer fences: far from the bulk of the values, not just the tails.
    let spread = p75 - p25;
    let (mut low, mut high) = (measure.min, measure.max);
    if spread > 0.0 && !unique && !date {
        let (fence_low, fence_high) = (p25 - 3.0 * spread, p75 + 3.0 * spread);
        let outside = sorted
            .iter()
            .filter(|v| **v < fence_low || **v > fence_high)
            .count();
        // The extremes are exact even when the reservoir missed them.
        if outside > 0 || measure.min < fence_low || measure.max > fence_high {
            profile.outliers = Some(Outliers {
                below: (measure.min < fence_low).then(|| show(fence_low)),
                above: (measure.max > fence_high).then(|| show(fence_high)),
                count: ((outside as f64 * scale).round() as u64).max(1),
            });
            profile.notes.push(ProfileNote::Outliers);
            let inside = |v: &&f64| **v >= fence_low && **v <= fence_high;
            low = sorted.iter().find(inside).copied().unwrap_or(low);
            high = sorted.iter().rfind(inside).copied().unwrap_or(high);
        }
    }

    let whole_steps = (measure.integral && !date) || (date && !measure.with_time);
    let unit = if date { SECONDS_PER_DAY } else { 1.0 };
    let (start, width, bins) = if whole_steps {
        // Whole numbers and days: bins hold the same number of them.
        let first = (low / unit).floor();
        let steps = (high / unit).floor() - first + 1.0;
        let width = (steps / HISTOGRAM_BINS as f64).ceil().max(1.0);
        (
            first * unit,
            width * unit,
            ((steps / width).ceil() as usize).clamp(1, HISTOGRAM_BINS),
        )
    } else if high > low {
        (low, (high - low) / HISTOGRAM_BINS as f64, HISTOGRAM_BINS)
    } else {
        (low, 0.0, 1)
    };
    let mut counts = vec![0u64; bins];
    for value in sorted.iter().filter(|v| **v >= low && **v <= high) {
        let bin = if width > 0.0 {
            ((value - start) / width) as usize
        } else {
            0
        };
        counts[bin.min(bins - 1)] += 1;
    }
    profile.histogram = counts
        .into_iter()
        .enumerate()
        .map(|(i, count)| HistogramBin {
            from: show(start + width * i as f64),
            to: show(if !whole_steps && i + 1 == bins {
                high
            } else {
                start + width * (i + 1) as f64
            }),
            includes_to: !whole_steps && i + 1 == bins,
            count: (count as f64 * scale).round() as u64,
        })
        .collect();
}

fn hash_text(text: &str) -> u64 {
    let mut hasher = BuildHasherDefault::<DefaultHasher>::default().build_hasher();
    text.hash(&mut hasher);
    hasher.finish()
}

/// Linear interpolation between the closest values (as in pandas and Excel).
fn quantile(sorted: &[f64], q: f64) -> f64 {
    let position = q * (sorted.len() - 1) as f64;
    let (below, above) = (
        sorted[position.floor() as usize],
        sorted[position.ceil() as usize],
    );
    below + (above - below) * position.fract()
}

/// Without a declared type, codes such as `007` or `+34` stay as text.
fn parse_number(text: &str, declared: bool) -> Option<f64> {
    let text = text.trim();
    let digits = text.strip_prefix('-').unwrap_or(text);
    if !digits.starts_with(|c: char| c.is_ascii_digit() || c == '.') {
        return None;
    }
    if !declared && digits.len() > 1 && digits.starts_with('0') && !digits.starts_with("0.") {
        return None;
    }
    text.parse::<f64>().ok().filter(|n| n.is_finite())
}

/// Seconds since 1970 of `YYYY-MM-DD[ T]HH:MM[:SS[.fff]][zone]`, and whether
/// there is a time of day. The zone is ignored: values are compared as shown.
fn parse_date(text: &str) -> Option<(f64, bool)> {
    let text = text.trim();
    let date = NaiveDate::parse_from_str(text.get(..10)?, "%Y-%m-%d").ok()?;
    let rest = &text[10..];
    if rest.is_empty() {
        return Some((
            date.and_time(NaiveTime::MIN).and_utc().timestamp() as f64,
            false,
        ));
    }
    let clock = rest.strip_prefix([' ', 'T'])?;
    let end = clock
        .find(|c: char| !(c.is_ascii_digit() || c == ':' || c == '.'))
        .unwrap_or(clock.len());
    let time = ["%H:%M:%S%.f", "%H:%M"]
        .iter()
        .find_map(|format| NaiveTime::parse_from_str(&clock[..end], format).ok())?;
    let moment = NaiveDateTime::new(date, time);
    Some((
        moment.and_utc().timestamp_millis() as f64 / 1000.0,
        time != NaiveTime::MIN,
    ))
}

fn shown(value: f64, date: bool, with_time: bool) -> Value {
    if !date {
        return Value::from(value);
    }
    let format = if with_time {
        "%Y-%m-%d %H:%M:%S"
    } else {
        "%Y-%m-%d"
    };
    DateTime::from_timestamp(value.floor() as i64, 0)
        .map(|moment| Value::from(moment.format(format).to_string()))
        .unwrap_or(Value::Null)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(value: &str) -> ExportCell {
        ExportCell::unsized_text(value.into())
    }

    fn profile(
        declared: DeclaredKind,
        cells: impl IntoIterator<Item = ExportCell>,
    ) -> ColumnProfile {
        let mut stats = ColumnStats::new("c".into(), String::new(), declared);
        for cell in cells {
            stats.add(&cell);
        }
        stats.finish()
    }

    #[test]
    fn describes_numbers_with_nulls_and_outliers() {
        let cells = (1..=100)
            .map(|n| ExportCell::Number((n % 10) as f64))
            .chain([ExportCell::Number(5000.0), ExportCell::Blank]);
        let p = profile(DeclaredKind::Number, cells);
        assert_eq!(p.kind, ProfileKind::Number);
        assert_eq!((p.nulls, p.distinct), (1, Some(11)));
        assert_eq!(p.max, Some(Value::from(5000.0)));
        assert_eq!(p.median, Some(Value::from(5.0)));
        let outliers = p.outliers.unwrap();
        assert_eq!((outliers.count, outliers.below), (1, None));
        assert_eq!(p.notes, [ProfileNote::Outliers]);
        // The outlier does not flatten the histogram.
        assert_eq!(p.histogram.iter().map(|b| b.count).sum::<u64>(), 100);
        assert_eq!(p.histogram[0].from, Value::from(0.0));
        assert_eq!(p.histogram[0].to, Value::from(1.0));
        assert_eq!(p.histogram.len(), 10);
        assert!(!p.approximate);
    }

    #[test]
    fn decimals_sent_as_text_are_numbers_only_when_they_can_be() {
        let decimals = profile(DeclaredKind::Number, ["10.50", "007.25", "-3"].map(text));
        assert_eq!(decimals.kind, ProfileKind::Number);
        assert_eq!(decimals.min, Some(Value::from(-3.0)));
        let codes = profile(DeclaredKind::Unknown, ["007", "12", "15"].map(text));
        assert_eq!(codes.kind, ProfileKind::Text);
        let declared_text = profile(DeclaredKind::Text, ["12", "15"].map(text));
        assert_eq!(declared_text.kind, ProfileKind::Text);
    }

    #[test]
    fn reads_dates_in_text_columns() {
        let p = profile(
            DeclaredKind::Text,
            ["2026-01-01", "2026-01-03", "2026-01-03"].map(text),
        );
        assert_eq!(p.kind, ProfileKind::Date);
        assert_eq!(p.min, Some(Value::from("2026-01-01")));
        let counts: Vec<u64> = p.histogram.iter().map(|b| b.count).collect();
        assert_eq!(counts, [1, 0, 2]);
        assert_eq!(p.histogram[2].to, Value::from("2026-01-04"));
        let p = profile(
            DeclaredKind::Date,
            ["2026-01-01T10:00:00.5+02:00", "1969-12-31 23:00"].map(text),
        );
        assert_eq!(p.min, Some(Value::from("1969-12-31 23:00:00")));
        assert_eq!(
            profile(DeclaredKind::Text, ["2026-01-01", "ayer"].map(text)).kind,
            ProfileKind::Text
        );
        // Multi-byte text around the cut must not panic.
        assert_eq!(
            profile(DeclaredKind::Text, ["ááááááááá", "日本語日本語"].map(text)).kind,
            ProfileKind::Text
        );
    }

    #[test]
    fn notes_unique_constant_and_empty_columns() {
        let unique = profile(
            DeclaredKind::Number,
            (0..50).map(|n| ExportCell::Number(n as f64)),
        );
        assert_eq!(unique.notes, [ProfileNote::Unique]);
        assert!(unique.top_values.is_empty());
        let constant = profile(DeclaredKind::Text, ["MXN", "MXN"].map(text));
        assert_eq!(constant.notes, [ProfileNote::Constant]);
        assert_eq!(constant.top_values[0].count, 2);
        let empty = profile(DeclaredKind::Text, [ExportCell::Blank]);
        assert_eq!(
            (empty.kind, empty.notes.as_slice()),
            (ProfileKind::Empty, &[ProfileNote::Empty][..])
        );
        let almost = profile(
            DeclaredKind::Text,
            std::iter::repeat_n(ExportCell::Blank, 95).chain((0..5).map(|n| text(&n.to_string()))),
        );
        assert_eq!(almost.notes, [ProfileNote::MostlyNull]);
        let presence = profile(
            DeclaredKind::PresenceOnly,
            [ExportCell::Number(1.0), ExportCell::Number(0.0), text("1")],
        );
        assert_eq!(
            (presence.kind, presence.nulls, presence.distinct),
            (ProfileKind::Other, 1, None)
        );
    }

    #[test]
    fn estimates_stay_close_past_the_memory_limits() {
        let rows = 400_000u64;
        let p = profile(
            DeclaredKind::Number,
            (0..rows).map(|n| ExportCell::Number(n as f64)),
        );
        assert!(p.approximate);
        let distinct = p.distinct.unwrap() as f64;
        assert!(
            (distinct / rows as f64 - 1.0).abs() < 0.03,
            "distinct {distinct}"
        );
        let median = p.median.unwrap().as_f64().unwrap();
        assert!(
            (median / (rows as f64 / 2.0) - 1.0).abs() < 0.03,
            "median {median}"
        );
        let total: u64 = p.histogram.iter().map(|b| b.count).sum();
        assert!(total.abs_diff(rows) < 50);
        assert_eq!(p.max, Some(Value::from(399_999.0)));
    }
}
