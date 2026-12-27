//! Times in a search: `@yesterday`, `@2026-12`, `@mon..wed`.

use chrono::{DateTime, Datelike, Days, Local, Months, NaiveDate, NaiveTime, TimeDelta, Weekday};
use yankit_proto::ListParams;

/// From (included) until (not included).
type Range = (Option<DateTime<Local>>, Option<DateTime<Local>>);

/// The start of a day. Where clocks change at midnight, that is a little later.
fn start(day: NaiveDate) -> Option<DateTime<Local>> {
    let midnight = day.and_time(NaiveTime::MIN);
    (0..4).find_map(|h| (midnight + TimeDelta::hours(h)).and_local_timezone(Local).earliest())
}

fn days(from: NaiveDate, until: Option<NaiveDate>) -> Option<Range> {
    Some((Some(start(from)?), match until {
        Some(d) => Some(start(d)?),
        None => None,
    }))
}

fn parse_one(s: &str, now: DateTime<Local>) -> Option<Range> {
    let today = now.date_naive();
    let ago = |n: u64| today.checked_sub_days(Days::new(n));
    match s {
        "today" => return days(today, None),
        "yesterday" => return days(ago(1)?, Some(today)),
        "week" => return days(ago(6)?, None),
        "month" => return days(ago(29)?, None),
        _ => {}
    }
    // The last such day, maybe today.
    if s.len() >= 3
        && s.is_ascii()
        && let Ok(day) = s.parse::<Weekday>()
    {
        let day = ago(today.weekday().days_since(day).into())?;
        return days(day, day.succ_opt());
    }
    let digits = s.bytes().take_while(u8::is_ascii_digit).count();
    let (number, unit) = s.split_at(digits);
    match unit {
        "h" => return Some((Some(now.checked_sub_signed(TimeDelta::try_hours(number.parse().ok()?)?)?), None)),
        "d" => return days(ago(number.parse::<u64>().ok()?.saturating_sub(1))?, None),
        "w" => return days(ago((number.parse::<u64>().ok()?.checked_mul(7)?).saturating_sub(1))?, None),
        _ => {}
    }
    // 2026, 2026-12 or 2026-12-25
    let parts: Vec<&str> = s.split('-').collect();
    let sized = parts.iter().zip([4, 2, 2]).all(|(p, n)| p.len() == n && p.bytes().all(|b| b.is_ascii_digit()));
    if !sized || parts.len() > 3 {
        return None;
    }
    let n = |i: usize| parts.get(i).map_or(Some(1), |p| p.parse::<u32>().ok());
    let from = NaiveDate::from_ymd_opt(n(0)? as i32, n(1)?, n(2)?)?;
    let until = match parts.len() {
        1 => from.checked_add_months(Months::new(12)),
        2 => from.checked_add_months(Months::new(1)),
        _ => from.succ_opt(),
    }?;
    days(from, Some(until))
}

/// `today`, `3d`, `2026-12-24`, `2026-12-20..2026-12-24`, `mon..`, `..2025`.
pub fn parse(s: &str, now: DateTime<Local>) -> Option<Range> {
    let s = s.trim().to_lowercase();
    let Some((a, b)) = s.split_once("..") else { return parse_one(&s, now) };
    if a.is_empty() && b.is_empty() {
        return None;
    }
    let side = |s: &str| if s.is_empty() { Some((None, None)) } else { parse_one(s, now) };
    Some((side(a)?.0, side(b)?.1))
}

/// Take the times out of a search and turn them into `from` and `until`.
/// `Err` if `when` is not a time. An unknown `@word` is searched as text.
pub fn resolve(p: &mut ListParams, now: DateTime<Local>) -> Result<(), String> {
    let mut ranges = Vec::new();
    if let Some(when) = p.when.take().filter(|w| !w.trim().is_empty()) {
        ranges.push(parse(&when, now).ok_or_else(|| {
            format!("{when:?} is not a time; use today, yesterday, week, month, mon, 3d, 2026-12-24 or a range such as 2026-12-20..2026-12-24")
        })?);
    }
    if let Some(q) = p.query.as_mut().filter(|q| !p.regex && q.contains('@')) {
        let words: Vec<&str> = q
            .split_whitespace()
            .filter(|w| match w.strip_prefix('@').and_then(|w| parse(w, now)) {
                Some(r) => {
                    ranges.push(r);
                    false
                }
                None => true,
            })
            .collect();
        *q = words.join(" ");
    }
    for (from, until) in ranges {
        // Several must all hold.
        p.from = p.from.max(from.map(|t| t.timestamp_millis()));
        p.until = [p.until, until.map(|t| t.timestamp_millis())].into_iter().flatten().min();
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    /// Friday
    fn now() -> DateTime<Local> {
        Local.with_ymd_and_hms(2026, 12, 25, 14, 30, 0).unwrap()
    }

    fn show(s: &str) -> Option<String> {
        let (a, b) = parse(s, now())?;
        let f = |t: Option<DateTime<Local>>| t.map_or(String::new(), |t| t.format("%m-%d %H").to_string());
        Some(format!("{} > {}", f(a), f(b)))
    }

    #[test]
    fn times() {
        for (s, want) in [
            ("today", "12-25 00 > "),
            ("Yesterday", "12-24 00 > 12-25 00"),
            ("week", "12-19 00 > "),
            ("fri", "12-25 00 > 12-26 00"),
            ("saturday", "12-19 00 > 12-20 00"),
            ("3h", "12-25 11 > "),
            ("1d", "12-25 00 > "),
            ("2w", "12-12 00 > "),
            ("2026-12-24", "12-24 00 > 12-25 00"),
            ("2026-02", "02-01 00 > 03-01 00"),
            ("2026", "01-01 00 > 01-01 00"),
            ("2026-12-20..2026-12-22", "12-20 00 > 12-23 00"),
            ("mon..wed", "12-21 00 > 12-24 00"),
            ("..yesterday", " > 12-25 00"),
            ("yesterday..", "12-24 00 > "),
        ] {
            assert_eq!(show(s).as_deref(), Some(want), "{s}");
        }
        for s in ["", "..", "john", "gmail.com", "2026-13", "2026-1-1", "26", "d", "fr", "99999999999999999999d", "9999999999h", "2026-12-24-1", "a..b", "monkey", "é.."] {
            assert_eq!(show(s), None, "{s}");
        }
    }

    #[test]
    fn in_a_search() {
        let search = |q: &str, when: Option<&str>, regex| {
            let mut p = ListParams { query: Some(q.into()), when: when.map(Into::into), regex, ..Default::default() };
            resolve(&mut p, now()).map(|()| (p.query.unwrap(), p.from.is_some(), p.until.is_some()))
        };
        assert_eq!(search("@yesterday mail  @john", None, false).unwrap(), ("mail @john".into(), true, true));
        assert_eq!(search("today me@today", None, false).unwrap(), ("today me@today".into(), false, false));
        assert_eq!(search("@today", None, true).unwrap(), ("@today".into(), false, false));
        assert_eq!(search("x", Some("today"), true).unwrap(), ("x".into(), true, false));
        assert!(search("x", Some("soon"), false).is_err());
        let mut p = ListParams { query: Some("@week @..yesterday".into()), ..Default::default() };
        resolve(&mut p, now()).unwrap();
        assert_eq!(p.until.unwrap() - p.from.unwrap(), 6 * 86_400_000);
    }
}
