//! Lim Harness memory: Obsidian (Markdown + frontmatter) or SQLite store, ranking by
//! relevance, usage, recency and embeddings, and the context block given to the model.
//! Shared by the desktop app (`src-tauri`) and the CLI (`crates/harness-cli`).
pub mod memory;
pub mod recall;
pub mod vault;
pub mod words;
