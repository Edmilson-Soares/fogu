//! Versions (`1.2.3`, `1.2.3-beta.1`) and the ranges that `fogu add` accepts:
//! `1.2.3`, `^1.2.0`, `~1.2.3`, `1.x`, `>=1.0.0 <2.0.0`, `*`.

use std::cmp::Ordering;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Version {
    numbers: [u64; 3],
    pre: Vec<String>,
}

impl Version {
    /// A complete version, with or without the `v` that tags use.
    pub fn parse(text: &str) -> Option<Version> {
        let text = text.strip_prefix('v').unwrap_or(text);
        let text = text.split_once('+').map_or(text, |(version, _build)| version);
        let (numbers, pre) = match text.split_once('-') {
            Some((numbers, pre)) => (numbers, pre.split('.').map(String::from).collect()),
            None => (text, Vec::new()),
        };
        let valid = |p: &String| !p.is_empty() && p.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-');
        if !pre.iter().all(valid) {
            return None;
        }
        let numbers: Vec<u64> = numbers.split('.').map(number).collect::<Option<_>>()?;
        Some(Version { numbers: numbers.try_into().ok()?, pre })
    }
}

/// `str::parse` alone would accept "+1".
fn number(text: &str) -> Option<u64> {
    text.bytes().all(|b| b.is_ascii_digit()).then(|| text.parse().ok())?
}

impl Ord for Version {
    fn cmp(&self, other: &Version) -> Ordering {
        self.numbers.cmp(&other.numbers).then_with(|| match (self.pre.is_empty(), other.pre.is_empty()) {
            (true, true) => Ordering::Equal,
            // 1.0.0-beta comes before 1.0.0
            (true, false) => Ordering::Greater,
            (false, true) => Ordering::Less,
            (false, false) => {
                let pairs = self.pre.iter().zip(&other.pre);
                let differs = pairs.map(|(a, b)| compare_part(a, b)).find(|o| o.is_ne());
                differs.unwrap_or_else(|| self.pre.len().cmp(&other.pre.len()))
            }
        })
    }
}

fn compare_part(a: &str, b: &str) -> Ordering {
    match (number(a), number(b)) {
        (Some(a), Some(b)) => a.cmp(&b),
        (Some(_), None) => Ordering::Less,
        (None, Some(_)) => Ordering::Greater,
        (None, None) => a.cmp(b),
    }
}

impl PartialOrd for Version {
    fn partial_cmp(&self, other: &Version) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

/// Every bound has to hold.
#[derive(Debug, PartialEq)]
pub struct Range {
    bounds: Vec<(Bound, Version)>,
    /// A pre-release is only chosen by a range that mentions one.
    pre: bool,
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Bound {
    Equal,
    Less,
    AtMost,
    Greater,
    AtLeast,
}

impl Range {
    pub fn parse(text: &str) -> Option<Range> {
        let mut range = Range { bounds: Vec::new(), pre: false };
        if text.trim().is_empty() {
            return None;
        }
        if text.trim() == "latest" {
            return Range::parse("*");
        }
        // `>= 1.2.0` is `>=1.2.0`
        let mut text = text.to_string();
        for sign in ["<", ">", "=", "^", "~"] {
            while text.contains(&format!("{sign} ")) {
                text = text.replace(&format!("{sign} "), sign);
            }
        }
        for part in text.split_whitespace() {
            // `v1.2.0` is the name of a tag, not a range
            if part.trim_start_matches(['<', '>', '=', '^', '~']).starts_with('v') {
                return None;
            }
            range.part(part)?;
        }
        range.pre = range.bounds.iter().any(|(_, v)| !v.pre.is_empty());
        Some(range)
    }

    fn part(&mut self, part: &str) -> Option<()> {
        for (sign, bound) in [(">=", Bound::AtLeast), ("<=", Bound::AtMost), (">", Bound::Greater), ("<", Bound::Less), ("=", Bound::Equal)] {
            if let Some(version) = part.strip_prefix(sign) {
                // `>=1.2` is `>=1.2.0`
                let missing = 2usize.saturating_sub(version.matches('.').count());
                let version = Version::parse(version).or_else(|| Version::parse(&format!("{version}{}", ".0".repeat(missing))))?;
                self.bounds.push((bound, version));
                return Some(());
            }
        }
        let sign = part.chars().next().filter(|c| "^~".contains(*c));
        let text = &part[sign.map_or(0, char::len_utf8)..];
        if let Some(version) = Version::parse(text) {
            let fixed = match sign {
                None => {
                    self.bounds.push((Bound::Equal, version));
                    return Some(());
                }
                Some('~') => 1,
                // ^0.2.3 stays in 0.2, and ^0.0.3 in 0.0.3: before 1.0 any change may break
                _ => version.numbers.iter().position(|n| *n != 0).unwrap_or(2),
            };
            return self.up_to(version, fixed);
        }
        // `1`, `1.2`, `1.x`, `*`: the numbers given stay
        let parts: Vec<&str> = text.split('.').collect();
        let given = parts.iter().take_while(|p| !["x", "X", "*"].contains(p)).count();
        if parts.len() > 3 || parts[given..].iter().any(|p| !["x", "X", "*"].contains(p)) {
            return None;
        }
        let mut numbers = [0; 3];
        for (n, p) in numbers.iter_mut().zip(&parts[..given]) {
            *n = number(p)?;
        }
        let version = Version { numbers, pre: Vec::new() };
        match given {
            0 => {
                self.bounds.push((Bound::AtLeast, version));
                Some(())
            }
            _ if sign == Some('^') => {
                let fixed = numbers[..given].iter().position(|n| *n != 0).unwrap_or(given - 1);
                self.up_to(version, fixed)
            }
            _ => self.up_to(version, (given - 1).min(1)),
        }
    }

