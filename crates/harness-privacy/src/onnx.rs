//! Token-classification NER run in-process with ONNX Runtime, replacing the Python worker.
//!
//! Built for the PII model of the NCKH paper (XLM-R base fine-tuned on release v1.1, 10 labels in
//! BIO form, exported to ONNX with int8 weights), but any token classifier with a Hugging Face
//! `tokenizer.json` and an `id2label` in `config.json` works when its labels map to a [`Kind`].
//! Text is split into words and pieces the same way as the paper's evaluation
//! (`finetune/evaluate_local.py`): one encoding per word, at most 48 pieces per word, windows of
//! 510 pieces, the label of a word read at its first piece, strict IOB2 spans.
//!
//! `onnxruntime.dll` is loaded at run time (`ort` with `load-dynamic`), so builds need no binary.
use crate::detect::{Kind, Span};
use ort::{environment::Environment, session::Session, value::Tensor};
use regex::Regex;
use std::{
    path::{Path, PathBuf},
    sync::{Mutex, OnceLock},
};
use tokenizers::Tokenizer;

pub const MODEL_FILE: &str = "model.int8.onnx";
pub const FILES: [&str; 3] = [MODEL_FILE, "tokenizer.json", "config.json"];
#[cfg(windows)]
pub const RUNTIME_FILE: &str = "onnxruntime.dll";
#[cfg(target_os = "macos")]
pub const RUNTIME_FILE: &str = "libonnxruntime.dylib";
#[cfg(all(unix, not(target_os = "macos")))]
pub const RUNTIME_FILE: &str = "libonnxruntime.so";
const MAX_LEN: usize = 512;
const MAX_WORD_PIECES: usize = 48;

/// The runtime library: next to the model, else `ORT_DYLIB_PATH`.
pub fn runtime_path(dir: &Path) -> Option<PathBuf> {
    let local = dir.join(RUNTIME_FILE);
    if local.is_file() {
        return Some(local);
    }
    std::env::var_os("ORT_DYLIB_PATH").map(PathBuf::from).filter(|p| p.is_file())
}

/// Every file the model needs is present.
pub fn installed(dir: &Path) -> bool {
    FILES.iter().all(|name| dir.join(name).is_file()) && runtime_path(dir).is_some()
}

/// ONNX Runtime allows one environment per process, bound to the first library loaded.
fn environment(library: &Path) -> Result<Environment, String> {
    static ENV: OnceLock<Result<(PathBuf, Environment), String>> = OnceLock::new();
    let (loaded, env) = ENV
        .get_or_init(|| {
            let env = ort::init_from(library)
                .map_err(|e| format!("Không nạp được ONNX Runtime ({}): {e}", library.display()))?
                .with_name("open-harness-privacy")
                .build()
                .map_err(|e| format!("Không khởi tạo được ONNX Runtime: {e}"))?;
            Ok((library.to_path_buf(), env))
        })
        .as_ref()
        .map_err(Clone::clone)?;
    if loaded != library {
        return Err(format!("ONNX Runtime đã được nạp từ {}; khởi động lại ứng dụng để dùng thư viện khác.", loaded.display()));
    }
    Ok(env.clone())
}

/// One label of the model: `None` for O and for labels Lim does not mask.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Tag {
    begin: bool,
    kind: Kind,
}

/// The kind a model label stands for. Covers the paper's schema and the common PER/LOC/ORG one.
pub fn kind_of(entity: &str) -> Option<Kind> {
    Some(match entity {
        "PERSON_NAME" | "PERSON" | "PER" => Kind::Person,
        "PHONE_NUMBER" => Kind::Phone,
        "EMAIL_ADDRESS" => Kind::Email,
        "POSTAL_ADDRESS" => Kind::Address,
        "DATE_OF_BIRTH" => Kind::Dob,
        "IDENTIFIER" => Kind::Id,
        "USERNAME" => Kind::Username,
        "NETWORK_IDENTIFIER" => Kind::Network,
        "SECRET" => Kind::Secret,
        "PRIVATE_URL" => Kind::Url,
        "LOCATION" | "LOC" => Kind::Location,
        "ORGANIZATION" | "ORG" => Kind::Organization,
        _ => return None,
    })
}

