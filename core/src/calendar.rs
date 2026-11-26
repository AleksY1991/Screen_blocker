//! Scheduled calls read from an iCalendar (.ics) feed.
//!
//! Only what the scheduler needs: when the next call starts and ends.
//! All-day, cancelled and "free" events are dropped. Unless `all_events` is
//! set, an event counts as a call only when it has a meeting link or attendees.

use chrono::TimeZone;
use rrule::{RRuleSet, Tz};

#[derive(Clone, Debug, PartialEq)]
pub struct Call {
    /// Unix seconds.
    pub start: u64,
    pub end: u64,
    pub title: String,
}

const MEETING_HOSTS: &[&str] = &[
    "meet.google.com",
    "zoom.us",
    "teams.microsoft.com",
    "teams.live.com",
    "webex.com",
    "whereby.com",
    "meet.jit.si",
    "gotomeeting.com",
    "chime.aws",
    "slack.com/huddle",
];

const DEFAULT_LENGTH: u64 = 30 * 60;
const DAY: i64 = 86_400;

#[derive(Default)]
struct Raw<'a> {
    start: Option<(&'a str, &'a str)>,
    end: Option<(&'a str, &'a str)>,
    duration: Option<&'a str>,
    rrule: Option<&'a str>,
    exdates: Vec<(&'a str, &'a str)>,
    recurrence_id: Option<(&'a str, &'a str)>,
    uid: &'a str,
    summary: &'a str,
    cancelled: bool,
    transparent: bool,
    attendees: u32,
    link: bool,
}

/// Long lines are folded: a line that starts with a space or tab continues
/// the previous one.
fn unfold(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for line in text.split('\n') {
        let line = line.strip_suffix('\r').unwrap_or(line);
        match line.strip_prefix(' ').or_else(|| line.strip_prefix('\t')) {
            Some(rest) => out.push_str(rest),
            None => {
                if !out.is_empty() {
                    out.push('\n');
                }
                out.push_str(line);
            }
        }
    }
    out
}

/// "NAME;PARAMS:VALUE" -> (NAME, ";PARAMS", VALUE). A colon inside a quoted
/// parameter does not end the head.
fn split_prop(line: &str) -> Option<(String, &str, &str)> {
    let mut quoted = false;
    let mut colon = None;
    for (i, c) in line.char_indices() {
        match c {
            '"' => quoted = !quoted,
            ':' if !quoted => {
                colon = Some(i);
                break;
            }
            _ => {}
        }
    }
    let colon = colon?;
    let (head, value) = (&line[..colon], &line[colon + 1..]);
    let (name, params) = match head.find(';') {
        Some(i) => (&head[..i], &head[i..]),
        None => (head, ""),
    };
    Some((name.to_ascii_uppercase(), params, value))
}

fn param<'a>(params: &'a str, key: &str) -> Option<&'a str> {
    params.split(';').find_map(|part| {
        let (k, v) = part.split_once('=')?;
        k.eq_ignore_ascii_case(key).then(|| v.trim_matches('"'))
    })
}

fn has_meeting_link(value: &str) -> bool {
    let lower = value.to_ascii_lowercase();
    MEETING_HOSTS.iter().any(|host| lower.contains(host))
}

fn unescape(value: &str) -> String {
    value.replace("\\n", " ").replace("\\N", " ").replace("\\,", ",").replace("\\;", ";").replace("\\\\", "\\")
}

