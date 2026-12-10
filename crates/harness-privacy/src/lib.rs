//! Privacy layer for models that do not run on this machine.
//!
//! - `detect`: structured values by regex (always on) and the span model.
//! - `ner`: named entities in a local worker; the default model is a placeholder.
//! - `mask`: reversible placeholders, per session, kept only in memory.
//! - `shield`: the checkpoint every online request and answer goes through.
//! - `locality`: which models are online.
pub mod detect;
pub mod locality;
pub mod mask;
pub mod ner;
pub mod shield;

pub use detect::{Kind, Span};
pub use locality::is_online;
pub use shield::{FrameRestorer, Report, Shield};