/// `id2label` of `config.json` as a dense table.
fn labels(config: &str) -> Result<Vec<Option<Tag>>, String> {
    let value: serde_json::Value = serde_json::from_str(config).map_err(|_| "config.json của model không hợp lệ.")?;
    let map = value["id2label"].as_object().ok_or("config.json thiếu id2label.")?;
    let mut tags = vec![None; map.len()];
    for (id, label) in map {
        let id: usize = id.parse().map_err(|_| "id2label có khoá không phải số.")?;
        let label = label.as_str().ok_or("id2label có nhãn không phải chuỗi.")?;
        let slot = tags.get_mut(id).ok_or("id2label không liên tục.")?;
        *slot = match label.split_once('-') {
            Some((prefix @ ("B" | "I"), entity)) => kind_of(entity).map(|kind| Tag { begin: prefix == "B", kind }),
            _ => None,
        };
    }
    Ok(tags)
}

/// Words as the paper's data has them: runs of letters/digits, and each other visible character.
fn words(text: &str) -> Vec<(usize, usize)> {
    static WORD: OnceLock<Regex> = OnceLock::new();
    let word = WORD.get_or_init(|| Regex::new(r"\w+|[^\w\s]").expect("valid word pattern"));
    word.find_iter(text).map(|m| (m.start(), m.end())).collect()
}

/// Strict IOB2: `I-X` continues only an entity of kind X; anything else ends it.
/// Each entry is (tag, confidence); an entity keeps its least confident word.
fn entities(tags: &[(Option<Tag>, f32)]) -> Vec<(Kind, usize, usize, f32)> {
    let mut found = Vec::new();
    let mut current: Option<(Kind, usize, usize, f32)> = None;
    for (index, &(tag, score)) in tags.iter().enumerate() {
        match tag {
            Some(Tag { begin: true, kind }) => {
                found.extend(current.take());
                current = Some((kind, index, index, score));
            }
            Some(Tag { begin: false, kind }) if current.is_some_and(|c| c.0 == kind) => {
                let entity = current.as_mut().expect("checked above");
                entity.2 = index;
                entity.3 = entity.3.min(score);
            }
            _ => found.extend(current.take()),
        }
    }
    found.extend(current);
    found
}

pub struct Model {
    session: Mutex<Session>,
    tokenizer: Tokenizer,
    tags: Vec<Option<Tag>>,
    cls: i64,
    sep: i64,
    unk: i64,
}

impl Model {
    /// Loads the model in `dir` (see [`FILES`]) with the runtime from [`runtime_path`].
    pub fn load(dir: &Path) -> Result<Self, String> {
        for name in FILES {
            if !dir.join(name).is_file() {
                return Err(format!("Thiếu {name} trong {}.", dir.display()));
            }
        }
        let library = runtime_path(dir).ok_or_else(|| format!("Thiếu {RUNTIME_FILE}: đặt cạnh model trong {}.", dir.display()))?;
        let tags = labels(&std::fs::read_to_string(dir.join("config.json")).map_err(|_| "Không đọc được config.json.")?)?;
        let tokenizer = Tokenizer::from_file(dir.join("tokenizer.json")).map_err(|e| format!("Không nạp được tokenizer: {e}"))?;
        let id = |token: &str| tokenizer.token_to_id(token).map(i64::from).ok_or_else(|| format!("Tokenizer thiếu {token}."));
        let (cls, sep, unk) = (id("<s>").or_else(|_| id("[CLS]"))?, id("</s>").or_else(|_| id("[SEP]"))?, id("<unk>").or_else(|_| id("[UNK]"))?);
        let env = environment(&library)?;
        let threads = std::thread::available_parallelism().map_or(4, |n| n.get()).clamp(1, 4);
        let open = || -> Result<Session, String> {
            let builder = Session::builder(&env).map_err(|e| e.to_string())?;
            let mut builder = builder.with_intra_threads(threads).map_err(|e| e.to_string())?;
            builder.commit_from_file(dir.join(MODEL_FILE)).map_err(|e| e.to_string())
        };
        let session = open().map_err(|e| format!("Không mở được model ONNX (cần ONNX Runtime 1.20 trở lên): {e}"))?;
        Ok(Self { session: Mutex::new(session), tokenizer, tags, cls, sep, unk })
    }

