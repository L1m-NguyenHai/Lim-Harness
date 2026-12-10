//! Recall for a turn: keyword and usage ranking (`memory::rank`) plus embedding similarity
//! from Ollama when an embedding model is installed. Moved from `src-tauri/src/memory_runtime.rs`.
use crate::{
    memory::{self, MemoryList, MemoryRecord, Signals, Usage},
    vault::{memory_context, VaultHit},
};
use serde_json::{json, Value};
use std::{collections::HashMap, time::Duration};

/// Where usage counts and embedding vectors are kept (the app's or the CLI's own database),
/// so recall never rewrites a note the user may be editing.
pub trait Index {
    fn usage(&self, target: &str) -> HashMap<String, Usage>;
    /// id → (hash of the embedded text, vector).
    fn vectors(&self, target: &str, model: &str) -> HashMap<String, (String, Vec<f32>)>;
    fn save_vector(&self, target: &str, id: &str, model: &str, hash: &str, vector: &[f32]);
    fn record_usage(&self, target: &str, recalled: &[String], cited: &[String]);
}

/// Ranked memories for `query`. Embeddings only add evidence: any failure leaves the keyword
/// ranking as it was. `chosen` is the user's embedding model setting, if any.
pub async fn recall<I: Index + ?Sized>(client: &reqwest::Client, base: &str, index: &I, chosen: Option<&str>, target: &str, query: &str) -> Result<MemoryList, String> {
    let list = memory::list(target)?;
    let mut signals = Signals { usage: index.usage(target), ..Default::default() };
    if let Some(model) = embedding_model(client, base, chosen).await {
        signals.similarity = similarities(client, base, index, &model, target, query, &list.records).await.unwrap_or_default();
    }
    Ok(memory::rank(list, query, &signals))
}

/// The setting, else an installed model, multilingual models first (most memories are Vietnamese).
pub async fn embedding_model(client: &reqwest::Client, base: &str, chosen: Option<&str>) -> Option<String> {
    if let Some(chosen) = chosen.map(str::trim).filter(|c| !c.is_empty()) {
        return Some(chosen.to_string());
    }
    let tags: Value = client.get(format!("{base}/api/tags")).timeout(Duration::from_secs(3)).send().await.ok()?.json().await.ok()?;
    let names: Vec<String> = tags["models"].as_array()?.iter().filter_map(|m| m["name"].as_str().map(str::to_string)).collect();
    pick_embedding_model(&names)
}

pub fn pick_embedding_model(names: &[String]) -> Option<String> {
    const PREFERRED: [&str; 6] = ["bge-m3", "qwen3-embedding", "embeddinggemma", "paraphrase-multilingual", "granite-embedding", "multilingual-e5"];
    let lower = |name: &String| name.to_lowercase();
    PREFERRED
        .iter()
        .find_map(|wanted| names.iter().find(|name| lower(name).contains(wanted)))
        .or_else(|| names.iter().find(|name| lower(name).contains("embed") || lower(name).contains("minilm")))
        .cloned()
}

pub fn embedding_text(record: &MemoryRecord) -> String {
    format!("{}\n{}", record.title, record.content)
}

/// Cosine similarity of the question to every active memory. Missing or stale vectors are
/// embedded in the same request (at most 32 per turn) and cached through `index`.
pub async fn similarities<I: Index + ?Sized>(
    client: &reqwest::Client,
    base: &str,
    index: &I,
    model: &str,
    target: &str,
    query: &str,
    records: &[MemoryRecord],
) -> Option<HashMap<String, f32>> {
    let mut cached = index.vectors(target, model);
    let stale: Vec<_> = records
        .iter()
        .filter(|r| r.status == "active")
        .filter(|r| cached.get(&r.id).is_none_or(|(hash, _)| *hash != memory::hash(embedding_text(r).as_bytes())))
        .take(32)
        .collect();
    let mut input = vec![query.to_string()];
    input.extend(stale.iter().map(|r| embedding_text(r)));
    let reply: Value = client
        .post(format!("{base}/api/embed"))
        .timeout(Duration::from_secs(20))
        .json(&json!({"model": model, "input": input, "truncate": true}))
        .send()
        .await
        .ok()?
        .error_for_status()
        .ok()?
        .json()
        .await
        .ok()?;
    let vectors: Vec<Vec<f32>> = serde_json::from_value(reply["embeddings"].clone()).ok()?;
    if vectors.len() != input.len() {
        return None;
    }
    let (question, fresh) = vectors.split_first()?;
    for (record, vector) in stale.iter().zip(fresh) {
        let hash = memory::hash(embedding_text(record).as_bytes());
        index.save_vector(target, &record.id, model, &hash, vector);
        cached.insert(record.id.clone(), (hash, vector.clone()));
    }
    Some(records.iter().filter_map(|r| cached.get(&r.id).map(|(_, v)| (r.id.clone(), cosine(question, v)))).collect())
}

