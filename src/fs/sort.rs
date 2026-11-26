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
        entries.sort_by(|a, b| {
            let by_key = match self.key {
                SortKey::Name => Ordering::Equal,
                SortKey::Time => b.modified().cmp(&a.modified()),
                SortKey::Size => b.len().cmp(&a.len()),
                SortKey::Ext => a.extension().cmp(&b.extension()),
            }
            .then_with(|| natural(&a.name, &b.name));
            let by_key = if self.reverse { by_key.reverse() } else { by_key };
            b.is_dir().cmp(&a.is_dir()).then(by_key)
        });
    }
}

/// Case-insensitive natural order: `img2` before `img10`.
pub fn natural(a: &str, b: &str) -> Ordering {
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
    }
}