    /// Entity spans (byte offsets into `text`) whose least confident word reaches `threshold`.
    pub fn detect(&self, text: &str, threshold: f32) -> Result<Vec<Span>, String> {
        let words = words(text);
        if words.is_empty() {
            return Ok(Vec::new());
        }
        let pieces = self
            .tokenizer
            .encode_batch(words.iter().map(|&(a, b)| &text[a..b]).collect::<Vec<_>>(), false)
            .map_err(|e| format!("Không tách được từ: {e}"))?;
        let mut tags = vec![(None, 1.0); words.len()];
        let budget = MAX_LEN - 2;
        let mut window: Vec<i64> = Vec::new();
        let mut firsts: Vec<(usize, usize)> = Vec::new();
        for (index, encoding) in pieces.iter().enumerate() {
            let mut ids: Vec<i64> = encoding.get_ids().iter().take(MAX_WORD_PIECES).map(|&id| i64::from(id)).collect();
            if ids.is_empty() {
                ids.push(self.unk);
            }
            if window.len() + ids.len() > budget {
                self.classify(&window, &firsts, &mut tags)?;
                window.clear();
                firsts.clear();
            }
            firsts.push((window.len() + 1, index));
            window.extend(ids);
        }
        self.classify(&window, &firsts, &mut tags)?;
        Ok(entities(&tags)
            .into_iter()
            .filter(|&(_, _, _, score)| score >= threshold)
            .map(|(kind, first, last, _)| Span { kind, start: words[first].0, end: words[last].1 })
            .collect())
    }

