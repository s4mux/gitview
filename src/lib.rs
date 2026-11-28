//! gitview — read-only browser for branches, commits, diffs and submodules.
//!
//! The binary is a thin shell around these modules; they are public so the
//! rendering can be exercised against real repositories in tests.

pub mod app;
pub mod git;
pub mod graph;
pub mod highlight;
pub mod ui;
