//! Turning values into display text.

use chrono::{DateTime, Local, NaiveDate, TimeZone};

fn local(ts: i64) -> DateTime<Local> {
    Local
        .timestamp_opt(ts, 0)
        .single()
        .unwrap_or_else(|| DateTime::<chrono::Utc>::UNIX_EPOCH.into())
}

pub fn time(ts: i64) -> String {
    local(ts).format("%H:%M").to_string()
}

pub fn date(ts: i64) -> NaiveDate {
    local(ts).date_naive()
}

pub fn day(d: NaiveDate, today: NaiveDate) -> String {
    match (today - d).num_days() {
        0 => "Today".into(),
        1 => "Yesterday".into(),
        2..=6 => d.format("%A").to_string(),
        _ => d.format("%-d %B %Y").to_string(),
    }
}

/// Time for today, otherwise the day: what a chat list needs.
pub fn short(ts: i64, today: NaiveDate) -> String {
    let d = date(ts);
    match (today - d).num_days() {
        0 => time(ts),
        1 => "Yesterday".into(),
        2..=6 => d.format("%a").to_string(),
        _ => d.format("%d/%m/%y").to_string(),
    }
}

pub fn size(bytes: u64) -> String {
    match bytes {
        0..=999 => format!("{bytes} B"),
        1_000..=999_999 => format!("{} KB", bytes / 1_000),
        _ => format!("{:.1} MB", bytes as f64 / 1e6),
    }
}

pub fn initials(name: &str) -> String {
    let mut letters = name
        .split_whitespace()
        .filter_map(|w| w.chars().find(|c| c.is_alphanumeric()));
    match (letters.next(), letters.next()) {
        (Some(a), Some(b)) => a.to_uppercase().chain(b.to_uppercase()).collect(),
        (Some(a), None) => a.to_uppercase().collect(),
        _ => "#".into(),
    }
}