    /// Runs one window and stores the tag and confidence of each word's first piece.
    fn classify(&self, window: &[i64], firsts: &[(usize, usize)], tags: &mut [(Option<Tag>, f32)]) -> Result<(), String> {
        if window.is_empty() {
            return Ok(());
        }
        let ids: Vec<i64> = [self.cls].into_iter().chain(window.iter().copied()).chain([self.sep]).collect();
        let length = ids.len();
        let input = Tensor::from_array(([1usize, length], ids)).map_err(|e| e.to_string())?;
        let mask = Tensor::from_array(([1usize, length], vec![1i64; length])).map_err(|e| e.to_string())?;
        let mut session = self.session.lock().unwrap_or_else(|e| e.into_inner());
        let outputs = session
            .run(ort::inputs!["input_ids" => input, "attention_mask" => mask])
            .map_err(|e| format!("Model NER chạy lỗi: {e}"))?;
        let (shape, logits) = outputs["logits"].try_extract_tensor::<f32>().map_err(|e| e.to_string())?;
        let classes = *shape.last().ok_or("Đầu ra model không có chiều nhãn.")? as usize;
        if classes != self.tags.len() || logits.len() != length * classes {
            return Err("Đầu ra model không khớp với id2label.".into());
        }
        for &(position, word) in firsts {
            let row = &logits[position * classes..(position + 1) * classes];
            let (best, top) = row.iter().enumerate().fold((0, f32::MIN), |acc, (i, &v)| if v > acc.1 { (i, v) } else { acc });
            let total: f32 = row.iter().map(|&v| (v - top).exp()).sum();
            tags[word] = (self.tags[best], 1.0 / total);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tag(label: &str) -> (Option<Tag>, f32) {
        let tags = labels(&format!(r#"{{"id2label": {{"0": "{label}"}}}}"#)).unwrap();
        (tags[0], 0.9)
    }

    #[test]
    fn labels_map_the_paper_schema_and_skip_unknown_ones() {
        let config = r#"{"id2label": {"0": "O", "1": "B-PERSON_NAME", "2": "I-POSTAL_ADDRESS", "3": "B-SECRET", "4": "B-MISC"}}"#;
        let tags = labels(config).unwrap();
        assert_eq!(tags[0], None);
        assert_eq!(tags[1], Some(Tag { begin: true, kind: Kind::Person }));
        assert_eq!(tags[2], Some(Tag { begin: false, kind: Kind::Address }));
        assert_eq!(tags[3].unwrap().kind, Kind::Secret);
        assert_eq!(tags[4], None);
        assert!(labels(r#"{"id2label": {"5": "O"}}"#).is_err());
    }

    #[test]
    fn words_split_like_the_training_data() {
        let text = "Lê Thị Hương, huong.le@x.vn: 0912 345";
        let found: Vec<&str> = words(text).into_iter().map(|(a, b)| &text[a..b]).collect();
        assert_eq!(found, ["Lê", "Thị", "Hương", ",", "huong", ".", "le", "@", "x", ".", "vn", ":", "0912", "345"]);
    }

    #[test]
    fn strict_iob2_spans_with_least_confident_word() {
        let mut seq = vec![tag("B-PERSON_NAME"), tag("I-PERSON_NAME"), tag("O"), tag("I-PERSON_NAME"), tag("B-PHONE_NUMBER"), tag("I-EMAIL_ADDRESS")];
        seq[1].1 = 0.4;
        let found = entities(&seq);
        assert_eq!(found, vec![(Kind::Person, 0, 1, 0.4), (Kind::Phone, 4, 4, 0.9)]);
    }

    /// Runs the real model when `LIM_ONNX_NER_DIR` points at its folder (with onnxruntime.dll).
    #[test]
    #[ignore]
    fn real_model_finds_people_phones_and_addresses() {
        let dir = PathBuf::from(std::env::var("LIM_ONNX_NER_DIR").expect("set LIM_ONNX_NER_DIR"));
        let model = Model::load(&dir).unwrap();
        let text = "Bệnh nhân Nguyễn Thị Lan, SĐT 0912 345 678, địa chỉ 12 Lê Lợi, Quận 1, TP. HCM, email lan.nguyen@benhvien.vn.";
        let started = std::time::Instant::now();
        let spans = model.detect(text, 0.0).unwrap();
        let found: Vec<(Kind, &str)> = spans.iter().map(|s| (s.kind, &text[s.start..s.end])).collect();
        eprintln!("{found:?} in {:?}", started.elapsed());
        assert!(found.contains(&(Kind::Person, "Nguyễn Thị Lan")));
        assert!(found.iter().any(|&(k, v)| k == Kind::Phone && v.contains("0912")));
        assert!(found.iter().any(|&(k, _)| k == Kind::Address));
        assert!(model.detect("Hôm nay trời đẹp.", 0.0).unwrap().is_empty());
        assert!(model.detect(&"Lê Văn An gọi 0912 345 678. ".repeat(80), 0.5).unwrap().len() >= 80);
    }

    /// F1 on the paper's BIO test files (`LIM_NER_BIO`, `;`-separated) scored like
    /// `finetune/benchmark.py`: text = tokens joined by spaces, exact (kind, start, end),
    /// USERNAME and NETWORK_IDENTIFIER dropped.
    #[test]
    #[ignore]
    fn real_model_f1_on_the_paper_test_sets() {
        let dir = PathBuf::from(std::env::var("LIM_ONNX_NER_DIR").expect("set LIM_ONNX_NER_DIR"));
        let model = Model::load(&dir).unwrap();
        for file in std::env::var("LIM_NER_BIO").expect("set LIM_NER_BIO").split(';') {
            let (mut tp, mut fp, mut fn_) = (0usize, 0usize, 0usize);
            let started = std::time::Instant::now();
            let mut docs = 0;
            for line in std::fs::read_to_string(file).unwrap().lines().filter(|l| !l.trim().is_empty()) {
                let doc: serde_json::Value = serde_json::from_str(line).unwrap();
                let tokens: Vec<&str> = doc["tokens"].as_array().unwrap().iter().map(|t| t.as_str().unwrap()).collect();
                let text = tokens.join(" ");
                let mut bounds = Vec::new();
                let mut at = 0;
                for token in &tokens {
                    bounds.push((at, at + token.len()));
                    at += token.len() + 1;
                }
                let gold_tags: Vec<(Option<Tag>, f32)> = doc["ner_tags"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|t| {
                        (match t.as_str().unwrap().split_once('-') {
                            Some((p @ ("B" | "I"), e)) => kind_of(e).map(|kind| Tag { begin: p == "B", kind }),
                            _ => None,
                        }, 1.0)
                    })
                    .collect();
                let scored = |kind: Kind| !matches!(kind, Kind::Username | Kind::Network);
                let gold: std::collections::HashSet<(Kind, usize, usize)> = entities(&gold_tags)
                    .into_iter()
                    .filter(|e| scored(e.0))
                    .map(|(k, a, b, _)| (k, bounds[a].0, bounds[b].1))
                    .collect();
                let found: std::collections::HashSet<(Kind, usize, usize)> =
                    model.detect(&text, 0.0).unwrap().into_iter().filter(|s| scored(s.kind)).map(|s| (s.kind, s.start, s.end)).collect();
                tp += gold.intersection(&found).count();
                fp += found.difference(&gold).count();
                fn_ += gold.difference(&found).count();
                docs += 1;
            }
            let f1 = 2.0 * tp as f64 / (2 * tp + fp + fn_) as f64;
            eprintln!("{file}: F1 {f1:.4} (tp {tp}, fp {fp}, fn {fn_}), {:.0} ms/doc over {docs} docs", started.elapsed().as_millis() as f64 / docs as f64);
        }
    }
}
