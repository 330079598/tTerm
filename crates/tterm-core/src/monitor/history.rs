//! Compact, time-aligned history for individual CPUs. The aggregate timeline
//! owns the timestamps. Each call to record advances both timelines by one row.
use std::collections::{HashMap, VecDeque};
use std::time::{Duration, Instant};

// A percentage in tenths fits in ten bits, leaving six bits for the
// original sample position. Start another bucket on unusually fast bursts.
const MISSING: u16 = 1023;
const MAX_OFFSET: u64 = 63;
const BUDGET: usize = 4 * 1024 * 1024;
const RAW_SECONDS: u64 = 300;
const FINE_SECONDS: u64 = 900;

struct Row {
    at: Instant,
    index: u64,
    values: Box<[u16]>,
}

#[derive(Clone, Copy)]
struct Tick(u16);

impl Tick {
    fn offset(self) -> u16 {
        self.0 >> 10
    }
    fn value(self) -> u16 {
        self.0 & MISSING
    }
    fn shifted(self, delta: u16) -> Self {
        Self(((self.offset() + delta) << 10) | self.value())
    }
}

#[derive(Clone, Copy)]
struct Range {
    low: Tick,
    high: Tick,
}

struct Bucket {
    start: Instant,
    end: Instant,
    first: u64,
    last: u64,
    ranges: Box<[Range]>,
}

impl Bucket {
    fn from_row(row: Row) -> Self {
        let ranges = row
            .values
            .iter()
            .map(|&value| {
                let tick = Tick(value);
                Range {
                    low: tick,
                    high: tick,
                }
            })
            .collect();
        Self {
            start: row.at,
            end: row.at,
            first: row.index,
            last: row.index,
            ranges,
        }
    }

    fn bytes(&self) -> usize {
        size_of::<Self>() + size_of_val(self.ranges.as_ref())
    }

    fn can_merge(&self, other: &Self, seconds: u64) -> bool {
        self.last + 1 == other.first
            && other.end.saturating_duration_since(self.start) < Duration::from_secs(seconds)
            && other.last - self.first <= MAX_OFFSET
            && self.ranges.len() == other.ranges.len()
            && self
                .ranges
                .iter()
                .zip(&other.ranges)
                .all(|(a, b)| (a.low.value() == MISSING) == (b.low.value() == MISSING))
    }

    fn merge(&mut self, other: Self) {
        let delta = (other.first - self.first) as u16;
        for (a, b) in self.ranges.iter_mut().zip(&other.ranges) {
            if b.low.value() < a.low.value() {
                a.low = b.low.shifted(delta);
            }
            if b.high.value() >= a.high.value() {
                a.high = b.high.shifted(delta);
            }
        }
        self.end = other.end;
        self.last = other.last;
    }
}

fn aggregate(rows: &mut VecDeque<Bucket>, next: Bucket, seconds: u64) -> usize {
    if let Some(last) = rows.back_mut()
        && last.can_merge(&next, seconds)
    {
        last.merge(next);
        return 0;
    }
    let bytes = next.bytes();
    rows.push_back(next);
    bytes
}

/// A per-session ring with stable slots for hotplugged cores and a hard limit
/// on stored sample payloads, even if topology changes prevent aggregation.
#[derive(Default)]
pub struct CoreHistory {
    ids: Vec<String>,
    slots: HashMap<String, usize>,
    raw: VecDeque<Row>,
    fine: VecDeque<Bucket>,
    coarse: VecDeque<Bucket>,
    next: u64,
    bytes: usize,
}

impl CoreHistory {
    /// Returns the stable slot for a core seen in this session.
    pub fn slot(&self, id: &str) -> Option<usize> {
        self.slots.get(id).copied()
    }

    /// Returns the core name for an overlay slot.
    pub fn name(&self, slot: usize) -> Option<&str> {
        self.ids.get(slot).map(String::as_str)
    }

