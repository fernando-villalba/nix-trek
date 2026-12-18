//! Numbers for people: IEC sizes, thousands separators, plain ages.

/// `1536` -> `1.5 KiB`. Always IEC units. One decimal below 100, none above.
pub fn bytes(n: u64) -> String {
    const UNITS: [&str; 6] = ["B", "KiB", "MiB", "GiB", "TiB", "PiB"];
    let mut v = n as f64;
    let mut unit = 0;
    while v >= 1024.0 && unit < UNITS.len() - 1 {
        v /= 1024.0;
        unit += 1;
    }
    // Never four digits: 1015 MiB reads "0.99 GiB", so it isn't mistaken
    // for more than the "1.0 GiB" beside it. Rounded first, so 1023.96 MiB
    // reads "1.0 GiB", not "1024 MiB".
    if v.round() >= 1000.0 && unit < UNITS.len() - 1 {
        let up = v / 1024.0;
        return match up >= 0.995 {
            true => format!("1.0 {}", UNITS[unit + 1]),
            false => format!("{up:.2} {}", UNITS[unit + 1]),
        };
    }
    match () {
        _ if unit == 0 => format!("{n} B"),
        _ if v >= 99.95 => format!("{:.0} {}", v.round(), UNITS[unit]),
        _ => format!("{v:.1} {}", UNITS[unit]),
    }
}

/// A change in size: `+1.5 KiB`, `−1.5 KiB`, or `same size`.
pub fn delta(before: u64, after: u64) -> String {
    match after.cmp(&before) {
        std::cmp::Ordering::Greater => format!("+{}", bytes(after - before)),
        std::cmp::Ordering::Less => format!("−{}", bytes(before - after)),
        std::cmp::Ordering::Equal => "same size".into(),
    }
}

/// "1.2 MiB → 1.3 MiB (+84 KiB)"
pub fn resized(before: u64, after: u64) -> String {
    format!(
        "{} → {} ({})",
        bytes(before),
        bytes(after),
        delta(before, after)
    )
}

/// `3728` -> `3,728`.
pub fn count(n: u64) -> String {
    let s = n.to_string();
    let mut out = String::with_capacity(s.len() + s.len() / 3);
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

/// A plain age: `just now`, `5 minutes`, `1 month`, `2 years`. Never `1m`.
pub fn age(seconds: u64) -> String {
    let unit = |n: u64, one: &str| {
        if n == 1 {
            format!("1 {one}")
        } else {
            format!("{n} {one}s")
        }
    };
    match seconds {
        0..60 => "just now".into(),
        60..3600 => unit(seconds / 60, "minute"),
        3600..86_400 => unit(seconds / 3600, "hour"),
        86_400..2_592_000 => unit(seconds / 86_400, "day"),
        2_592_000..31_536_000 => unit(seconds / 2_592_000, "month"),
        _ => unit(seconds / 31_536_000, "year"),
    }
}

/// A name in `w` columns. What's in brackets at its end goes first: it's
/// said elsewhere too, and the rest is what tells it apart.
pub fn brief(name: &str, w: usize) -> String {
    if unicode_width::UnicodeWidthStr::width(name) <= w {
        return name.to_string();
    }
    match name.strip_suffix(')').and_then(|n| n.rsplit_once(" (")) {
        Some((n, _)) => ellipsize(n, w),
        None => ellipsize(name, w),
    }
}

/// `age`, as a moment: "just now", "2 days ago".
pub fn ago(seconds: u64) -> String {
    match age(seconds) {
        a if seconds < 60 => a,
        a => format!("{a} ago"),
    }
}

/// "1 path" / "3 paths".
pub fn plural(n: u64, one: &str, many: &str) -> String {
    if n == 1 {
        format!("1 {one}")
    } else {
        format!("{} {many}", count(n))
    }
}

/// Shortens `s` to `max` columns by cutting the middle: `python3-…-3.12.8`.
/// Numbers and names keep both ends, which carry the meaning.
pub fn ellipsize(s: &str, max: usize) -> String {
    use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};
    if s.width() <= max {
        return s.to_string();
    }
    if max == 0 {
        return String::new();
    }
    let keep = max - 1;
    let (head, tail) = (keep.div_ceil(2), keep / 2);
    let (start, end) = match s.bytes().all(|b| (b' '..=b'~').contains(&b)) {
        // Store names: a column a byte.
        true => (head, s.len() - tail),
        false => {
            // Measured as the whole is, not letter by letter: an emoji and
            // its presentation selector, or a tab, isn't the sum of its
            // letters. Never cut inside one: a mark stays with its letter,
            // a joined emoji whole.
            let cut = |i: usize| {
                let (before, after) = (s[..i].chars().next_back(), s[i..].chars().next());
                !before.is_some_and(|c| c == '\u{200D}')
                    && !after.is_some_and(|c| c.width() == Some(0))
            };
            // Each end is measured afresh at every letter, so only so many
            // are looked at: more letters than eight a column are marks
            // that show nothing (a name of thousands of zero-width spaces
            // would take seconds a line), and the cut is made within those.
            let looked_at = max.saturating_mul(8).saturating_add(64);
            let at = s.char_indices().map(|(i, _)| i).chain([s.len()]);
            let start = at
                .clone()
                .take(looked_at)
                .take_while(|&i| s[..i].width() <= head)
                .filter(|&i| cut(i))
                .last()
                .unwrap_or(0);
            let end = at
                .rev()
                .take(looked_at)
                .take_while(|&i| s[i..].width() <= tail)
                .filter(|&i| cut(i))
                .last()
                .unwrap_or(s.len());
            (start, end.max(start))
        }
    };
    // A wide letter that doesn't fit leaves a space.
    let mut out = format!("{}…{}", &s[..start], &s[end..]);
    out.push_str(&" ".repeat(max.saturating_sub(out.width())));
    out
}

