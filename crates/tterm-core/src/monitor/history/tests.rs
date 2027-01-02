use super::*;

#[test]
fn short_window_stores_raw_tenths_and_expired_rows_are_removed() {
    let mut h = CoreHistory::default();
    let now = Instant::now();
    h.record(now, &[], 1);
    h.record(
        now + Duration::from_secs(1),
        &[("cpu0".into(), 80.), ("cpu1".into(), 20.)],
        2,
    );
    assert_eq!(h.ids, ["cpu0", "cpu1"]);
    assert_eq!(h.raw.len(), 1);
    assert_eq!(&*h.raw[0].values, &[800, 200]);
    h.record(now + Duration::from_secs(3605), &[], 1);
    assert_eq!(h.bytes, 0);
}

#[test]
fn one_hour_keeps_peak_times_and_breaks_without_storing_every_row() {
    let now = Instant::now();
    let mut h = CoreHistory::default();
    for i in 0..=3600 {
        let value = match i {
            217 | 2812 => 99.,
            218 | 2813 => 0.,
            _ => 25.,
        };
        let row = [("cpu0".into(), value), ("cpu1".into(), 100.)];
        let len = if i == 300 {
            0
        } else if i == 350 || i == 3600 {
            1
        } else {
            2
        };
        h.record(now + Duration::from_secs(i), &row[..len], i as usize + 1);
    }
    assert_eq!(h.raw.len(), 301);
    // Gaps shift the bucket boundaries. Keep the entire bucket containing
    // second 2700 until its final sample is older than fifteen minutes.
    assert_eq!(
        h.fine.front().map(|b| (b.first, b.last)),
        Some((2696, 2700))
    );
    assert_eq!(h.fine.back().map(|b| (b.first, b.last)), Some((3296, 3299)));
    assert_eq!(h.fine.len(), 121);
    assert!(h.fine.iter().all(|b| b.last - b.first < 5));
    assert!(h.coarse.iter().all(|b| b.last - b.first < 15));
    assert_eq!(h.coarse.back().map(|b| b.last), Some(2695));
    assert_eq!(h.busiest(6), [0]);
    let mut points = Vec::new();
    h.visit(0, 3601, |i, v, gap| points.push((i, v, gap)));
    assert!(points.windows(2).all(|p| p[0].0 < p[1].0));
    for (i, v) in [(217, 99.), (218, 0.), (2812, 99.), (2813, 0.)] {
        assert!(points.iter().any(|&(j, x, _)| (j, x) == (i, v)));
    }
    assert!(points.iter().find(|p| p.0 > 300).unwrap().2);
    assert!(!points.iter().find(|p| p.0 > 350).unwrap().2);
    let mut breaks = Vec::new();
    h.visit(1, 3601, |i, _, gap| {
        if gap {
            breaks.push(i)
        }
    });
    assert_eq!(breaks, [0, 301, 351]);
    let mut last = Vec::new();
    h.visit(0, 300, |i, _, _| last.push(i));
    assert_eq!(last, (0..300).collect::<Vec<_>>());
}

#[test]
fn topology_changes_cannot_exceed_the_payload_budget() {
    let mut h = CoreHistory::default();
    let now = Instant::now();
    let cores = (0..1024)
        .map(|i| (format!("cpu{i}"), i as f64 % 100.))
        .collect::<Vec<_>>();
    for i in 0..1600 {
        h.record(
            now + Duration::from_secs(i),
            &cores[..1024 - i as usize % 2],
            i as usize + 1,
        );
        assert!(h.bytes <= BUDGET);
    }
    assert_eq!(h.raw.len(), 301);
    assert_eq!(h.busiest(6).len(), 6);
}

#[test]
fn an_hour_on_256_cores_stays_below_half_a_mebibyte_and_keeps_spikes() {
    let mut h = CoreHistory::default();
    let now = Instant::now();
    let mut cores = (0..256)
        .map(|i| (format!("cpu{i}"), 10.))
        .collect::<Vec<_>>();
    for i in 0..=3600 {
        cores[255].1 = if i == 917 { 100. } else { 10. };
        h.record(now + Duration::from_secs(i), &cores, i as usize + 1);
    }
    assert!(h.bytes < 512 * 1024);
    let mut peak = None;
    h.visit(255, 3601, |i, v, _| {
        if v == 100. {
            peak = Some(i)
        }
    });
    assert_eq!(peak, Some(917));
}

#[test]
fn intense_bursts_split_before_the_packed_sample_index_overflows() {
    let mut h = CoreHistory::default();
    let now = Instant::now();
    for i in 0..=140 {
        h.record(
            now + Duration::from_millis(i),
            &[("cpu0".into(), if i == 131 { 99. } else { 1. })],
            i as usize + 1,
        );
    }
    h.record(now + Duration::from_secs(1000), &[], 142);
    let mut peak = None;
    h.visit(0, 142, |i, v, _| {
        if v == 99. {
            peak = Some(i)
        }
    });
    assert_eq!(peak, Some(131));
}
