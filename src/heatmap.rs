//! The contribution heatmap (GitHub style): one square per day, colored by how
//! many commits that day. Used by `pil heatmap`; pilhub draws the same thing in the browser.

use crate::repo::{civil_from_days, now, Commit};
use std::collections::BTreeMap;

pub const MONTHS: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];

/// day number (days since 1970-01-01, UTC) -> commits that day.
/// `author` = only count commits by that name (case-insensitive).
pub fn count_by_day(commits: &[Commit], author: Option<&str>) -> BTreeMap<i64, u32> {
    let mut map = BTreeMap::new();
    for c in commits {
        if let Some(a) = author {
            if !c.author.as_deref().unwrap_or("unknown").eq_ignore_ascii_case(a) {
                continue;
            }
        }
        *map.entry((c.timestamp / 86_400) as i64).or_insert(0) += 1;
    }
    map
}

pub fn today() -> i64 {
    (now() / 86_400) as i64
}

/// 0 = Sunday ... 6 = Saturday (1970-01-01 was a Thursday).
pub fn weekday(day: i64) -> i64 {
    (day + 4).rem_euclid(7)
}

/// Color level 0..=4 for a day, relative to the busiest day.
pub fn level(count: u32, max: u32) -> u8 {
    if count == 0 || max == 0 {
        0
    } else {
        ((count as u64 * 4).div_ceil(max as u64)).clamp(1, 4) as u8
    }
}

/// First day (a Sunday) of the grid that ends with the week containing `today`.
pub fn grid_start(today: i64, weeks: usize) -> i64 {
    today - weekday(today) - (weeks as i64 - 1) * 7
}

/// (longest streak, current streak) of consecutive days with at least one commit.
/// A streak that ended yesterday still counts as current (today may not be over yet).
pub fn streaks(counts: &BTreeMap<i64, u32>, today: i64) -> (u32, u32) {
    let (mut longest, mut run, mut prev) = (0u32, 0u32, i64::MIN);
    for (&d, &c) in counts.iter().filter(|(_, c)| **c > 0) {
        let _ = c;
        run = if d == prev + 1 { run + 1 } else { 1 };
        longest = longest.max(run);
        prev = d;
    }
    let mut day = if counts.get(&today).copied().unwrap_or(0) > 0 { today } else { today - 1 };
    let mut current = 0;
    while counts.get(&day).copied().unwrap_or(0) > 0 {
        current += 1;
        day -= 1;
    }
    (longest, current)
}

const COLORS: [(u8, u8, u8); 5] = [(45, 51, 59), (14, 68, 41), (0, 109, 50), (38, 166, 65), (57, 211, 83)];
const PLAIN: [char; 5] = ['.', ':', '+', '*', '#'];

fn cell(level: u8, color: bool) -> String {
    if color {
        let (r, g, b) = COLORS[level as usize];
        format!("\x1b[38;2;{r};{g};{b}m■\x1b[0m ")
    } else {
        format!("{} ", PLAIN[level as usize])
    }
}

/// Render the last `weeks` weeks as text (`color` = ANSI truecolor squares, otherwise ASCII).
pub fn render(counts: &BTreeMap<i64, u32>, today: i64, weeks: usize, color: bool, title: &str) -> String {
    let start = grid_start(today, weeks);
    let window = counts.range(start..=today);
    let total: u32 = window.clone().map(|(_, c)| *c).sum();
    let max = window.map(|(_, c)| *c).max().unwrap_or(0);
    let span = if weeks >= 52 { "in the last year".to_string() } else { format!("in the last {weeks} weeks") };
    let mut out = format!("{total} contribution{} {span}{title}\n\n", if total == 1 { "" } else { "s" });

    // month labels: put a name above the first column of each month
    let mut labels = vec![' '; weeks * 2 + 2];
    let (mut prev_month, mut next_free) = (0, 0);
    for c in 0..weeks {
        let (_, m, _) = civil_from_days(start + c as i64 * 7);
        if m != prev_month {
            prev_month = m;
            let pos = c * 2;
            if pos >= next_free && pos + 3 <= labels.len() {
                for (k, ch) in MONTHS[m as usize - 1].chars().enumerate() {
                    labels[pos + k] = ch;
                }
                next_free = pos + 4;
            }
        }
    }
    out.push_str("     ");
    out.push_str(labels.iter().collect::<String>().trim_end());
    out.push('\n');

    for r in 0..7i64 {
        out.push_str(match r {
            1 => "Mon  ",
            3 => "Wed  ",
            5 => "Fri  ",
            _ => "     ",
        });
        for c in 0..weeks as i64 {
            let day = start + c * 7 + r;
            if day > today {
                out.push_str("  ");
            } else {
                out.push_str(&cell(level(counts.get(&day).copied().unwrap_or(0), max), color));
            }
        }
        out.push('\n');
    }
    out.push_str("\n     Less ");
    for l in 0..5 {
        out.push_str(&cell(l, color));
    }
    out.push_str("More\n");
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn streak_counting() {
        let counts: BTreeMap<i64, u32> = [(10, 1), (11, 2), (12, 1), (20, 1), (21, 1)].into_iter().collect();
        assert_eq!(streaks(&counts, 21), (3, 2));
        assert_eq!(streaks(&counts, 22), (3, 2)); // yesterday still counts
        assert_eq!(streaks(&counts, 30), (3, 0));
    }

    #[test]
    fn levels_and_weekdays() {
        assert_eq!(weekday(0), 4); // Thursday 1970-01-01
        assert_eq!(level(0, 10), 0);
        assert_eq!(level(1, 10), 1);
        assert_eq!(level(10, 10), 4);
        assert_eq!(level(1, 1), 4);
        assert_eq!(weekday(grid_start(20_000, 10)), 0); // grids start on a Sunday
    }
}