fn parse(text: &str) -> Vec<Raw<'_>> {
    let mut events = Vec::new();
    let mut current: Option<Raw> = None;
    let mut nested = 0u32;
    for line in text.lines() {
        let Some((name, params, value)) = split_prop(line) else { continue };
        match (name.as_str(), current.as_mut()) {
            ("BEGIN", None) if value.eq_ignore_ascii_case("VEVENT") => current = Some(Raw::default()),
            ("BEGIN", Some(_)) => nested += 1, // an alarm inside the event
            ("END", Some(_)) if nested > 0 => nested -= 1,
            ("END", Some(_)) => events.extend(current.take()),
            (_, Some(_)) if nested > 0 => {}
            (name, Some(e)) => match name {
                "DTSTART" => e.start = Some((params, value)),
                "DTEND" => e.end = Some((params, value)),
                "DURATION" => e.duration = Some(value),
                "RRULE" => e.rrule = Some(value),
                "EXDATE" => e.exdates.push((params, value)),
                "RECURRENCE-ID" => e.recurrence_id = Some((params, value)),
                "UID" => e.uid = value,
                "SUMMARY" => e.summary = value,
                "STATUS" => e.cancelled = value.eq_ignore_ascii_case("CANCELLED"),
                "TRANSP" => e.transparent = value.eq_ignore_ascii_case("TRANSPARENT"),
                "ATTENDEE" => e.attendees += 1,
                "X-GOOGLE-CONFERENCE" | "X-MICROSOFT-SKYPETEAMSMEETINGURL" | "X-MICROSOFT-ONLINEMEETINGCONFLINK" => {
                    e.link = true
                }
                "LOCATION" | "DESCRIPTION" | "URL" => e.link |= has_meeting_link(value),
                _ => {}
            },
            _ => {}
        }
    }
    events
}

fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400;
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

fn number(value: &str, range: std::ops::Range<usize>) -> Option<i64> {
    value.get(range)?.parse().ok()
}

/// "YYYYMMDD..." read as a UTC day, in unix seconds.
fn naive_date(value: &str) -> Option<i64> {
    Some(days_from_civil(number(value, 0..4)?, number(value, 4..6)?, number(value, 6..8)?) * DAY)
}

/// "YYYYMMDDTHHMMSS" read as if it were UTC, in unix seconds.
fn naive(value: &str) -> Option<i64> {
    if value.as_bytes().get(8) != Some(&b'T') {
        return None;
    }
    let clock = number(value, 9..11)? * 3600 + number(value, 11..13)? * 60 + number(value, 13..15)?;
    Some(naive_date(value)? + clock)
}

fn is_date_only(params: &str, value: &str) -> bool {
    param(params, "VALUE").is_some_and(|v| v.eq_ignore_ascii_case("DATE")) || !value.contains('T')
}

/// The UTC instant of a date-time property. `offset` (seconds east of UTC)
/// stands in when the value is floating or names a zone the tz database
/// does not know, as Outlook's Windows zone names do.
fn instant(params: &str, value: &str, offset: i32) -> Option<u64> {
    let n = naive(value)?;
    if value.ends_with('Z') {
        return u64::try_from(n).ok();
    }
    if let Some(tz) = param(params, "TZID") {
        let rule = format!("DTSTART;TZID={tz}:{}\nRRULE:FREQ=DAILY;COUNT=1", &value[..15]);
        if let Ok(set) = rule.parse::<RRuleSet>() {
            if let Some(date) = set.all(1).dates.first() {
                return u64::try_from(date.timestamp()).ok();
            }
        }
    }
    u64::try_from(n - offset as i64).ok()
}

/// "PT1H30M", "P1D", "P2W" in seconds.
fn duration_secs(value: &str) -> Option<u64> {
    let mut total = 0u64;
    let mut digits = String::new();
    let mut in_time = false;
    for c in value.chars() {
        match c {
            'P' | '+' => {}
            'T' => in_time = true,
            '0'..='9' => digits.push(c),
            unit => {
                let n: u64 = digits.parse().ok()?;
                digits.clear();
                total += n * match (unit, in_time) {
                    ('W', _) => 7 * 86_400,
                    ('D', _) => 86_400,
                    ('H', true) => 3600,
                    ('M', true) => 60,
                    ('S', true) => 1,
                    _ => return None,
                };
            }
        }
    }
    (total > 0).then_some(total)
}

fn length(raw: &Raw, offset: i32) -> u64 {
    let Some((sp, sv)) = raw.start else { return DEFAULT_LENGTH };
    if let Some((ep, ev)) = raw.end {
        // Same zone on both ends: the wall-clock difference is the length.
        let same_zone = param(sp, "TZID") == param(ep, "TZID") && sv.ends_with('Z') == ev.ends_with('Z');
        let diff = if same_zone {
            naive(ev).zip(naive(sv)).map(|(e, s)| e - s)
        } else {
            instant(ep, ev, offset).zip(instant(sp, sv, offset)).map(|(e, s)| e as i64 - s as i64)
        };
        if let Some(d) = diff.filter(|d| *d > 0) {
            return d as u64;
        }
    }
    raw.duration.and_then(duration_secs).unwrap_or(DEFAULT_LENGTH)
}

