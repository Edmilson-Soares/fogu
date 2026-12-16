//! `fogu:time`: the clocks, the zone of the system, and dates as text.

use crate::buffer::Buffer;
use crate::per_thread;
use crate::runtime::text::{bytes, Str};
use std::sync::OnceLock;
use std::time::{Instant, SystemTime, UNIX_EPOCH};

#[no_mangle]
pub extern "C" fn fogu_time_now() -> i64 {
    match SystemTime::now().duration_since(UNIX_EPOCH) {
        Ok(t) => t.as_millis() as i64,
        Err(before) => -(before.duration().as_millis() as i64),
    }
}

#[no_mangle]
pub unsafe extern "C" fn fogu_time_monotonic() -> f64 {
    static START: OnceLock<Instant> = OnceLock::new();
    START.get_or_init(Instant::now).elapsed().as_secs_f64()
}

/// Days since 1970-01-01 in the Gregorian calendar (the algorithm of Howard Hinnant).
fn days_of(y: i64, m: i64, d: i64) -> i64 {
    let y = y - i64::from(m <= 2);
    let era = y.div_euclid(400);
    let of_era = y - era * 400;
    let of_year = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d - 1;
    era * 146097 + of_era * 365 + of_era / 4 - of_era / 100 + of_year - 719468
}

struct Parts {
    year: i64,
    month: i64,
    day: i64,
    hour: i64,
    minute: i64,
    second: i64,
    millis: i64,
    /// 0 is Sunday.
    weekday: i64,
    day_of_year: i64,
}

fn parts_of(ms: i64, offset: i64) -> Parts {
    let seconds = ms.div_euclid(1000) + offset * 60;
    let (days, rest) = (seconds.div_euclid(86400), seconds.rem_euclid(86400));
    let z = days + 719468;
    let era = z.div_euclid(146097);
    let of_era = z - era * 146097;
    let y = (of_era - of_era / 1460 + of_era / 36524 - of_era / 146096) / 365;
    let of_year = of_era - (365 * y + y / 4 - y / 100);
    let m = (5 * of_year + 2) / 153;
    let month = if m < 10 { m + 3 } else { m - 9 };
    let year = y + era * 400 + i64::from(month <= 2);
    Parts {
        year,
        month,
        day: of_year - (153 * m + 2) / 5 + 1,
        hour: rest / 3600,
        minute: rest / 60 % 60,
        second: rest % 60,
        millis: ms.rem_euclid(1000),
        weekday: (days + 4).rem_euclid(7),
        day_of_year: days - days_of(year, 1, 1) + 1,
    }
}

/// 0 year, 1 month, 2 day, 3 hour, 4 minute, 5 second, 6 millis, 7 weekday, 8 day of the year
#[no_mangle]
pub extern "C" fn fogu_time_part(ms: i64, offset: i64, which: i64) -> i64 {
    let p = parts_of(ms, offset);
    [p.year, p.month, p.day, p.hour, p.minute, p.second, p.millis, p.weekday, p.day_of_year][which as usize]
}

#[no_mangle]
pub extern "C" fn fogu_time_days(y: i64, m: i64, d: i64) -> i64 {
    days_of(y, m, d)
}

/// Minutes east of UTC in the zone of the system, at that instant.
#[no_mangle]
pub extern "C" fn fogu_time_local_offset(ms: i64) -> i64 {
    let t = ms.div_euclid(1000);
    #[allow(deprecated)] // the type changes in the 32-bit systems, which are not targets
    let seconds = t as libc::time_t;
    let mut l: libc::tm = unsafe { std::mem::zeroed() };
    #[cfg(windows)]
    let found = unsafe { libc::localtime_s(&mut l, &seconds) == 0 };
    #[cfg(not(windows))]
    let found = unsafe {
        extern "C" {
            fn tzset();
        }
        tzset();
        !libc::localtime_r(&seconds, &mut l).is_null()
    };
    if !found {
        return 0;
    }
    let n = i64::from;
    let there = days_of(n(l.tm_year) + 1900, n(l.tm_mon) + 1, n(l.tm_mday)) * 86400 + n(l.tm_hour) * 3600 + n(l.tm_min) * 60 + n(l.tm_sec);
    (there - t) / 60
}

