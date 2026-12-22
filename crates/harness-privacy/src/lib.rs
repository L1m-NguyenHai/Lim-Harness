//! Privacy layer for models that do not run on this machine.
//!
//! - `detect`: structured values by regex (always on) and the span model.
//! - `ner`: named entities: the paper's PII model via ONNX (`onnx`), or a Python worker.
//! - `mask`: reversible placeholders, per session, kept only in memory.
//! - `shield`: the checkpoint every online request and answer goes through.
//! - `egress`: checks a search query, a URL or a plugin request before it leaves.
//! - `network`: the "local only" switch and the log of every connection to another machine.
//! - `locality`: which models are online.
pub mod detect;
pub mod egress;
pub mod locality;
pub mod mask;
pub mod network;
pub mod ner;
#[cfg(feature = "onnx")]
pub mod onnx;
pub mod shield;

pub use detect::{Kind, Span};
pub use locality::{is_loopback, is_online};
pub use shield::{FrameRestorer, Report, Shield};