/// Starts of a repeating event that fall inside `from..=to`.
fn expand(raw: &Raw, from: u64, to: u64, offset: i32) -> Vec<u64> {
    let (Some((sp, sv)), Some(rule)) = (raw.start, raw.rrule) else { return Vec::new() };
    // A series that ended long ago needs no expansion.
    if let Some(i) = rule.to_ascii_uppercase().find("UNTIL=") {
        if naive_date(&rule[i + 6..]).is_some_and(|until| until + 2 * DAY < from as i64) {
            return Vec::new();
        }
    }
    let exdates = |zoned: bool| -> String {
        raw.exdates
            .iter()
            .map(|(p, v)| match param(p, "TZID").filter(|_| zoned) {
                Some(tz) => format!("\nEXDATE;TZID={tz}:{v}"),
                None => format!("\nEXDATE:{v}"),
            })
            .collect()
    };
    let zoned = match param(sp, "TZID") {
        Some(tz) if !sv.ends_with('Z') => format!("DTSTART;TZID={tz}:{sv}\nRRULE:{rule}{}", exdates(true)),
        _ => format!("DTSTART:{sv}\nRRULE:{rule}{}", exdates(false)),
    };
    let set = zoned.parse::<RRuleSet>().ok().or_else(|| {
        // Unknown zone name: repeat in UTC from the converted start instead.
        let start = instant(sp, sv, offset)?;
        let utc = Tz::UTC.timestamp_opt(start as i64, 0).single()?;
        format!("DTSTART:{}\nRRULE:{rule}", utc.format("%Y%m%dT%H%M%SZ")).parse::<RRuleSet>().ok()
    });
    let Some(set) = set else { return Vec::new() };
    let window = Tz::UTC.timestamp_opt(from as i64, 0).single().zip(Tz::UTC.timestamp_opt(to as i64, 0).single());
    let Some((after, before)) = window else { return Vec::new() };
    set.after(after)
        .before(before)
        .all(64)
        .dates
        .iter()
        .filter_map(|date| u64::try_from(date.timestamp()).ok())
        .collect()
}

/// Calls that overlap `from..to` (unix seconds), earliest first.
pub fn calls(ics: &str, from: u64, to: u64, all_events: bool, offset: i32) -> Vec<Call> {
    let text = unfold(ics);
    let raws = parse(&text);

    // A changed or cancelled occurrence of a series replaces the generated one.
    let replaced: Vec<(&str, u64)> = raws
        .iter()
        .filter_map(|r| r.recurrence_id.and_then(|(p, v)| instant(p, v, offset)).map(|t| (r.uid, t)))
        .collect();

    let mut out = Vec::new();
    for raw in &raws {
        let Some((sp, sv)) = raw.start else { continue };
        if is_date_only(sp, sv) || raw.cancelled || raw.transparent {
            continue;
        }
        if !(all_events || raw.link || raw.attendees > 0) {
            continue;
        }
        let len = length(raw, offset);
        let starts = if raw.rrule.is_some() && raw.recurrence_id.is_none() {
            let mut starts = expand(raw, from.saturating_sub(len), to, offset);
            starts.retain(|s| !replaced.contains(&(raw.uid, *s)));
            starts
        } else {
            // Cheap check first: skip events days away from the window.
            let near = naive(sv).is_some_and(|n| n + 2 * DAY > from as i64 && n - 2 * DAY < to as i64);
            if near { instant(sp, sv, offset).into_iter().collect() } else { Vec::new() }
        };
        for start in starts {
            let end = start + len;
            if end > from && start < to {
                out.push(Call { start, end, title: unescape(raw.summary) });
            }
        }
    }
    out.sort_by_key(|c| (c.start, c.end));
    out.dedup();
    out
}

