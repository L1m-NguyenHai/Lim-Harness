//! Weak-model repairs (section 4).
use super::*;

// ───────────────────────────── 4. Weak-model repairs ─────────────────────────────

/// Weak models (llama3.2:1b) sometimes write the call as JSON text instead of a tool call:
/// `{"type":"function","function":{"name":"browser_open","parameters":{…}}}` or
/// `{"name":"web_search","arguments":{…}}`, even with Python booleans. Returns them as Ollama
/// tool calls (known tools only).
pub fn calls_from_text(text: &str) -> Vec<Value> {
    let names = tool_names();
    let text = text.replace(":False", ":false").replace(": False", ": false").replace(":True", ":true").replace(": True", ": true").replace(":None", ":null").replace(": None", ": null");
    let mut calls = Vec::new();
    let mut rest = text.as_str();
    while let Some(start) = rest.find('{') {
        let mut stream = serde_json::Deserializer::from_str(&rest[start..]).into_iter::<Value>();
        let Some(Ok(value)) = stream.next() else {
            rest = &rest[start + 1..];
            continue;
        };
        let call = if value["function"].is_object() { &value["function"] } else { &value };
        let name = call["name"].as_str().unwrap_or_default();
        let args = if call["arguments"].is_object() { &call["arguments"] } else { &call["parameters"] };
        if names.iter().any(|n| n == name) {
            calls.push(json!({"function": {"name": name, "arguments": if args.is_object() { args.clone() } else { json!({}) }}}));
        }
        rest = &rest[start + stream.byte_offset().max(1)..];
    }
    calls
}

/// Argument shapes other model families send for the code tools, made into the expected ones.
/// Recorded on 10/12: qwen2.5-coder:3b nested the value in a schema-like object
/// (`{"path":{"type":"string","value":"calc.py"}}`); coder models also use other key names. A
/// key is renamed only when the expected one is absent.
pub fn lenient_args(args: Value) -> Value {
    const NAMES: [(&str, &[&str]); 4] = [
        ("path", &["file_path", "filepath", "file", "filename"]),
        ("old_string", &["old_text", "oldText", "old", "search"]),
        ("new_string", &["new_text", "newText", "new", "replace"]),
        ("command", &["cmd"]),
    ];
    let Value::Object(mut map) = args else { return args };
    for value in map.values_mut() {
        if value.is_object() && value.get("value").is_some() && value.as_object().is_some_and(|o| o.keys().all(|k| k == "value" || k == "type")) {
            *value = value["value"].take();
        }
    }
    for (name, others) in NAMES {
        if !map.contains_key(name) {
            if let Some(other) = others.iter().find(|o| map.contains_key(**o)) {
                let value = map.remove(*other).unwrap_or_default();
                map.insert(name.to_string(), value);
            }
        }
    }
    for key in ["offset", "limit", "timeout"] {
        if let Some(number) = map.get(key).and_then(Value::as_str).and_then(|s| s.trim().parse::<u64>().ok()) {
            map.insert(key.to_string(), json!(number));
        }
    }
    Value::Object(map)
}

/// Fixes a malformed call from a weak model, using `query` (the turn's search) for missing values.
/// Recorded on llama3.2:1b: the parameter schema sent as arguments (`{"properties":…}`), the
/// prompt copied as the query ("chế độ agent: bạn có công cụ…"), a tool name as the URL.
pub fn repair_call(tool: &str, args: Value, query: &str) -> (String, Value, Option<String>) {
    let schema_echo = args.get("properties").is_some() || args.get("required").is_some() || args["type"] == "object";
    let missing = |key: &str| {
        schema_echo
            || args[key].as_str().is_none_or(|v| {
                let v = v.trim();
                v.is_empty() || (key == "query" && overlap(v, query, &[]).0 == 0) || (key == "url" && (!v.contains('.') || v.contains(' ')))
            })
    };
    if query.is_empty() {
        return (tool.to_string(), args, None);
    }
    match tool {
        "web_search" | "browser_search" if missing("query") => (tool.to_string(), json!({"query": query}), Some("tham số sai dạng, dùng câu tìm của lượt".into())),
        "fetch_url" if missing("url") => ("web_search".into(), json!({"query": query}), Some("thiếu URL, chuyển sang tìm web".into())),
        "browser_open" if missing("url") && (schema_echo || args["index"].as_i64().is_none()) => {
            ("browser_search".into(), json!({"query": query}), Some("thiếu URL, chuyển sang tìm trên trình duyệt".into()))
        }
        _ => (tool.to_string(), args, None),
    }
}

/// An answer that is really a broken tool call written as text (`{"type":"function",…`).
pub fn looks_like_call_text(text: &str) -> bool {
    let text = text.trim();
    text.starts_with('{') && (text.contains("\"function\"") || text.contains("\"name\"") || text.contains("\"parameters\""))
}

/// A weak model's answer that pastes a page read-out ("Trang: … --- Nội dung --- …").
pub fn echoes_tool_output(text: &str) -> bool {
    text.contains("--- Nội dung ---") || text.contains("Vị trí cuộn:") || text.trim_start().starts_with("Trang:")
}
