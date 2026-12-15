//! apex-core: the editor's replicated state machine. Headless: no UI, no
//! I/O. See ../../DESIGN.md.
//!
//! - [`ids`], [`entry`]: shards and the entries of their logs.
//! - [`text`], [`buffer`]: rune-indexed text, views, undo.
//! - [`state`]: the session state and `apply`, deterministic and pure.
//! - [`log`]: the in-memory log store with leases and fencing.
//! - [`node`]: a replica that leads shards: typing, commands, Edit lowering.
//! - [`names`]: how a window, a face of it and a place in it are written down.
//! - [`outline`]: a window's outline, whoever says it, read in one place.
//! - [`words`]: apex's own words, in one table.

pub mod buffer;
pub mod dump;
pub mod entry;
pub mod expand;
pub mod fuzzy;
pub mod hits;
pub mod ids;
pub mod listing;
pub mod merge;
pub mod log;
pub mod marks;
pub mod meta;
pub mod names;
pub mod node;
pub mod outline;
pub mod plumb;
pub mod rewrite;
pub mod state;
pub mod status;
pub mod text;
pub mod tiling;
pub mod transcript;
pub mod words;

pub use entry::*;
pub use ids::*;
pub use log::{Log, LogError};
pub use node::{errors_path, UNTITLED, CoreError, EditRun, Executed, LensOf, LookArg, Node, Spec, RECOVERED};
pub use buffer::{Outline, OutlineItem};
pub use state::{Applied, ApplyError, State, WindowStatus};
pub use text::Text;
pub use tiling::{Rect, Warp};