/// Shortens prose to `max` columns at a word: "installed packages,
/// without…", not "installed packages,…thout dependencies". Where that
/// would leave less than half, a word is too long to lose (a store name):
/// cut in the middle, as `ellipsize` does. Spaces it starts with stay (they
/// set it apart from what's before it); a sentence's own stop goes before
/// the "…": "compile…", not "compile.…".
pub fn cut_words(s: &str, max: usize) -> String {
    use unicode_width::UnicodeWidthStr;
    if s.width() <= max {
        return s.to_string();
    }
    let body = s.trim_start_matches(' ');
    let lead = &s[..s.len() - body.len()];
    let room = match max.checked_sub(lead.width()) {
        Some(room) if !body.is_empty() => room,
        _ => return ellipsize(s, max),
    };
    let out = &body[..fits(body, room, ' ', false)];
    let out = out.trim_end_matches([',', ':', ';', '.', ' ', '·']);
    match !out.is_empty() && out.width() * 2 >= room {
        true => format!("{lead}{out}…"),
        false => format!("{lead}{}", ellipsize(body, room)),
    }
}

/// The start of a dotted name in `max` columns, cut after a dot:
/// "systemd-oomd.…", for an option's path with its last part beside it.
/// Where that would leave less than half, its middle goes, as `ellipsize`.
pub fn dotted_start(s: &str, max: usize) -> String {
    use unicode_width::UnicodeWidthStr;
    if s.width() <= max {
        return s.to_string();
    }
    let out = &s[..fits(s, max, '.', true)];
    match !out.is_empty() && out.width() * 2 >= max {
        true => format!("{out}…"),
        false => ellipsize(s, max),
    }
}

/// Where `s` ends after the last whole word (split at `sep`, which it keeps
/// or not) that leaves a column of `room` for a "…". Widths add up as it
/// goes: a long text costs no more than reading it once.
fn fits(s: &str, room: usize, sep: char, with_sep: bool) -> usize {
    use unicode_width::UnicodeWidthStr;
    let (mut start, mut used, mut end) = (0, 0, 0);
    for piece in s.split_inclusive(sep) {
        let word = match with_sep {
            true => piece,
            false => piece.strip_suffix(sep).unwrap_or(piece),
        };
        if used + word.width() >= room {
            break;
        }
        end = start + word.len();
        used += piece.width();
        start += piece.len();
    }
    end
}