const MONTHS: [&str; 12] =
    ["January", "February", "March", "April", "May", "June", "July", "August", "September", "October", "November", "December"];
const WEEKDAYS: [&str; 7] = ["Sunday", "Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday"];

/// ISO 8601, the year and the week: it belongs to the year of its Thursday.
fn iso_week(p: &Parts) -> (i64, i64) {
    let thursday = days_of(p.year, p.month, p.day) - (p.weekday + 6).rem_euclid(7) + 3;
    let t = parts_of(thursday * 86_400_000, 0);
    (t.year, (t.day_of_year - 1) / 7 + 1)
}
#[no_mangle]
pub extern "C" fn fogu_time_week(ms: i64, offset: i64) -> i64 {
    iso_week(&parts_of(ms, offset)).1
}

// ---- to text ----

fn number(out: &mut Buffer, v: i64, width: usize) {
    out.add(format!("{v:0w$}", w = width + usize::from(v < 0)));
}

fn zone_text(out: &mut Buffer, offset: i64, colon: bool) {
    out.add(if offset < 0 { "-" } else { "+" });
    number(out, offset.abs() / 60, 2);
    if colon {
        out.add(":");
    }
    number(out, offset.abs() % 60, 2);
}

pub(crate) fn format(out: &mut Buffer, ms: i64, offset: i64, f: &[u8]) {
    let p = parts_of(ms, offset);
    let mut i = 0;
    while i < f.len() {
        let code = f.get(i + 1).copied();
        let (b'%', Some(code)) = (f[i], code) else {
            out.add([f[i]]);
            i += 1;
            continue;
        };
        let after = f.get(i + 2);
        i += 2;
        match code {
            b'Y' => number(out, p.year, 4),
            b'y' => number(out, p.year.rem_euclid(100), 2),
            b'm' => number(out, p.month, 2),
            b'd' => number(out, p.day, 2),
            b'e' => out.add(format!("{:2}", p.day)),
            b'H' => number(out, p.hour, 2),
            b'I' => number(out, (p.hour + 11) % 12 + 1, 2),
            b'M' => number(out, p.minute, 2),
            b'S' => number(out, p.second, 2),
            b'3' if after == Some(&b'f') => {
                number(out, p.millis, 3);
                i += 1;
            }
            b'p' => out.add(if p.hour < 12 { "AM" } else { "PM" }),
            b'A' => out.add(WEEKDAYS[p.weekday as usize]),
            b'a' => out.add(&WEEKDAYS[p.weekday as usize][..3]),
            b'B' => out.add(MONTHS[p.month as usize - 1]),
            b'b' => out.add(&MONTHS[p.month as usize - 1][..3]),
            b'j' => number(out, p.day_of_year, 3),
            b'V' => number(out, iso_week(&p).1, 2),
            b'G' => number(out, iso_week(&p).0, 4),
            b'u' => number(out, (p.weekday + 6) % 7 + 1, 1),
            b'w' => number(out, p.weekday, 1),
            b'z' => zone_text(out, offset, false),
            b':' if after == Some(&b'z') => {
                zone_text(out, offset, true);
                i += 1;
            }
            b'Z' if offset == 0 => out.add("UTC"),
            b'Z' => zone_text(out, offset, true),
            b's' => number(out, ms.div_euclid(1000), 1),
            b'F' => format(out, ms, offset, b"%Y-%m-%d"),
            b'T' => format(out, ms, offset, b"%H:%M:%S"),
            b'%' => out.add("%"),
            other => out.add([b'%', other]), // not a code: it stays
        }
    }
}

