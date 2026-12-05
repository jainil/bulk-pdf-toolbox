//! Merge's groups: how added files become ordered lists (D2).
//!
//! - Single merge: everything goes into one list.
//! - Bulk merge: each added folder (or each folder that directly holds
//!   files, with `leaf_folders`) becomes a group named after it. Loose files
//!   added alongside go into one more group.

use std::cmp::Ordering;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use crate::natord;
use crate::tool::Grouping;

/// A file `add_paths` found.
#[derive(Debug, Clone)]
pub struct Found {
    pub path: PathBuf,
    /// Folder it was added relative to.
    pub base: PathBuf,
    /// The added folder it came from (None: added as a file).
    pub root: Option<PathBuf>,
    pub size: u64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct NewGroup {
    pub name: String,
    pub group_dir: Option<PathBuf>,
    pub base: PathBuf,
    /// (path, size), in merge order.
    pub files: Vec<(PathBuf, u64)>,
}

pub const SINGLE_NAME: &str = "Merged";

fn mtime(p: &Path) -> SystemTime {
    std::fs::metadata(p)
        .and_then(|m| m.modified())
        .unwrap_or(SystemTime::UNIX_EPOCH)
}

/// Natural order of paths relative to `dir` (component by component, so a
/// subfolder's files stay together).
pub fn compare_paths(a: &Path, b: &Path, dir: Option<&Path>) -> Ordering {
    let rel = |p: &'_ Path| -> Vec<String> {
        let r = dir
            .and_then(|d| p.strip_prefix(d).ok())
            .unwrap_or_else(|| Path::new(p.file_name().unwrap_or_default()));
        r.components()
            .map(|c| c.as_os_str().to_string_lossy().to_string())
            .collect()
    };
    let (ra, rb) = (rel(a), rel(b));
    for (x, y) in ra.iter().zip(rb.iter()) {
        let o = natord::compare(x, y);
        if o != Ordering::Equal {
            return o;
        }
    }
    ra.len().cmp(&rb.len()).then_with(|| a.cmp(b))
}

pub fn sort_files(files: &mut [(PathBuf, u64)], dir: Option<&Path>, by_modified: bool) {
    if by_modified {
        files.sort_by(|a, b| {
            mtime(&a.0)
                .cmp(&mtime(&b.0))
                .then_with(|| compare_paths(&a.0, &b.0, dir))
        });
    } else {
        files.sort_by(|a, b| compare_paths(&a.0, &b.0, dir));
    }
}

fn dir_name(d: &Path) -> String {
    d.file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_else(|| SINGLE_NAME.into())
}

/// (base folder, files) of one group being built.
type Bucket = (PathBuf, Vec<(PathBuf, u64)>);

pub fn make_groups(found: Vec<Found>, rule: Grouping) -> Vec<NewGroup> {
    if found.is_empty() {
        return Vec::new();
    }
    if !rule.per_folder {
        let base = found[0].base.clone();
        let mut files: Vec<(PathBuf, u64)> = found.into_iter().map(|f| (f.path, f.size)).collect();
        sort_files(&mut files, None, rule.by_modified);
        return vec![NewGroup {
            name: SINGLE_NAME.into(),
            group_dir: None,
            base,
            files,
        }];
    }
    // Key: the group's folder (None for loose files). BTreeMap keeps the
    // groups in a stable, path order.
    let mut buckets: BTreeMap<Option<PathBuf>, Bucket> = BTreeMap::new();
    for f in found {
        let key = match &f.root {
            None => None,
            Some(root) if rule.leaf_folders => f
                .path
                .parent()
                .map(Path::to_path_buf)
                .or(Some(root.clone())),
            Some(root) => Some(root.clone()),
        };
        buckets
            .entry(key)
            .or_insert_with(|| (f.base.clone(), Vec::new()))
            .1
            .push((f.path, f.size));
    }
    let mut groups: Vec<NewGroup> = buckets
        .into_iter()
        .map(|(dir, (base, mut files))| {
            sort_files(&mut files, dir.as_deref(), rule.by_modified);
            NewGroup {
                name: dir
                    .as_deref()
                    .map(dir_name)
                    .unwrap_or_else(|| SINGLE_NAME.into()),
                group_dir: dir,
                base,
                files,
            }
        })
        .collect();
    groups.sort_by(|a, b| match (&a.group_dir, &b.group_dir) {
        (Some(x), Some(y)) => compare_paths(x, y, None).then_with(|| x.cmp(y)),
        (None, Some(_)) => Ordering::Greater,
        (Some(_), None) => Ordering::Less,
        (None, None) => Ordering::Equal,
    });
    groups
}

