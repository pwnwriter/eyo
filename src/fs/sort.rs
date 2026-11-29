use std::cmp::Ordering;
use std::iter::Peekable;
use std::str::Chars;

use clap::ValueEnum;

use super::Entry;

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum SortKey {
    Name,
    Time,
    Size,
    Ext,
}

#[derive(Debug, Clone, Copy)]
pub struct Order {
    pub key: SortKey,
    pub reverse: bool,
}

impl Order {
    /// Folders first, like Finder; then by key, then naturally by name.
    pub fn sort(self, entries: &mut [Entry]) {
        entries.sort_by(|a, b| self.cmp(a, b));
    }

    pub fn cmp(self, a: &Entry, b: &Entry) -> Ordering {
        let by_key = match self.key {
            SortKey::Name => Ordering::Equal,
            SortKey::Time => b.modified().cmp(&a.modified()),
            SortKey::Size => b.len().cmp(&a.len()),
            SortKey::Ext => a.extension().cmp(&b.extension()),
        }
        .then_with(|| natural(&a.name, &b.name));
        let by_key = if self.reverse { by_key.reverse() } else { by_key };
        b.is_dir().cmp(&a.is_dir()).then(by_key)
    }
}

/// Case-insensitive natural order: `img2` before `img10`.
pub fn natural(a: &str, b: &str) -> Ordering {
    if a.is_ascii() && b.is_ascii() {
        return natural_ascii(a.as_bytes(), b.as_bytes());
    }
    let (mut a, mut b) = (a.chars().peekable(), b.chars().peekable());
    loop {
        let ord = match (a.peek().copied(), b.peek().copied()) {
            (None, None) => return Ordering::Equal,
            (None, Some(_)) => return Ordering::Less,
            (Some(_), None) => return Ordering::Greater,
            (Some(x), Some(y)) if x.is_ascii_digit() && y.is_ascii_digit() => {
                let (da, db) = (digits(&mut a), digits(&mut b));
                let (da, db) = (da.trim_start_matches('0'), db.trim_start_matches('0'));
                da.len().cmp(&db.len()).then_with(|| da.cmp(db))
            }
            (Some(x), Some(y)) => {
                a.next();
                b.next();
                x.to_lowercase().cmp(y.to_lowercase())
            }
        };
        if ord.is_ne() {
            return ord;
        }
    }
}

/// The digits starting at `k`, leading zeros dropped; moves `k` past them.
fn digit_run<'a>(s: &'a [u8], k: &mut usize) -> &'a [u8] {
    let start = *k;
    while s.get(*k).is_some_and(u8::is_ascii_digit) {
        *k += 1;
    }
    let d = &s[start..*k];
    &d[d.iter().position(|&c| c != b'0').unwrap_or(d.len())..]
}

/// `natural` without decoding or allocating, for the usual all-ASCII names.
fn natural_ascii(a: &[u8], b: &[u8]) -> Ordering {
    let (mut i, mut j) = (0, 0);
    loop {
        let ord = match (a.get(i), b.get(j)) {
            (None, None) => return Ordering::Equal,
            (None, Some(_)) => return Ordering::Less,
            (Some(_), None) => return Ordering::Greater,
            (Some(x), Some(y)) if x.is_ascii_digit() && y.is_ascii_digit() => {
                let (da, db) = (digit_run(a, &mut i), digit_run(b, &mut j));
                da.len().cmp(&db.len()).then_with(|| da.cmp(db))
            }
            (Some(x), Some(y)) => {
                i += 1;
                j += 1;
                x.to_ascii_lowercase().cmp(&y.to_ascii_lowercase())
            }
        };
        if ord.is_ne() {
            return ord;
        }
    }
}

fn digits(it: &mut Peekable<Chars>) -> String {
    std::iter::from_fn(|| it.next_if(char::is_ascii_digit)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn natural_order() {
        let mut v = ["img10", "Img2", "img1", "a", "img02b"];
        v.sort_by(|a, b| natural(a, b));
        assert_eq!(v, ["a", "img1", "Img2", "img02b", "img10"]);
        let mut w = ["été10", "Été2", "a"];
        w.sort_by(|a, b| natural(a, b));
        assert_eq!(w, ["a", "Été2", "été10"]);
    }
}
