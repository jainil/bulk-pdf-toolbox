//! Natural ("human") ordering of file names: `file2` < `file10`, case
//! insensitive, as Finder and Explorer sort.

use std::cmp::Ordering;

fn chunks(s: &str) -> Vec<(bool, &str)> {
    let mut out = Vec::new();
    let mut start = 0;
    let mut digit = None;
    for (i, c) in s.char_indices() {
        let d = c.is_ascii_digit();
        if digit.is_some_and(|prev| prev != d) {
            out.push((digit.unwrap(), &s[start..i]));
            start = i;
        }
        digit = Some(d);
    }
    if let Some(d) = digit {
        out.push((d, &s[start..]));
    }
    out
}

fn cmp_numbers(a: &str, b: &str) -> Ordering {
    let (ta, tb) = (a.trim_start_matches('0'), b.trim_start_matches('0'));
    ta.len().cmp(&tb.len()).then_with(|| ta.cmp(tb))
}

/// Compare two names naturally.
pub fn compare(a: &str, b: &str) -> Ordering {
    let (ca, cb) = (chunks(a), chunks(b));
    // "1" before "01" when nothing else differs: fewer leading zeros first.
    let mut zeros = Ordering::Equal;
    for ((da, sa), (db, sb)) in ca.iter().zip(cb.iter()) {
        let o = match (da, db) {
            (true, true) => {
                if zeros == Ordering::Equal {
                    zeros = sa.len().cmp(&sb.len());
                }
                cmp_numbers(sa, sb)
            }
            _ => sa.to_lowercase().cmp(&sb.to_lowercase()),
        };
        if o != Ordering::Equal {
            return o;
        }
    }
    ca.len().cmp(&cb.len()).then(zeros).then_with(|| a.cmp(b))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sorted(v: &[&str]) -> Vec<String> {
        let mut v: Vec<String> = v.iter().map(|s| s.to_string()).collect();
        v.sort_by(|a, b| compare(a, b));
        v
    }

    #[test]
    fn numbers_sort_by_value() {
        assert_eq!(
            sorted(&["file10.pdf", "file2.pdf", "file1.pdf", "file1a.pdf"]),
            vec!["file1.pdf", "file1a.pdf", "file2.pdf", "file10.pdf"]
        );
        assert_eq!(
            sorted(&["p 100", "p 20", "p 3"]),
            vec!["p 3", "p 20", "p 100"]
        );
        assert_eq!(sorted(&["a01", "a1", "a001"]), vec!["a1", "a01", "a001"]);
        // Longer than u64: still by value.
        assert_eq!(
            sorted(&["x99999999999999999999999", "x100000000000000000000000"]),
            vec!["x99999999999999999999999", "x100000000000000000000000"]
        );
    }

    #[test]
    fn text_ignores_case_and_is_stable() {
        assert_eq!(
            sorted(&["b.pdf", "A.pdf", "a.pdf", "Chapter 2", "chapter 10"]),
            vec!["A.pdf", "a.pdf", "b.pdf", "Chapter 2", "chapter 10"]
        );
        assert_eq!(compare("", "a"), Ordering::Less);
        assert_eq!(compare("Résumé 2", "Résumé 10"), Ordering::Less);
        assert_eq!(compare("2024-01-05", "2024-1-6"), Ordering::Less);
    }
}