/// Split text into plain parts and web links.
pub fn links(text: &str) -> Vec<(&str, bool)> {
    let mut out = Vec::new();
    let mut rest = text;
    loop {
        let start = [rest.find("https://"), rest.find("http://")]
            .into_iter()
            .flatten()
            .min();
        let Some(start) = start else { break };
        let tail = &rest[start..];
        let end = tail.find(char::is_whitespace).unwrap_or(tail.len());
        let mut url = tail[..end].trim_end_matches(['.', ',', ';', ':', '!', '?', '"', '\'', '>']);
        if !url.contains('(') {
            url = url.trim_end_matches(')');
        }
        if start > 0 {
            out.push((&rest[..start], false));
        }
        out.push((url, true));
        rest = &tail[url.len()..];
    }
    if !rest.is_empty() || out.is_empty() {
        out.push((rest, false));
    }
    out
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Look {
    pub bold: bool,
    pub italic: bool,
    pub strike: bool,
    pub code: bool,
}

/// WhatsApp's own markup: *bold*, _italic_, ~struck~, `code` and ```code```.
pub fn markup(s: &str) -> Vec<(&str, Look)> {
    let mut out = Vec::new();
    walk(s, Look::default(), &mut out);
    out
}

/// The same text without the marks, for one-line previews.
pub fn plain(s: &str) -> String {
    markup(s).into_iter().map(|p| p.0).collect()
}

fn walk<'a>(s: &'a str, look: Look, out: &mut Vec<(&'a str, Look)>) {
    let (mut start, mut i) = (0, 0);
    let mut before = None;
    while let Some(c) = s[i..].chars().next() {
        let rest = &s[i..];
        // Addresses are full of these characters and mean none of them.
        if rest.starts_with("https://") || rest.starts_with("http://") {
            i += rest.find(char::is_whitespace).unwrap_or(rest.len());
            before = None;
            continue;
        }
        let mark = match c {
            '`' if rest.starts_with("```") => "```",
            '`' => "`",
            '*' => "*",
            '_' => "_",
            '~' => "~",
            _ => "",
        };
        let opens = !mark.is_empty() && !before.is_some_and(char::is_alphanumeric);
        if opens && let Some(end) = closing(s, i + mark.len(), mark) {
            if start < i {
                out.push((&s[start..i], look));
            }
            let inner = &s[i + mark.len()..end];
            let mut l = look;
            match mark {
                "*" => l.bold = true,
                "_" => l.italic = true,
                "~" => l.strike = true,
                _ => l.code = true,
            }
            if l.code {
                out.push((inner, l));
            } else {
                walk(inner, l, out);
            }
            i = end + mark.len();
            start = i;
            before = Some(' ');
            continue;
        }
        before = Some(c);
        i += c.len_utf8();
    }
    if start < s.len() {
        out.push((&s[start..], look));
    }
}

/// Where the text opened by `mark` just before `from` ends.
fn closing(s: &str, from: usize, mark: &str) -> Option<usize> {
    let body = &s[from..];
    if mark == "```" {
        return body.find(mark).filter(|n| *n > 0).map(|n| from + n);
    }
    let first = body.chars().next()?;
    if first.is_whitespace() || body.starts_with(mark) {
        return None;
    }
    let line = &body[..body.find('\n').unwrap_or(body.len())];
    line.match_indices(mark)
        .find(|(n, _)| {
            let before = line[..*n].chars().next_back();
            let after = line[n + mark.len()..].chars().next();
            before.is_some_and(|c| !c.is_whitespace()) && !after.is_some_and(char::is_alphanumeric)
        })
        .map(|(n, _)| from + n)
}

/// Whether a message is just one to three emoji, which are shown large.
pub fn only_emoji(s: &str) -> bool {
    let s = s.trim();
    if s.is_empty() || !emoji_runs(s).iter().all(|r| r.1) {
        return false;
    }
    let (mut n, mut joined) = (0, false);
    for c in s.chars() {
        match c as u32 {
            0x200D => joined = true,
            0xFE0F | 0x1F3FB..=0x1F3FF | 0xE0020..=0xE007F => {}
            _ => {
                n += usize::from(!joined);
                joined = false;
            }
        }
    }
    n <= 3
}

/// Minutes and seconds.
pub fn clock(seconds: f32) -> String {
    let s = seconds.max(0.0) as u32;
    format!("{}:{:02}", s / 60, s % 60)
}

/// A moment typed by the user: "18:30", "31.12. 18:30" or "2027-01-31 18:30".
/// Always in the future; without a date it is the next time the clock says so.
pub fn moment(input: &str, now: DateTime<Local>) -> Option<i64> {
    use chrono::{Datelike, NaiveTime};
    let input = input.trim();
    let (day, time) = match input.rsplit_once(' ') {
        Some((d, t)) => (d.trim(), t),
        None => ("", input),
    };
    let time = NaiveTime::parse_from_str(time, "%H:%M").ok()?;
    let at = |d: NaiveDate| {
        let t = Local.from_local_datetime(&d.and_time(time)).earliest()?;
        (t > now).then(|| t.timestamp())
    };
    let today = now.date_naive();
    if day.is_empty() {
        return at(today).or_else(|| at(today.succ_opt()?));
    }
    if let Ok(d) = NaiveDate::parse_from_str(day, "%Y-%m-%d") {
        return at(d);
    }
    let mut parts = day.trim_end_matches('.').split('.');
    let (d, m) = (parts.next()?.parse().ok()?, parts.next()?.parse().ok()?);
    match parts.next() {
        Some(y) => at(NaiveDate::from_ymd_opt(y.parse().ok()?, m, d)?),
        None => at(NaiveDate::from_ymd_opt(today.year(), m, d)?)
            .or_else(|| at(NaiveDate::from_ymd_opt(today.year() + 1, m, d)?)),
    }
}

/// Offers for "send later".
pub fn later(now: DateTime<Local>) -> Vec<(&'static str, i64)> {
    use chrono::{Datelike, Days, Duration};
    let today = now.date_naive();
    let on = |d: NaiveDate, h| {
        let t = d.and_hms_opt(h, 0, 0)?;
        Some(Local.from_local_datetime(&t).earliest()?.timestamp())
    };
    let monday = today + Days::new(7 - u64::from(today.weekday().num_days_from_monday()));
    [
        ("In one hour", Some((now + Duration::hours(1)).timestamp())),
        ("Tonight at 20:00", on(today, 20)),
        ("Tomorrow at 08:00", on(today + Days::new(1), 8)),
        ("Monday at 08:00", on(monday, 8)),
    ]
    .into_iter()
    .filter_map(|(name, t)| Some((name, t.filter(|t| *t > now.timestamp())?)))
    .collect()
}

/// Split text into runs that need the emoji font and runs that do not.
pub fn emoji_runs(s: &str) -> Vec<(&str, bool)> {
    let mut out: Vec<(&str, bool)> = Vec::new();
    let (mut start, mut current) = (0, None);
    let mut chars = s.char_indices().peekable();
    while let Some((i, c)) = chars.next() {
        let emoji = match c as u32 {
            0x1F000..=0x1FAFF | 0xE0020..=0xE007F => true,
            // These stay with whatever they modify.
            0x200D | 0xFE0F => current == Some(true),
            // Older symbols are pictures only when followed by a selector.
            _ => {
                matches!(chars.peek(), Some((_, '\u{FE0F}'))) && !c.is_ascii()
                    || matches!(
                        c,
                        '✅' | '❌' | '❓' | '❗' | '⭐' | '✨' | '⚡' | '☕' | '⏰' | '⏳'
                    )
            }
        };
        if current.is_some_and(|was| was != emoji) {
            out.push((&s[start..i], !emoji));
            start = i;
        }
        current = Some(emoji);
    }
    if let Some(e) = current {
        out.push((&s[start..], e));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn links_are_split_without_trailing_punctuation() {
        assert_eq!(
            links("see https://a.b/c, ok"),
            [("see ", false), ("https://a.b/c", true), (", ok", false)]
        );
        assert_eq!(links("(http://x.y)")[1], ("http://x.y", true));
        assert_eq!(links("https://x/a_(b)"), [("https://x/a_(b)", true)]);
        assert_eq!(links("plain"), [("plain", false)]);
        assert_eq!(links("https://"), [("https://", true)]);
        let text = "é https://a.b ü http://c.d!";
        let joined: String = links(text).iter().map(|p| p.0).collect();
        assert_eq!(joined, text);
    }

    #[test]
    fn emoji_are_separated_and_sequences_stay_whole() {
        assert_eq!(
            emoji_runs("hi 👋🏽!"),
            [("hi ", false), ("👋🏽", true), ("!", false)]
        );
        assert_eq!(emoji_runs("❤️"), [("❤️", true)]);
        assert_eq!(emoji_runs("👨‍👩‍👧"), [("👨‍👩‍👧", true)]);
        assert_eq!(emoji_runs("1 ✓"), [("1 ✓", false)]);
        assert!(emoji_runs("").is_empty());
    }

    #[test]
    fn days_are_relative() {
        let d = |n| NaiveDate::from_ymd_opt(2026, 3, n).unwrap();
        assert_eq!(day(d(10), d(10)), "Today");
        assert_eq!(day(d(9), d(10)), "Yesterday");
        assert_eq!(day(d(6), d(10)), "Friday");
        assert_eq!(day(d(1), d(10)), "1 March 2026");
    }

    #[test]
    fn initials_and_sizes() {
        assert_eq!(initials("ana maria lopes"), "AM");
        assert_eq!(initials("🎉"), "#");
        assert_eq!(size(1_500_000), "1.5 MB");
        assert_eq!(size(12_300), "12 KB");
    }

    #[test]
    fn markup_like_whatsapp() {
        let show = |s| -> String {
            markup(s)
                .into_iter()
                .map(|(t, l)| match (l.bold, l.italic, l.strike, l.code) {
                    (true, true, ..) => format!("<bi {t}>"),
                    (true, ..) => format!("<b {t}>"),
                    (_, true, ..) => format!("<i {t}>"),
                    (_, _, true, _) => format!("<s {t}>"),
                    (.., true) => format!("<c {t}>"),
                    _ => t.to_owned(),
                })
                .collect()
        };
        assert_eq!(show("a *b* _c_ ~d~ `e*f*`"), "a <b b> <i c> <s d> <c e*f*>");
        assert_eq!(show("*bold _both_*"), "<b bold ><bi both>");
        assert_eq!(show("```x\n*y*```"), "<c x\n*y*>");
        for same in [
            "2*3*4",
            "* a *",
            "snake_case_name",
            "*open",
            "**",
            "",
            "https://a.b/_c_ d",
        ] {
            assert_eq!(show(same), same);
        }
        assert_eq!(plain("Ana: *hi* ünï_"), "Ana: hi ünï_");
    }

    #[test]
    fn large_emoji() {
        for yes in ["👍", " ❤️ ", "👨‍👩‍👧👍🏽🎉"] {
            assert!(only_emoji(yes), "{yes}");
        }
        for no in ["", "ok 👍", "🎉🎉🎉🎉", "7"] {
            assert!(!only_emoji(no), "{no}");
        }
    }

    #[test]
    fn typed_moments() {
        let now = Local.with_ymd_and_hms(2026, 12, 29, 17, 0, 0).unwrap();
        let on = |y, mo, d, h, mi| {
            Some(
                Local
                    .with_ymd_and_hms(y, mo, d, h, mi, 0)
                    .unwrap()
                    .timestamp(),
            )
        };
        assert_eq!(moment("18:30", now), on(2026, 12, 29, 18, 30));
        assert_eq!(moment("9:05", now), on(2026, 12, 30, 9, 5));
        assert_eq!(moment("31.12. 23:59", now), on(2026, 12, 31, 23, 59));
        assert_eq!(moment("1.1. 8:00", now), on(2027, 1, 1, 8, 0));
        assert_eq!(moment("2027-02-03 07:00", now), on(2027, 2, 3, 7, 0));
        for bad in ["", "25:00", "2020-01-01 10:00", "soon", "32.1. 10:00"] {
            assert_eq!(moment(bad, now), None, "{bad}");
        }
        assert_eq!(later(now).len(), 4);
        let night = Local.with_ymd_and_hms(2026, 12, 29, 22, 0, 0).unwrap();
        assert_eq!(later(night).len(), 3);
    }
}
