use harness_core::workspace::{is_link, workspace_path};
use serde_json::{json, Value};
use similar::TextDiff;
use std::{
    fs::{self, File, OpenOptions},
    io::{Read, Write},
    path::{Component, Path, PathBuf},
    time::{Duration, Instant},
};
use uuid::Uuid;

const MAX_EDIT: usize = 80_000;
const SKIP: &[&str] = &["node_modules", "target", "dist", "vendor", "__pycache__"];

fn safe_relative(name: &str) -> Result<(), String> {
    let path = Path::new(name);
    if name.is_empty()
        || name.len() > 1024
        || !path.components().all(|part| {
            let Component::Normal(segment) = part else {
                return false;
            };
            let Some(segment) = segment.to_str() else {
                return false;
            };
            let lower = segment.to_ascii_lowercase();
            let base = lower.split('.').next().unwrap_or("").trim_end();
            !matches!(base, "con" | "prn" | "aux" | "nul" | "conin$" | "conout$")
                && !(base.chars().count() == 4
                    && (base.starts_with("com") || base.starts_with("lpt"))
                    && base
                        .chars()
                        .last()
                        .is_some_and(|c| c.is_ascii_digit() || "¹²³".contains(c)))
                && lower != ".git"
                && !lower.starts_with(".env")
                && !segment.ends_with([' ', '.'])
                && !segment
                    .chars()
                    .any(|c| c.is_control() || ":*?\"<>|".contains(c))
        })
    {
        return Err(
            "Chọn đường dẫn tương đối trong workspace. .git và .env không được truy cập.".into(),
        );
    }
    Ok(())
}

fn read_limited(path: &Path, limit: usize) -> Result<String, String> {
    let mut bytes = Vec::new();
    File::open(path)
        .and_then(|file| file.take(limit as u64 + 1).read_to_end(&mut bytes))
        .map_err(|e| format!("Không đọc được tệp: {e}"))?;
    if bytes.len() > limit {
        return Err(format!("Tệp vượt giới hạn {limit} byte."));
    }
    let text = String::from_utf8(bytes).map_err(|_| "Tệp không phải UTF-8.")?;
    if text.contains('\0') {
        return Err("Tệp có dữ liệu nhị phân.".into());
    }
    Ok(text)
}

pub fn read(root: &Path, name: &str, start: usize, count: usize) -> Result<String, String> {
    safe_relative(name)?;
    let text = read_limited(&workspace_path(root, "read_file", name)?, MAX_EDIT)?;
    let start = start.clamp(1, 200_000);
    let mut out = format!("{name}\n");
    for (index, line) in text
        .lines()
        .enumerate()
        .skip(start - 1)
        .take(count.clamp(1, 180))
    {
        let limit = 750;
        let excerpt: String = line.chars().take(limit).collect();
        out.push_str(&format!(
            "{}: {}{}\n",
            index + 1,
            excerpt,
            if excerpt.len() < line.len() {
                "…"
            } else {
                ""
            }
        ));
        if out.len() > 12_000 {
            break;
        }
    }
    Ok(out)
}

fn path_text(root: &Path, path: &Path) -> Option<String> {
    Some(path.strip_prefix(root).ok()?.to_str()?.replace('\\', "/"))
}

fn walk(root: &Path, mut visit: impl FnMut(&Path, &str) -> bool) {
    let end = Instant::now() + Duration::from_secs(2);
    let mut directories = vec![root.to_path_buf()];
    let mut seen = 0usize;
    while let Some(dir) = directories.pop() {
        let Some(relative) = path_text(root, &dir) else {
            continue;
        };
        if !relative.is_empty() && workspace_path(root, "list_dir", &relative).is_err() {
            continue;
        }
        let Ok(entries) = fs::read_dir(dir) else {
            continue;
        };
        for entry in entries.flatten() {
            seen += 1;
            if seen > 5000 || Instant::now() >= end {
                return;
            }
            let path = entry.path();
            let Some(name) = path_text(root, &path) else {
                continue;
            };
            if safe_relative(&name).is_err() {
                continue;
            }
            let Ok(meta) = fs::symlink_metadata(&path) else {
                continue;
            };
            if is_link(&meta) {
                continue;
            }
            if meta.is_dir() {
                if entry
                    .file_name()
                    .to_str()
                    .is_some_and(|part| !part.starts_with('.') && !SKIP.contains(&part))
                {
                    directories.push(path);
                }
            } else if meta.is_file() && !visit(&path, &name) {
                return;
            }
        }
    }
}

pub fn files(root: &Path, query: &str) -> Vec<String> {
    let needle = query.to_lowercase();
    let mut paths = Vec::new();
    walk(root, |_, name| {
        if name.to_lowercase().contains(&needle) {
            paths.push(name.to_string());
        }
        paths.len() < 60
    });
    paths.sort();
    paths
}

pub fn search(root: &Path, query: &str) -> Result<String, String> {
    if query.trim().is_empty() || query.len() > 250 {
        return Err("Nhập từ khóa từ 1 đến 250 byte.".into());
    }
    let needle = query.to_lowercase();
    let mut matches = String::new();
    let mut files_read = 0;
    walk(root, |_, name| {
        if let Ok(path) = workspace_path(root, "read_file", name) {
            files_read += 1;
            if let Ok(text) = read_limited(&path, MAX_EDIT) {
                for (index, line) in text.lines().enumerate() {
                    if line.to_lowercase().contains(&needle) {
                        let excerpt = line.chars().take(250).collect::<String>();
                        matches.push_str(&format!("{name}:{}: {excerpt}\n", index + 1));
                        if matches.len() >= 10_000 {
                            return false;
                        }
                    }
                }
            }
        }
        files_read < 300
    });
    if matches.is_empty() {
        matches = "Không có kết quả trong phạm vi đã quét.".into();
    }
    Ok(matches)
}