#[no_mangle]
pub unsafe extern "C" fn fogu_time_format(ms: i64, offset: i64, f: Str) -> Str {
    per_thread! { static TEXT: Buffer = Buffer::new(); }
    let text = TEXT.get();
    text.0.clear();
    format(text, ms, offset, bytes(f));
    text.pointer()
}

// ---- from text ----

// The instant, and the zone in minutes.
per_thread! { static PARSED: (i64, i64) = (0, 0); }
#[no_mangle]
pub unsafe extern "C" fn fogu_time_parsed_ms() -> i64 {
    PARSED.get().0
}
#[no_mangle]
pub unsafe extern "C" fn fogu_time_parsed_offset() -> i64 {
    PARSED.get().1
}

/// What is left to read.
struct Input<'a>(&'a [u8]);

impl Input<'_> {
    fn peek(&self) -> u8 {
        self.0.first().copied().unwrap_or(0)
    }

    fn take(&mut self, c: u8) -> Option<()> {
        self.0 = self.0.strip_prefix(&[c])?;
        Some(())
    }

    fn up_to(&mut self, n: usize) -> Option<i64> {
        let count = self.0.iter().take(n).take_while(|c| c.is_ascii_digit()).count();
        let (digits, rest) = self.0.split_at(count);
        self.0 = rest;
        std::str::from_utf8(digits).ok()?.parse().ok()
    }

    fn exactly(&mut self, n: usize) -> Option<i64> {
        let before = self.0.len();
        self.up_to(n).filter(|_| before - self.0.len() == n)
    }

    fn word(&mut self, word: &str) -> Option<()> {
        self.0.get(..word.len()).filter(|s| s.eq_ignore_ascii_case(word.as_bytes()))?;
        self.0 = &self.0[word.len()..];
        Some(())
    }

    fn name(&mut self, names: &[&str], whole: bool) -> Option<i64> {
        (0..).zip(names).find_map(|(i, name)| self.word(if whole { name } else { &name[..3] }).map(|_| i))
    }

    /// Z, UTC, GMT, +01, +0100 or +01:00
    fn zone(&mut self) -> Option<i64> {
        if ["utc", "gmt", "z"].iter().any(|w| self.word(w).is_some()) {
            return Some(0);
        }
        let sign = match self.peek() {
            b'+' => 1,
            b'-' => -1,
            _ => return None,
        };
        self.0 = &self.0[1..];
        let hours = self.exactly(2)?;
        let minutes = if self.take(b':').is_some() || self.peek().is_ascii_digit() { self.exactly(2)? } else { 0 };
        (hours < 24 && minutes < 60).then_some(sign * (hours * 60 + minutes))
    }
}

struct Fields {
    year: i64,
    month: i64,
    day: i64,
    hour: i64,
    minute: i64,
    second: i64,
    millis: i64,
    offset: Option<i64>,
    seconds: Option<i64>,
    afternoon: Option<bool>,
}

impl Fields {
    const START: Fields = Fields {
        year: 1970,
        month: 1,
        day: 1,
        hour: 0,
        minute: 0,
        second: 0,
        millis: 0,
        offset: None,
        seconds: None,
        afternoon: None,
    };