/// A dotted name, an option's, in `max` columns. Its first parts go: the
/// end says which one it is, "…services.gnome-grid-refresh.description",
/// where cutting the middle would hide the service.
pub fn dotted(s: &str, max: usize) -> String {
    use unicode_width::UnicodeWidthStr;
    if s.width() <= max {
        return s.to_string();
    }
    // What follows each dot, the longest that fits: measured from the end,
    // a part at a time (a dot joins nothing to its neighbours), so a name
    // of thousands of parts is read once.
    let mut rest = None;
    let mut wide = 0;
    let mut from = s.len();
    for (i, _) in s.rmatch_indices('.') {
        wide += s[i + 1..from].width();
        if wide >= max {
            break;
        }
        rest = Some(&s[i + 1..]);
        // The dot, before the part to its left.
        wide += 1;
        from = i;
    }
    match rest {
        Some(rest) => format!("…{rest}"),
        None => ellipsize(s, max),
    }
}

/// "a, b and c"
/// "a points" or "a and b point": `and_list` with its verb agreeing.
pub fn and_list_verb(parts: &[String], one: &str, many: &str) -> String {
    let verb = if parts.len() == 1 { one } else { many };
    format!("{} {verb}", and_list(parts))
}

pub fn and_list(parts: &[String]) -> String {
    match parts {
        [] => String::new(),
        [one] => one.clone(),
        [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
    }
}

/// "a + b + 3 more": a list joined by `sep` in `max` columns, cut after a
/// whole item, never through one. When not even one item fits beside
/// what's left out, the first loses its middle ("pyth…12 + 3 more"); only
/// when that leaves it under 4 columns does the whole lose its middle.
pub fn cut_list(parts: &[String], sep: &str, max: usize) -> String {
    use unicode_width::UnicodeWidthStr;
    let all = parts.join(sep);
    if all.width() <= max {
        return all;
    }
    let more = |n: usize| format!("{sep}{n} more");
    // The most that fit, measured a part at a time: joining the first k
    // for every k is as slow as their number squared (a group can have
    // thousands of roots, each frame).
    let mut shown = 0;
    let mut wide = 0;
    for k in 1..parts.len() {
        wide += parts[k - 1].width() + if k > 1 { sep.width() } else { 0 };
        if wide > max {
            break;
        }
        if wide + more(parts.len() - k).width() <= max {
            shown = k;
        }
    }
    if shown > 0 {
        return parts[..shown].join(sep) + &more(parts.len() - shown);
    }
    let tail = more(parts.len().saturating_sub(1));
    match max.checked_sub(tail.width()) {
        Some(room) if room >= 4 && parts.len() > 1 => ellipsize(&parts[0], room) + &tail,
        _ => ellipsize(&all, max),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_list_is_cut_after_a_whole_item() {
        let parts: Vec<String> = ["root's profile 1–4", "your profile 2", "running programs"]
            .map(String::from)
            .into();
        let all = "root's profile 1–4 + your profile 2 + running programs";
        assert_eq!(cut_list(&parts, " + ", 60), all);
        assert_eq!(
            cut_list(&parts, " + ", 45),
            "root's profile 1–4 + your profile 2 + 1 more"
        );
        assert_eq!(cut_list(&parts, " + ", 30), "root's profile 1–4 + 2 more");
        // Not even one whole: the first loses its middle, the count stays.
        assert_eq!(cut_list(&parts, " + ", 20), "root'…e 1–4 + 2 more");
    }

    #[test]
    fn prose_is_cut_at_a_word() {
        use unicode_width::UnicodeWidthStr;
        let s = "installed packages, without dependencies";
        assert_eq!(cut_words(s, 60), s);
        assert_eq!(cut_words(s, 30), "installed packages, without…");
        assert_eq!(cut_words(s, 20), "installed packages…");
        // A long name would be lost: its ends stay instead.
        let n = "everything python3-3.12.8-with-many-packages needs";
        assert_eq!(cut_words(n, 30), ellipsize(n, 30));
        // A description, the review's: cut at its end, never its middle.
        let d = "combines the usability of The Silver Searcher with the raw speed of grep";
        assert_eq!(cut_words(d, 40), "combines the usability of The Silver…");
        // Never wider than asked, even with no room at all.
        for max in 0..4 {
            assert!(cut_words(s, max).width() <= max, "{max}");
        }
        // The spaces that set it apart stay; a sentence's stop goes.
        let note = "  what it would download and compile. Then more";
        assert_eq!(cut_words(note, 20), "  what it would…");
        assert_eq!(cut_words(note, 42), "  what it would download and compile…");
        for max in 0..8 {
            assert!(cut_words(note, max).width() <= max, "{max}");
            assert!(cut_words("   ", max).width() <= max, "{max}");
        }
        // A version or an option's path, one word: its middle goes.
        assert_eq!(
            cut_words("services.nginx.virtualHosts.", 12),
            "servic…osts."
        );
        assert_eq!(cut_words("51.1.0", 10), "51.1.0");
        for max in 0..12 {
            for s in ["networking.hostName", "项目/很长的名字", "a b c d e"] {
                assert!(cut_words(s, max).width() <= max, "{s} in {max}");
            }
        }
    }

    #[test]
    fn an_options_path_is_cut_after_a_dot() {
        use unicode_width::UnicodeWidthStr;
        let p = "systemd-oomd.serviceConfig.";
        assert_eq!(dotted_start(p, 40), p);
        assert_eq!(dotted_start(p, 20), "systemd-oomd.…");
        // Less than half left: its middle goes instead.
        assert_eq!(dotted_start(p, 8), ellipsize(p, 8));
        for max in 0..30 {
            assert!(dotted_start(p, max).width() <= max, "{max}");
        }
    }

    #[test]
    fn options_keep_their_end() {
        let o = "systemd.user.services.gnome-grid-refresh.description";
        assert_eq!(dotted(o, 60), o);
        assert_eq!(dotted(o, 42), "…services.gnome-grid-refresh.description");
        assert_eq!(dotted(o, 32), "…gnome-grid-refresh.description");
        // When even the last part doesn't fit, both its ends stay.
        assert_eq!(dotted(o, 10), ellipsize(o, 10));
    }

    #[test]
    fn wide_letters_are_cut_by_columns() {
        use unicode_width::UnicodeWidthStr;
        for name in [
            "日本語の設定ファイル名前",
            "a日b本c語d",
            "ü".repeat(30).as_str(),
            "x",
            // Wider, or narrower, than their letters add up to.
            "☺\u{FE0F}".repeat(8).as_str(),
            "👨\u{200D}👩\u{200D}👧-family-photos",
            "e\u{301}".repeat(20).as_str(),
            "a\tb\tcdefghijklmnop",
        ] {
            for max in 0..16 {
                let e = ellipsize(name, max);
                assert!(e.width() <= max, "{name} {max}: {e}");
                if name.width() > max && max > 1 {
                    assert!(e.width() == max && e.contains('…'), "{name} {max}: {e:?}");
                }
                // Nothing is cut in two: no mark or joiner left on its own.
                assert!(!e.contains("…\u{FE0F}") && !e.contains("…\u{301}"), "{e:?}");
                assert!(!e.contains("\u{200D}…"), "{e:?}");
                for cut in [cut_words(name, max), brief(name, max), dotted(name, max)] {
                    assert!(cut.width() <= max, "{name} {max}: {cut:?}");
                }
            }
        }
        assert_eq!(ellipsize("python3-3.12.8", 9), "pyth…12.8");
    }

    #[test]
    fn sizes() {
        assert_eq!(bytes(0), "0 B");
        assert_eq!(bytes(999), "999 B");
        assert_eq!(bytes(1023), "1.0 KiB");
        assert_eq!(bytes(1015 * 1024 * 1024), "0.99 GiB");
        assert_eq!(bytes(1000 * 1024 * 1024), "0.98 GiB");
        assert_eq!(bytes(999 * 1024 * 1024), "999 MiB");
        assert_eq!(bytes(1536), "1.5 KiB");
        assert_eq!(bytes(488 * 1024 * 1024), "488 MiB");
        assert_eq!(bytes(44_775_096_320), "41.7 GiB");
        assert_eq!(bytes(1024 * 1024 * 1024 - 1000), "1.0 GiB");
        assert_eq!(bytes(99_990 * 1024), "97.6 MiB");
    }

    #[test]
    fn counts_and_ages() {
        assert_eq!(count(0), "0");
        assert_eq!(count(999), "999");
        assert_eq!(count(3728), "3,728");
        assert_eq!(count(1_234_567), "1,234,567");
        assert_eq!(age(30), "just now");
        assert_eq!(age(60), "1 minute");
        assert_eq!(age(2_592_000), "1 month");
        assert_eq!(age(3 * 31_536_000), "3 years");
        assert_eq!(plural(1, "path", "paths"), "1 path");
        assert_eq!(plural(1200, "path", "paths"), "1,200 paths");
    }

    #[test]
    fn ellipsis_keeps_both_ends() {
        assert_eq!(ellipsize("python3-3.12.8", 20), "python3-3.12.8");
        assert_eq!(ellipsize("abcdefghij", 5), "ab…ij");
        assert_eq!(ellipsize("abcdefghij", 6), "abc…ij");
        assert_eq!(ellipsize("abc", 1), "…");
    }

    #[test]
    fn and_list_verb_agrees_with_how_many() {
        let v = |n: &[&str]| n.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(and_list_verb(&v(&["a"]), "points", "point"), "a points");
        assert_eq!(
            and_list_verb(&v(&["a", "b", "c"]), "points", "point"),
            "a, b and c point"
        );
    }

    /// Names of thousands of marks that show nothing, of parts or of
    /// roots are cut to their room in no more time than their length
    /// takes (measured afresh a letter or a part at a time, each would
    /// take seconds).
    #[test]
    fn long_names_are_cut_at_once() {
        let names = [
            "\u{200b}".repeat(40_000) + "abc",
            "abc".to_string() + &"\u{200b}".repeat(40_000),
            "a.".repeat(40_000),
            "a\u{301}".repeat(40_000),
        ];
        for s in &names {
            crate::fuzz::within(2, "a long name", || {
                let parts: Vec<String> = s.split('.').map(String::from).collect();
                (ellipsize(s, 20), dotted(s, 20), cut_list(&parts, " + ", 20))
            });
        }
        assert_eq!(dotted("a.bb.ccc", 7), "…bb.ccc");
        let roots: Vec<String> = (0..40_000).map(|i| format!("root {i}")).collect();
        let cut = crate::fuzz::within(2, "many roots", || cut_list(&roots, " + ", 30));
        assert_eq!(cut, "root 0 + root 1 + 39998 more");
    }

    /// Whatever the text, what's cut to a room fits in it.
    #[test]
    fn fuzzed_text_is_cut_to_fit() {
        use unicode_width::UnicodeWidthStr;
        let mut rng = crate::fuzz::Rng::new(81);
        let pieces = [
            "a", "bb", ".", " ", "世", "\u{301}", "\u{200b}", "\u{200d}", "😀", "\u{fe0f}", "x.y",
        ];
        for _ in 0..50_000 {
            let t = rng.text(&pieces, 16);
            let max = rng.below(30);
            for (what, cut) in [
                ("ellipsize", ellipsize(&t, max)),
                ("dotted", dotted(&t, max)),
                ("dotted_start", dotted_start(&t, max)),
                ("cut_words", cut_words(&t, max)),
                ("brief", brief(&t, max)),
            ] {
                assert!(cut.width() <= max.max(1), "{what}({t:?}, {max}) = {cut:?}");
            }
            let parts: Vec<String> = t.split('.').map(String::from).collect();
            let _ = cut_list(&parts, " + ", max);
            let _ = (
                bytes(rng.u64()),
                count(rng.u64()),
                age(rng.u64()),
                delta(rng.u64(), rng.u64()),
            );
        }
    }
}