    /// From `version` until the number at `fixed` changes.
    fn up_to(&mut self, version: Version, fixed: usize) -> Option<()> {
        let mut end = [0; 3];
        end[..=fixed].copy_from_slice(&version.numbers[..=fixed]);
        end[fixed] = end[fixed].checked_add(1)?;
        self.bounds.push((Bound::AtLeast, version));
        self.bounds.push((Bound::Less, Version { numbers: end, pre: Vec::new() }));
        Some(())
    }

    pub fn contains(&self, version: &Version) -> bool {
        (self.pre || version.pre.is_empty())
            && self.bounds.iter().all(|(bound, limit)| match bound {
                Bound::Equal => version == limit,
                // the pre-releases of 2.0.0 are not below 2.0.0 for `^1.0.0-rc`
                Bound::Less => version < limit && (version.pre.is_empty() || !limit.pre.is_empty() || version.numbers != limit.numbers),
                Bound::AtMost => version <= limit,
                Bound::Greater => version > limit,
                Bound::AtLeast => version >= limit,
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v(text: &str) -> Version {
        Version::parse(text).unwrap_or_else(|| panic!("{text}"))
    }

    #[test]
    fn order() {
        let sorted = ["0.9.9", "1.0.0-alpha", "1.0.0-alpha.1", "1.0.0-alpha.b", "1.0.0-beta.2", "1.0.0-beta.11", "1.0.0", "1.2.0", "1.10.0"];
        for pair in sorted.windows(2) {
            assert!(v(pair[0]) < v(pair[1]), "{pair:?}");
        }
        assert_eq!(v("v1.2.3"), v("1.2.3+build.5"));
        for bad in ["", "1", "1.2", "1.2.3.4", "a.b.c", "1.2.+3", "1.2.3-", "1..3"] {
            assert_eq!(Version::parse(bad), None, "{bad}");
        }
    }

    #[test]
    fn ranges() {
        for (range, yes, no) in [
            ("1.2.3", &["1.2.3"][..], &["1.2.4", "1.2.3-rc.1"][..]),
            ("^1.2.0", &["1.2.0", "1.9.5"], &["1.1.9", "2.0.0", "1.3.0-beta"]),
            ("^0.2.3", &["0.2.3", "0.2.9"], &["0.3.0", "0.2.2"]),
            ("^0.0.3", &["0.0.3"], &["0.0.4"]),
            ("^1", &["1.0.0", "1.9.0"], &["2.0.0"]),
            ("^0.1", &["0.1.0", "0.1.7"], &["0.2.0"]),
            ("^0", &["0.0.0", "0.9.0"], &["1.0.0"]),
            ("~1.2.3", &["1.2.3", "1.2.9"], &["1.3.0", "1.2.2"]),
            ("~1", &["1.9.0"], &["2.0.0"]),
            ("1.x", &["1.0.0", "1.7.0"], &["2.0.0", "0.9.0"]),
            ("1.2.*", &["1.2.0", "1.2.8"], &["1.3.0"]),
            ("*", &["0.0.1", "9.0.0"], &["1.0.0-rc.1"]),
            (">=1.0.0 <2.0.0", &["1.0.0", "1.9.9"], &["2.0.0", "0.9.0"]),
            (">= 1.2 < 2", &["1.2.0", "1.9.9"], &["2.0.0", "1.1.9"]),
            ("latest", &["0.0.1", "9.0.0"], &["1.0.0-rc.1"]),
            (">1.0.0 <=1.5.0", &["1.5.0"], &["1.0.0", "1.5.1"]),
            ("^1.0.0-rc.1", &["1.0.0-rc.2", "1.0.0"], &["1.0.0-beta", "2.0.0-rc.1"]),
        ] {
            let r = Range::parse(range).unwrap_or_else(|| panic!("{range}"));
            yes.iter().for_each(|x| assert!(r.contains(&v(x)), "{range} contains {x}"));
            no.iter().for_each(|x| assert!(!r.contains(&v(x)), "{range} does not contain {x}"));
        }
        for bad in ["", "main", "v1.x", "v1.2.0", "^v1.2.0", "1.x.2", "^", "^main", ">=", ">=1.x", ">=1-rc", "1.2.3.4", "18446744073709551615.x"] {
            assert_eq!(Range::parse(bad), None, "{bad}");
        }
    }
}
