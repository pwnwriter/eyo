use std::path::Path;

use ignore::WalkBuilder;

/// A folder walk that skips what git ignores and dotfiles; `all` keeps everything.
pub fn walker(root: &Path, all: bool) -> WalkBuilder {
    let mut walk = WalkBuilder::new(root);
    walk.standard_filters(!all).require_git(false).follow_links(false);
    walk
}
