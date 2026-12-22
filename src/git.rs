use std::collections::HashMap;
use std::path::{Path, PathBuf};

/// Priority-ordered git status (higher numeric value wins when aggregating directories).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
#[repr(u8)]
pub enum GitStatus {
    Untracked = 1,
    Conflict = 2,
    Added = 3,
    Renamed = 4,
    Modified = 5,
    Staged = 6,
}

impl GitStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            GitStatus::Staged => "staged",
            GitStatus::Modified => "modified",
            GitStatus::Renamed => "renamed",
            GitStatus::Added => "added",
            GitStatus::Conflict => "conflict",
            GitStatus::Untracked => "untracked",
        }
    }
}

#[derive(Debug, Clone)]
pub struct RepoInfo {
    pub git_dir: PathBuf,
    pub workdir: PathBuf,
}

pub fn discover_repo(root: &Path) -> Option<RepoInfo> {
    let repo = gix::discover(root).ok()?;
    let workdir = repo.workdir()?.to_path_buf();
    let git_dir = repo.git_dir().to_path_buf();
    Some(RepoInfo { git_dir, workdir })
}

/// Computes git status for all modified/staged/untracked files in `repo_info`,
/// pre-aggregated up to ancestor directories (stopping before `tree_root`).
pub fn compute_status(repo_info: &RepoInfo, tree_root: &Path) -> Option<HashMap<String, &'static str>> {
    let repo = gix::open(&repo_info.git_dir).ok()?;
    let iter = repo
        .status(gix::progress::Discard)
        .ok()?
        .into_iter(None)
        .ok()?;

    let mut raw: HashMap<PathBuf, GitStatus> = HashMap::new();

    for item in iter.flatten() {
        let (rela_path, status) = match item {
            gix::status::Item::TreeIndex(change) => {
                let path = change.location().to_string();
                (path, GitStatus::Staged)
            }
            gix::status::Item::IndexWorktree(iw) => match iw {
                gix::status::index_worktree::Item::Modification {
                    rela_path, status, ..
                } => {
                    let st = match status {
                        gix::status::plumbing::index_as_worktree::EntryStatus::Conflict { .. } => {
                            GitStatus::Conflict
                        }
                        gix::status::plumbing::index_as_worktree::EntryStatus::IntentToAdd => {
                            GitStatus::Added
                        }
                        gix::status::plumbing::index_as_worktree::EntryStatus::Change(_) => {
                            GitStatus::Modified
                        }
                        gix::status::plumbing::index_as_worktree::EntryStatus::NeedsUpdate(_) => {
                            continue;
                        }
                    };
                    (rela_path.to_string(), st)
                }
                gix::status::index_worktree::Item::DirectoryContents { entry, .. } => {
                    if !matches!(entry.status, gix::dir::entry::Status::Untracked) {
                        continue;
                    }
                    (entry.rela_path.to_string(), GitStatus::Untracked)
                }
                gix::status::index_worktree::Item::Rewrite { dirwalk_entry, .. } => {
                    (dirwalk_entry.rela_path.to_string(), GitStatus::Renamed)
                }
            },
        };

        let abs_path = repo_info.workdir.join(&rela_path);
        merge_status(&mut raw, abs_path.clone(), status);

        // Propagate status up to ancestor directories (exclusive of tree_root)
        let mut parent = abs_path.parent();
        while let Some(dir) = parent {
            if dir == tree_root || !dir.starts_with(tree_root) {
                break;
            }
            merge_status(&mut raw, dir.to_path_buf(), status);
            parent = dir.parent();
        }
    }

    let mut result = HashMap::with_capacity(raw.len());
    for (path, status) in raw {
        // Normalize path separators to '/' to match Neovim paths
        let key = normalize_path(&path);
        result.insert(key, status.as_str());
    }
    Some(result)
}

fn merge_status(map: &mut HashMap<PathBuf, GitStatus>, path: PathBuf, status: GitStatus) {
    map.entry(path)
        .and_modify(|existing| {
            if status > *existing {
                *existing = status;
            }
        })
        .or_insert(status);
}

pub fn normalize_path(path: &Path) -> String {
    let s = path.to_string_lossy();
    #[cfg(windows)]
    let s = s.replace('\\', "/");
    s.trim_end_matches('/').to_string()
}