/// The call that is running at `now`, or else the next one.
pub fn next_call(calls: &[Call], now: u64) -> Option<&Call> {
    calls.iter().find(|c| c.end > now)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn utc(y: i64, m: i64, d: i64, h: i64, min: i64) -> u64 {
        (days_from_civil(y, m, d) * DAY + h * 3600 + min * 60) as u64
    }

    fn feed(events: &str) -> String {
        format!("BEGIN:VCALENDAR\r\nVERSION:2.0\r\n{}END:VCALENDAR\r\n", events.replace('\n', "\r\n"))
    }

    /// Everything on 12 November 2026 plus a day either side.
    fn window() -> (u64, u64) {
        (utc(2026, 11, 11, 0, 0), utc(2026, 11, 14, 0, 0))
    }

    fn list(events: &str) -> Vec<Call> {
        let (from, to) = window();
        calls(&feed(events), from, to, false, 0)
    }

    const MEET: &str = "X-GOOGLE-CONFERENCE:https://meet.google.com/abc-defg-hij\n";

    #[test]
    fn a_utc_event_with_a_meeting_link_is_a_call() {
        let found = list(&format!(
            "BEGIN:VEVENT\nUID:a\nDTSTART:20261112T140000Z\nDTEND:20261112T143000Z\nSUMMARY:Stand-up\\, team\n{MEET}END:VEVENT\n"
        ));
        assert_eq!(
            found,
            vec![Call { start: utc(2026, 11, 12, 14, 0), end: utc(2026, 11, 12, 14, 30), title: String::from("Stand-up, team") }]
        );
    }

    #[test]
    fn a_zoned_event_is_converted_with_the_tz_database() {
        // Berlin is UTC+1 in November.
        let found = list(
            "BEGIN:VEVENT\nUID:b\nDTSTART;TZID=Europe/Berlin:20261112T150000\nDTEND;TZID=Europe/Berlin:20261112T160000\nATTENDEE;CN=\"Doe: Jo\":mailto:jo@example.com\nEND:VEVENT\n",
        );
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].start, utc(2026, 11, 12, 14, 0));
        assert_eq!(found[0].end, utc(2026, 11, 12, 15, 0));
    }

    #[test]
    fn a_weekly_series_follows_daylight_saving() {
        // Starts in October (UTC+2); the 12 November occurrence is at UTC+1.
        let found = list(&format!(
            "BEGIN:VEVENT\nUID:c\nDTSTART;TZID=Europe/Berlin:20261001T100000\nDTEND;TZID=Europe/Berlin:20261001T104500\nRRULE:FREQ=WEEKLY;BYDAY=TH\n{MEET}END:VEVENT\n"
        ));
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].start, utc(2026, 11, 12, 9, 0));
        assert_eq!(found[0].end, utc(2026, 11, 12, 9, 45));
    }

    #[test]
    fn an_excluded_date_drops_that_occurrence() {
        let found = list(&format!(
            "BEGIN:VEVENT\nUID:d\nDTSTART;TZID=Europe/Berlin:20261001T100000\nDTEND;TZID=Europe/Berlin:20261001T104500\nRRULE:FREQ=WEEKLY;BYDAY=TH\nEXDATE;TZID=Europe/Berlin:20261112T100000\n{MEET}END:VEVENT\n"
        ));
        assert!(found.is_empty(), "{found:?}");
    }

    #[test]
    fn a_moved_occurrence_replaces_the_generated_one() {
        let found = list(&format!(
            "BEGIN:VEVENT\nUID:e\nDTSTART;TZID=Europe/Berlin:20261001T100000\nDTEND;TZID=Europe/Berlin:20261001T104500\nRRULE:FREQ=WEEKLY;BYDAY=TH\n{MEET}END:VEVENT\n\
             BEGIN:VEVENT\nUID:e\nRECURRENCE-ID;TZID=Europe/Berlin:20261112T100000\nDTSTART;TZID=Europe/Berlin:20261112T130000\nDTEND;TZID=Europe/Berlin:20261112T134500\n{MEET}END:VEVENT\n"
        ));
        assert_eq!(found.len(), 1, "{found:?}");
        assert_eq!(found[0].start, utc(2026, 11, 12, 12, 0));
    }

    #[test]
    fn all_day_cancelled_and_free_events_are_ignored() {
        let found = list(&format!(
            "BEGIN:VEVENT\nUID:f\nDTSTART;VALUE=DATE:20261112\nDTEND;VALUE=DATE:20261113\n{MEET}END:VEVENT\n\
             BEGIN:VEVENT\nUID:g\nDTSTART:20261112T100000Z\nDTEND:20261112T110000Z\nSTATUS:CANCELLED\n{MEET}END:VEVENT\n\
             BEGIN:VEVENT\nUID:h\nDTSTART:20261112T120000Z\nDTEND:20261112T130000Z\nTRANSP:TRANSPARENT\n{MEET}END:VEVENT\n"
        ));
        assert!(found.is_empty(), "{found:?}");
    }

    #[test]
    fn an_event_with_no_link_and_no_attendees_is_not_a_call() {
        let event = "BEGIN:VEVENT\nUID:i\nDTSTART:20261112T100000Z\nDTEND:20261112T120000Z\nSUMMARY:Focus time\nEND:VEVENT\n";
        assert!(list(event).is_empty());
        let (from, to) = window();
        assert_eq!(calls(&feed(event), from, to, true, 0).len(), 1);
    }

    #[test]
    fn a_link_split_across_folded_lines_is_found() {
        let found = list(
            "BEGIN:VEVENT\nUID:j\nDTSTART:20261112T100000Z\nDTEND:20261112T103000Z\nDESCRIPTION:Join here: https://us02web.zo\n om.us/j/123456789\nBEGIN:VALARM\nACTION:DISPLAY\nTRIGGER:-PT10M\nEND:VALARM\nEND:VEVENT\n",
        );
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].end - found[0].start, 1800);
    }

    #[test]
    fn floating_times_and_unknown_zones_use_the_local_offset() {
        let (from, to) = window();
        // Local zone two hours east of UTC.
        let text = feed(&format!(
            "BEGIN:VEVENT\nUID:k\nDTSTART:20261112T160000\nDURATION:PT1H30M\n{MEET}END:VEVENT\n\
             BEGIN:VEVENT\nUID:l\nDTSTART;TZID=FLE Standard Time:20261112T180000\nDTEND;TZID=FLE Standard Time:20261112T183000\n{MEET}END:VEVENT\n"
        ));
        let found = calls(&text, from, to, false, 7200);
        assert_eq!(found.len(), 2, "{found:?}");
        assert_eq!((found[0].start, found[0].end), (utc(2026, 11, 12, 14, 0), utc(2026, 11, 12, 15, 30)));
        assert_eq!(found[1].start, utc(2026, 11, 12, 16, 0));
    }

    #[test]
    fn events_outside_the_window_are_left_out_and_a_running_one_is_kept() {
        let (from, to) = (utc(2026, 11, 12, 10, 15), utc(2026, 11, 12, 20, 0));
        let text = feed(&format!(
            "BEGIN:VEVENT\nUID:m\nDTSTART:20261112T100000Z\nDTEND:20261112T103000Z\n{MEET}END:VEVENT\n\
             BEGIN:VEVENT\nUID:n\nDTSTART:20261112T080000Z\nDTEND:20261112T090000Z\n{MEET}END:VEVENT\n\
             BEGIN:VEVENT\nUID:o\nDTSTART:20270112T100000Z\nDTEND:20270112T103000Z\n{MEET}END:VEVENT\n"
        ));
        let found = calls(&text, from, to, false, 0);
        assert_eq!(found.len(), 1, "{found:?}");
        assert_eq!(found[0].start, utc(2026, 11, 12, 10, 0));
    }

    #[test]
    fn next_call_is_the_running_one_or_else_the_next() {
        let list = vec![
            Call { start: 100, end: 200, title: String::new() },
            Call { start: 300, end: 400, title: String::new() },
        ];
        assert_eq!(next_call(&list, 150).map(|c| c.start), Some(100));
        assert_eq!(next_call(&list, 200).map(|c| c.start), Some(300));
        assert_eq!(next_call(&list, 400), None);
    }

    #[test]
    fn durations_parse() {
        assert_eq!(duration_secs("PT1H30M"), Some(5400));
        assert_eq!(duration_secs("P1D"), Some(86_400));
        assert_eq!(duration_secs("PT45S"), Some(45));
        assert_eq!(duration_secs("garbage"), None);
    }

    #[test]
    fn garbage_in_gives_no_calls_and_no_panic() {
        let (from, to) = window();
        assert!(calls("", from, to, true, 0).is_empty());
        assert!(calls("<html>404 not found</html>", from, to, true, 0).is_empty());
        assert!(calls("BEGIN:VEVENT\nDTSTART:nonsense\nRRULE:FREQ=NEVER\nEND:VEVENT", from, to, true, 0).is_empty());
    }
}
