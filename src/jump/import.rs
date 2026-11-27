//! Bring over the database of zoxide, or of z, the first time eyo jumps.

use std::path::PathBuf;

/// The log text, and where it came from.
pub fn any() -> Option<(String, Option<&'static str>)> {
    zoxide().map(|t| (t, Some("zoxide"))).or_else(|| z().map(|t| (t, Some("z"))))
}

fn zoxide() -> Option<String> {
    let dir = std::env::var_os("_ZO_DATA_DIR").map(PathBuf::from).or_else(|| {
        std::env::var_os("XDG_DATA_HOME")
            .map(PathBuf::from)
            .or_else(|| std::env::home_dir().map(|h| h.join(".local/share")))
            .map(|d| d.join("zoxide"))
    })?;
    zoxide_db(&std::fs::read(dir.join("db.zo")).ok()?)
}

/// zoxide 0.8+: bincode, a `u32` version (3), then a `u64`-counted list of
/// (`u64`-length path, `f64` rank, `u64` last access), all little-endian.
fn zoxide_db(bytes: &[u8]) -> Option<String> {
    let mut r = Reader(bytes);
    if r.u32()? != 3 {
        return None;
    }
    let n = r.u64()?;
    let mut out = String::new();
    for _ in 0..n {
        let len = usize::try_from(r.u64()?).ok()?;
        let path = std::str::from_utf8(r.take(len)?).ok()?;
        let rank = f64::from_bits(r.u64()?);
        let last = r.u64()?;
        if !path.contains(['\n', '\r', '\t']) && rank.is_finite() && rank > 0.0 {
            out += &format!("{rank}\t{last}\t{path}\n");
        }
    }
    Some(out)
}

struct Reader<'a>(&'a [u8]);

impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> Option<&'a [u8]> {
        let (head, rest) = self.0.split_at_checked(n)?;
        self.0 = rest;
        Some(head)
    }

    fn u32(&mut self) -> Option<u32> {
        Some(u32::from_le_bytes(self.take(4)?.try_into().ok()?))
    }

    fn u64(&mut self) -> Option<u64> {
        Some(u64::from_le_bytes(self.take(8)?.try_into().ok()?))
    }
}

/// z: `path|rank|time` lines in `$_Z_DATA` or `~/.z`.
fn z() -> Option<String> {
    let file = std::env::var_os("_Z_DATA")
        .map(PathBuf::from)
        .or_else(|| std::env::home_dir().map(|h| h.join(".z")))?;
    let text = std::fs::read_to_string(file).ok()?;
    let mut out = String::new();
    for line in text.lines() {
        let mut parts = line.rsplitn(3, '|');
        let (Some(last), Some(rank), Some(path)) = (parts.next(), parts.next(), parts.next())
        else {
            continue;
        };
        if let (Ok(rank), Ok(last)) = (rank.parse::<f64>(), last.parse::<u64>())
            && !path.contains('\t')
        {
            out += &format!("{rank}\t{last}\t{path}\n");
        }
    }
    (!out.is_empty()).then_some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_zoxide() {
        let mut db = 3u32.to_le_bytes().to_vec();
        db.extend(1u64.to_le_bytes());
        db.extend(4u64.to_le_bytes());
        db.extend(b"/foo");
        db.extend(2.5f64.to_bits().to_le_bytes());
        db.extend(99u64.to_le_bytes());
        assert_eq!(zoxide_db(&db).unwrap(), "2.5\t99\t/foo\n");
        assert_eq!(zoxide_db(&db[..db.len() - 1]), None);
    }
}
