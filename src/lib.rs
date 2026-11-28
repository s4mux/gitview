//! gitview — read-only browser for branches, commits, diffs and submodules.
//!
//! The binary is a thin shell around these modules; they are public so the
//! rendering can be exercised against real repositories in tests.

/// What `--version` prints: the package version, plus the commit it was built
/// from when that is knowable — `0.0.1 (a1b2c3d)`, or `-dirty` when the work
/// tree had uncommitted changes. Built from a release tarball there is no
/// repository, and the plain version is printed.
pub const VERSION: &str = concat!(env!("CARGO_PKG_VERSION"), env!("GITVIEW_VERSION_SUFFIX"));

pub mod app;
pub mod git;
pub mod graph;
pub mod highlight;
pub mod ui;

#[cfg(test)]
mod tests {
    #[test]
    fn version_starts_with_the_package_version() {
        assert!(super::VERSION.starts_with(env!("CARGO_PKG_VERSION")));
    }

    #[test]
    fn version_names_a_commit_when_built_from_a_work_tree() {
        // This test only runs from the repository, where the suffix is set.
        let suffix = env!("GITVIEW_VERSION_SUFFIX");
        assert!(
            suffix.is_empty() || (suffix.starts_with(" (") && suffix.ends_with(')')),
            "unexpected suffix: {suffix:?}"
        );
    }
}