#[cfg(test)]
mod tests {
    use super::*;

    fn found(root: Option<&str>, path: &str) -> Found {
        Found {
            path: PathBuf::from(path),
            base: PathBuf::from("/in"),
            root: root.map(PathBuf::from),
            size: 1,
        }
    }

    fn names(g: &NewGroup) -> Vec<String> {
        g.files
            .iter()
            .map(|(p, _)| p.to_string_lossy().to_string())
            .collect()
    }

    const PER_FOLDER: Grouping = Grouping {
        per_folder: true,
        leaf_folders: false,
        by_modified: false,
    };

    #[test]
    fn single_list_sorted_naturally() {
        let g = make_groups(
            vec![
                found(None, "/in/b/file10.pdf"),
                found(None, "/in/a/file2.pdf"),
                found(None, "/in/c/File1.pdf"),
            ],
            Grouping {
                per_folder: false,
                ..PER_FOLDER
            },
        );
        assert_eq!(g.len(), 1);
        assert_eq!(g[0].name, "Merged");
        assert_eq!(
            names(&g[0]),
            vec!["/in/c/File1.pdf", "/in/a/file2.pdf", "/in/b/file10.pdf"]
        );
    }

    #[test]
    fn one_group_per_added_folder_plus_loose_files() {
        let g = make_groups(
            vec![
                found(Some("/in/Invoices 10"), "/in/Invoices 10/b.pdf"),
                found(Some("/in/Invoices 2"), "/in/Invoices 2/x/2.pdf"),
                found(Some("/in/Invoices 2"), "/in/Invoices 2/1.pdf"),
                found(Some("/in/Invoices 2"), "/in/Invoices 2/x/10.pdf"),
                found(None, "/in/loose.pdf"),
            ],
            PER_FOLDER,
        );
        let got: Vec<&str> = g.iter().map(|g| g.name.as_str()).collect();
        assert_eq!(got, vec!["Invoices 2", "Invoices 10", "Merged"]);
        // Subfolder files stay together, in natural order.
        assert_eq!(
            names(&g[0]),
            vec![
                "/in/Invoices 2/1.pdf",
                "/in/Invoices 2/x/2.pdf",
                "/in/Invoices 2/x/10.pdf"
            ]
        );
        assert_eq!(g[0].group_dir, Some(PathBuf::from("/in/Invoices 2")));
        assert_eq!(g[2].group_dir, None);
    }

    #[test]
    fn leaf_folders_split_subfolders() {
        let g = make_groups(
            vec![
                found(Some("/in/2024"), "/in/2024/jan/1.pdf"),
                found(Some("/in/2024"), "/in/2024/feb/1.pdf"),
                found(Some("/in/2024"), "/in/2024/jan/2.pdf"),
                found(Some("/in/2024"), "/in/2024/summary.pdf"),
            ],
            Grouping {
                leaf_folders: true,
                ..PER_FOLDER
            },
        );
        let got: Vec<(&str, usize)> = g.iter().map(|g| (g.name.as_str(), g.files.len())).collect();
        assert_eq!(got, vec![("2024", 1), ("feb", 1), ("jan", 2)]);
    }

    #[test]
    fn by_modified_date() {
        let d = tempfile::tempdir().unwrap();
        let (a, b) = (d.path().join("a.pdf"), d.path().join("b.pdf"));
        std::fs::write(&b, "1").unwrap();
        std::thread::sleep(std::time::Duration::from_millis(20));
        std::fs::write(&a, "1").unwrap();
        let mut files = vec![(a.clone(), 1), (b.clone(), 1)];
        sort_files(&mut files, None, true);
        assert_eq!(files[0].0, b);
    }
}