fn original(root: &Path, name: &str) -> Result<(PathBuf, Option<String>), String> {
    safe_relative(name)?;
    let path = workspace_path(root, "write_file", name)?;
    match fs::symlink_metadata(&path) {
        Ok(meta) if meta.is_file() && !is_link(&meta) => {
            let value = read_limited(&path, MAX_EDIT)?;
            Ok((path, Some(value)))
        }
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok((path, None)),
        _ => Err("Đích phải là tệp thường trong workspace.".into()),
    }
}

pub struct Edit {
    pub name: String,
    base: Option<String>,
    body: String,
}

impl Edit {
    pub fn prepare(root: &Path, name: &str, body: &str) -> Result<Self, String> {
        if body.len() > MAX_EDIT || body.contains('\0') {
            return Err("Chỉ hỗ trợ Markdown và mã UTF-8 dưới 80 kB.".into());
        }
        let (_, base) = original(root, name)?;
        let mut body = body.to_string();
        if base
            .as_deref()
            .is_some_and(|text| text.contains("\r\n") && !text.replace("\r\n", "").contains('\n'))
        {
            body = body.replace("\r\n", "\n").replace('\n', "\r\n");
        }
        if body.len() > MAX_EDIT {
            return Err("Tệp sau khi chuẩn hóa xuống dòng vượt 80 kB.".into());
        }
        if base.as_deref() == Some(&body) {
            return Err("Tệp đã có đúng nội dung đề xuất.".into());
        }
        Ok(Self {
            name: name.to_string(),
            base,
            body,
        })
    }

    pub fn diff(&self) -> String {
        let base = self.base.as_deref().unwrap_or("").replace("\r\n", "\n");
        let body = self.body.replace("\r\n", "\n");
        let old = if self.base.is_some() {
            self.name.as_str()
        } else {
            "/dev/null"
        };
        let change = TextDiff::configure()
            .timeout(Duration::from_millis(250))
            .diff_lines(&base, &body)
            .unified_diff()
            .context_radius(3)
            .header(old, &self.name)
            .to_string();
        if change.is_empty() {
            format!("Tạo tệp trống {}\n", self.name)
        } else {
            change
        }
    }

    pub fn apply(self, root: &Path) -> Result<String, String> {
        let (path, before) = original(root, &self.name)?;
        if before != self.base {
            return Err("Tệp đã thay đổi. Hãy yêu cầu lại và duyệt diff mới.".into());
        }
        let parent = path.parent().ok_or("Không xác định được thư mục đích.")?;
        let temp = parent.join(format!(".open-harness-{}.tmp", Uuid::new_v4()));
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&temp)
            .map_err(|e| e.to_string())?;
        let result = (|| {
            file.write_all(self.body.as_bytes())
                .and_then(|_| file.sync_all())
                .map_err(|e| e.to_string())?;
            drop(file);
            let (latest, before) = original(root, &self.name)?;
            if latest != path || before != self.base {
                return Err("Tệp đã thay đổi. Hãy duyệt diff mới.".into());
            }
            if self.base.is_some() {
                fs::rename(&temp, &path).map_err(|e| format!("Không ghi được tệp: {e}"))?;
            } else {
                fs::hard_link(&temp, &path)
                    .map_err(|e| format!("Không tạo được tệp. Hãy kiểm tra lại đích: {e}"))?;
            }
            Ok(format!("Đã lưu {}", self.name))
        })();
        let _ = fs::remove_file(&temp);
        result
    }
}

pub fn paths_result(root: &Path, query: &str) -> String {
    json!({ "paths": files(root, query) }).to_string()
}

pub fn text_arg<'a>(args: &'a Value, field: &str) -> Result<&'a str, String> {
    args[field]
        .as_str()
        .ok_or_else(|| format!("Thiếu tham số {field}."))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn revision_and_new_file_approvals_are_safe() {
        let root = std::env::temp_dir().join(format!("oh-cli-edit-{}", Uuid::new_v4()));
        fs::create_dir(&root).unwrap();
        let root = root.canonicalize().unwrap();
        let new = Edit::prepare(&root, "mẫu.txt", "Nội dung mới\n").unwrap();
        assert!(new.diff().contains("+Nội dung mới"));
        new.apply(&root).unwrap();
        let edit = Edit::prepare(&root, "mẫu.txt", "đề xuất\n").unwrap();
        fs::write(root.join("mẫu.txt"), "chỉnh sửa ngoài").unwrap();
        assert!(edit.apply(&root).is_err());
        assert_eq!(
            fs::read_to_string(root.join("mẫu.txt")).unwrap(),
            "chỉnh sửa ngoài"
        );
        // Exercise replacing an existing file on Windows as well.
        Edit::prepare(&root, "mẫu.txt", "đã duyệt\n")
            .unwrap()
            .apply(&root)
            .unwrap();
        assert_eq!(
            fs::read_to_string(root.join("mẫu.txt")).unwrap(),
            "đã duyệt\n"
        );
        assert!(read(&root, "../private.md", 1, 1).is_err());
        assert!(read(&root, ".git/config", 1, 1).is_err());
        fs::remove_file(root.join("mẫu.txt")).unwrap();
        fs::remove_dir(root).unwrap();
    }
}
