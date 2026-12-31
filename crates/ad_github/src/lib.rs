//! A project that lives in a repository on GitHub: signing in, getting it, keeping it up to date
//! and sending changes back. It uses GitHub's web interface, for a tablet has no `git`.

mod api;
mod sign_in;
mod sync;

pub use api::{Branch, Client, Commit, Entry, Problem, Repo, Tree, API, RAW};
pub use sign_in::{begin, wait, Code};
pub use sync::{
    apply, changes, compare, download, plan, restore, send, Change, Keep, Kind, Link, Prepared, Progress, Step,
    FOLDER, LINK_FILE,
};