    fn read(&mut self, s: &mut Input, f: &[u8]) -> Option<()> {
        let mut f = f.iter().copied();
        while let Some(c) = f.next() {
            if c != b'%' {
                s.take(c)?;
                continue;
            }
            match f.next()? {
                b'Y' => self.year = s.exactly(4)?,
                b'y' => {
                    let y = s.exactly(2)?;
                    self.year = y + if y < 69 { 2000 } else { 1900 };
                }
                b'm' => self.month = s.up_to(2)?,
                b'd' => self.day = s.up_to(2)?,
                b'e' => {
                    while s.take(b' ').is_some() {}
                    self.day = s.up_to(2)?;
                }
                b'H' => self.hour = s.up_to(2)?,
                b'I' => self.hour = s.up_to(2).filter(|h| (1..=12).contains(h))?,
                b'M' => self.minute = s.up_to(2)?,
                b'S' => self.second = s.up_to(2)?,
                b'3' if f.next() == Some(b'f') => self.millis = s.exactly(3)?,
                b'p' => {
                    let pm = s.word("pm").is_some();
                    if !pm {
                        s.word("am")?;
                    }
                    self.afternoon = Some(pm);
                }
                b'B' => self.month = s.name(&MONTHS, true)? + 1,
                b'b' => self.month = s.name(&MONTHS, false)? + 1,
                b'A' => drop(s.name(&WEEKDAYS, true)?),
                b'a' => drop(s.name(&WEEKDAYS, false)?),
                b':' if f.next() == Some(b'z') => self.offset = Some(s.zone()?),
                b'z' | b'Z' => self.offset = Some(s.zone()?),
                b's' => self.seconds = Some(s.up_to(15)?),
                b'F' => self.read(s, b"%Y-%m-%d")?,
                b'T' => self.read(s, b"%H:%M:%S")?,
                b'%' => s.take(b'%')?,
                _ => return None,
            }
        }
        Some(())
    }

    /// The instant, and the zone.
    fn instant(&self) -> Option<(i64, i64)> {
        let offset = self.offset.unwrap_or(0);
        if let Some(seconds) = self.seconds {
            return Some((seconds * 1000 + self.millis, offset));
        }
        let hour = self.afternoon.map_or(self.hour, |pm| self.hour % 12 + if pm { 12 } else { 0 });
        let y = self.year;
        let leap = (y % 4 == 0 && y % 100 != 0) || y % 400 == 0;
        let last = match self.month {
            2 => 28 + i64::from(leap),
            4 | 6 | 9 | 11 => 30,
            1..=12 => 31,
            _ => return None,
        };
        if hour > 23 || self.minute > 59 || self.second > 59 || !(1..=last).contains(&self.day) {
            return None;
        }
        let minutes = (days_of(y, self.month, self.day) * 24 + hour) * 60 + self.minute - offset;
        Some((minutes * 60000 + self.second * 1000 + self.millis, offset))
    }
}

/// 2026-11-04, with an optional time, fraction of the second and zone.
fn iso(s: &mut Input) -> Option<Fields> {
    let mut r = Fields::START;
    r.year = s.exactly(4)?;
    s.take(b'-')?;
    r.month = s.exactly(2)?;
    s.take(b'-')?;
    r.day = s.exactly(2)?;
    if s.0.is_empty() {
        return Some(r);
    }
    if s.take(b' ').is_none() {
        s.word("t")?;
    }
    r.hour = s.exactly(2)?;
    s.take(b':')?;
    r.minute = s.exactly(2)?;
    if s.take(b':').is_some() {
        r.second = s.exactly(2)?;
        if s.take(b'.').or_else(|| s.take(b',')).is_some() {
            let digits = s.0.iter().take_while(|c| c.is_ascii_digit()).count();
            let mut millis = Input(&s.0[..digits.min(3)]);
            r.millis = millis.up_to(3)? * 10i64.pow(3 - digits.min(3) as u32);
            s.0 = &s.0[digits..];
        }
    }
    if !s.0.is_empty() {
        r.offset = Some(s.zone()?);
    }
    Some(r)
}

fn keep(fields: Option<Fields>, rest: &Input) -> i64 {
    let instant = fields.filter(|_| rest.0.is_empty()).and_then(|f| f.instant());
    if let Some(instant) = instant {
        unsafe { *PARSED.get() = instant };
    }
    instant.is_some().into()
}

#[no_mangle]
pub unsafe extern "C" fn fogu_time_parse_format(text: Str, f: Str) -> i64 {
    let mut input = Input(bytes(text));
    let mut fields = Fields::START;
    let read = fields.read(&mut input, bytes(f));
    keep(read.map(|_| fields), &input)
}

#[no_mangle]
pub unsafe extern "C" fn fogu_time_parse(text: Str) -> i64 {
    let mut input = Input(bytes(text));
    let fields = iso(&mut input);
    keep(fields, &input)
}