pub fn cosine(a: &[f32], b: &[f32]) -> f32 {
    if a.len() != b.len() || a.is_empty() {
        return 0.0;
    }
    let dot: f32 = a.iter().zip(b).map(|(x, y)| x * y).sum();
    let norm = a.iter().map(|x| x * x).sum::<f32>().sqrt() * b.iter().map(|x| x * x).sum::<f32>().sqrt();
    if norm == 0.0 {
        0.0
    } else {
        dot / norm
    }
}

/// Every memory given to the model counts as recalled; those cited as [vault:N] as cited.
pub fn usage_from_answer(sources: &[VaultHit], answer: &str) -> (Vec<String>, Vec<String>) {
    let mut recalled = Vec::new();
    let mut cited = Vec::new();
    for (index, hit) in sources.iter().enumerate() {
        let Some(id) = &hit.memory_id else { continue };
        recalled.push(id.clone());
        if answer.contains(&format!("[vault:{}]", index + 1)) {
            cited.push(id.clone());
        }
    }
    (recalled, cited)
}

pub fn record_hit(record: &MemoryRecord) -> VaultHit {
    let category = match record.category.as_str() {
        "preference" => "Sở thích của người dùng",
        "personal" => "Thông tin cá nhân của người dùng",
        "work" => "Công việc / quyết định",
        other => other,
    };
    VaultHit {
        path: record.path.clone(),
        title: record.title.clone(),
        excerpt: format!("{category}: {}", record.content),
        memory_id: Some(record.id.clone()),
        revision: Some(record.revision.clone()),
    }
}

/// The memories to put in the prompt: pinned ones first (at most a quarter of `budget`),
/// then up to 8 by rank, while the context block fits in `budget` bytes.
/// Returns the hits and whether some had to be left out.
pub fn select_hits(list: &MemoryList, budget: usize) -> (Vec<VaultHit>, bool) {
    let mut hits = Vec::new();
    let mut truncated = list.truncated;
    let mut pinned_cost = 0usize;
    for record in list.records.iter().filter(|r| r.pinned) {
        let mut next = hits.clone();
        next.push(record_hit(record));
        let cost = memory_context(&next).len().saturating_sub(memory_context(&hits).len());
        if pinned_cost + cost <= budget / 4 {
            pinned_cost += cost;
            hits = next;
        } else {
            truncated = true;
        }
    }
    for record in list.records.iter().filter(|r| !r.pinned).take(8) {
        let mut next = hits.clone();
        next.push(record_hit(record));
        if memory_context(&next).len() <= budget {
            hits = next;
        } else {
            truncated = true;
        }
    }
    (hits, truncated)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn picks_multilingual_embeddings_and_counts_citations() {
        let names = ["qwen3:8b".to_string(), "nomic-embed-text:latest".into(), "bge-m3:latest".into()];
        assert_eq!(pick_embedding_model(&names).as_deref(), Some("bge-m3:latest"));
        assert_eq!(pick_embedding_model(&names[..2]).as_deref(), Some("nomic-embed-text:latest"));
        assert!(pick_embedding_model(&names[..1]).is_none());
        assert!((cosine(&[1.0, 0.0], &[1.0, 0.0]) - 1.0).abs() < 1e-6);
        let hit = |id: &str| VaultHit { path: "p".into(), title: "t".into(), excerpt: "e".into(), memory_id: Some(id.into()), revision: None };
        let (recalled, cited) = usage_from_answer(&[hit("a"), hit("b")], "Theo [vault:2] thì…");
        assert_eq!(recalled, ["a", "b"]);
        assert_eq!(cited, ["b"]);
    }
}
