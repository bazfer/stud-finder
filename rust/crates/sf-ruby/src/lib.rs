//! Ruby analysis for stud-finder: which files a file refers to, and how
//! complex its methods are.
//!
//! `extract` reads one file's constant references, including the ones Rails
//! associations imply. `resolve` then works out, for the whole set of
//! files, which file each reference points to.
//!
//! The association handling is adapted from Saugat Khadka's
//! ripple-ruby crate (commit 6604d76). See `rust/ATTRIBUTION.md`.

mod complexity;
mod inflect;
mod references;
mod resolve;

pub use complexity::{ComplexityReport, max_complexity};
pub use references::{FileFacts, Reference, extract};
pub use resolve::{ResolvedFile, resolve};