    /// Record even empty samples so a missing counter always breaks its path.
    pub fn record(&mut self, at: Instant, cores: &[(String, f64)], retained: usize) {
        let index = self.next;
        self.next += 1;
        if !cores.is_empty() {
            let mut row = vec![MISSING; self.ids.len()];
            for (i, (id, percent)) in cores.iter().enumerate() {
                let slot = if self.ids.get(i) == Some(id) {
                    i
                } else if let Some(slot) = self.slot(id) {
                    slot
                } else {
                    let slot = self.ids.len();
                    self.ids.push(id.clone());
                    self.slots.insert(id.clone(), slot);
                    row.push(MISSING);
                    slot
                };
                row[slot] = (percent.clamp(0., 100.) * 10.).round() as u16;
            }
            let values = row.into_boxed_slice();
            self.bytes += size_of::<Row>() + size_of_val(values.as_ref());
            self.raw.push_back(Row { at, index, values });
        }
        let oldest = self.next.saturating_sub(retained as u64);
        let age = |t| at.saturating_duration_since(t).as_secs();
        while self
            .raw
            .front()
            .is_some_and(|r| age(r.at) > RAW_SECONDS || r.index < oldest)
        {
            let Some(row) = self.pop_raw() else { break };
            if row.index >= oldest {
                self.bytes += aggregate(&mut self.fine, Bucket::from_row(row), 5);
            }
        }
        while self
            .fine
            .front()
            .is_some_and(|b| age(b.end) > FINE_SECONDS || b.last < oldest)
        {
            let Some(bucket) = self.fine.pop_front() else {
                break;
            };
            self.bytes -= bucket.bytes();
            if bucket.last >= oldest {
                self.bytes += aggregate(&mut self.coarse, bucket, 15);
            }
        }
        while self.coarse.front().is_some_and(|b| b.last < oldest) || self.bytes > BUDGET {
            if let Some(bucket) = self.coarse.pop_front().or_else(|| self.fine.pop_front()) {
                self.bytes -= bucket.bytes();
            } else if self.pop_raw().is_none() {
                break;
            }
        }
    }

    fn pop_raw(&mut self) -> Option<Row> {
        let row = self.raw.pop_front()?;
        self.bytes -= size_of::<Row>() + size_of_val(row.values.as_ref());
        Some(row)
    }

    /// Rank only the newest row. A CPU that just disappeared cannot displace a live one.
    pub fn busiest(&self, limit: usize) -> Vec<usize> {
        let Some(row) = self.raw.back().filter(|r| r.index + 1 == self.next) else {
            return Vec::new();
        };
        let mut ranked: Vec<_> = row
            .values
            .iter()
            .enumerate()
            .filter_map(|(i, &v)| (v != MISSING).then_some(i))
            .collect();
        let key = |&i: &usize| (std::cmp::Reverse(row.values[i]), i);
        if ranked.len() > limit {
            ranked.select_nth_unstable_by_key(limit, key);
            ranked.truncate(limit);
        }
        ranked.sort_unstable_by_key(key);
        ranked
    }

    /// Visits a visible suffix in time order. The callback receives the index
    /// within that suffix, the usage percentage and whether to start a new line.
    pub fn visit(&self, slot: usize, len: usize, mut emit: impl FnMut(usize, f64, bool)) {
        let first = self.next.saturating_sub(len as u64);
        let mut previous = None;
        for b in self
            .coarse
            .iter()
            .chain(&self.fine)
            .filter(|b| b.last >= first)
        {
            let Some(r) = b.ranges.get(slot).filter(|r| r.low.value() != MISSING) else {
                continue;
            };
            let mut ticks = [r.low, r.high];
            ticks.sort_unstable_by_key(|t| t.offset());
            let mut gap = previous != Some(b.first);
            for (i, tick) in ticks.into_iter().enumerate() {
                let idx = b.first + u64::from(tick.offset());
                if idx < first || (i == 1 && tick.offset() == ticks[0].offset()) {
                    continue;
                }
                emit((idx - first) as usize, f64::from(tick.value()) / 10., gap);
                gap = false;
            }
            if !gap {
                previous = Some(b.last + 1);
            }
        }
        let start = self.raw.partition_point(|r| r.index < first);
        for row in self.raw.range(start..) {
            let Some(&v) = row.values.get(slot).filter(|&&v| v != MISSING) else {
                continue;
            };
            emit(
                (row.index - first) as usize,
                f64::from(v) / 10.,
                previous != Some(row.index),
            );
            previous = Some(row.index + 1);
        }
    }
}

#[cfg(test)]
mod tests;
