//! list_dir, read_file, write_file, delete_file: only inside the session's workspace folder.
use super::*;
use crate::agent::{arg, workspace_path};
use harness_core::workspace::is_link;
use serde_json::Value;
use std::{fs, io, path::Path};

pub(crate) struct Files(pub &'static str);

impl Tool for Files {
    fn name(&self) -> &'static str { self.0 }
    fn spec(&self) -> Value {
        match self.0 {
            "list_dir" => function("list_dir", "Liệt kê tệp và thư mục trong một thư mục trên máy người dùng.", json!({"path":{"type":"string","description":"Đường dẫn tương đối; để trống là thư mục làm việc"}}), &[]),
            "read_file" => function("read_file", "Đọc tệp trong thư mục làm việc: tệp chữ, mã nguồn, PDF hoặc Word (.docx).", json!({"path":{"type":"string","description":"Đường dẫn tệp"},"offset":{"type":"integer","description":"Dòng bắt đầu (từ 1), để đọc tiếp tệp dài"},"limit":{"type":"integer","description":"Số dòng cần đọc"}}), &["path"]),
            "write_file" => function("write_file", "Ghi nội dung văn bản vào một tệp trên máy người dùng (cần người dùng cho phép). Tệp .docx: viết content bằng Markdown (# tiêu đề, **đậm**, *nghiêng*, danh sách, bảng), Lim tự tạo tệp Word đúng định dạng.", json!({"path":{"type":"string"},"content":{"type":"string"}}), &["path", "content"]),
            _ => function("delete_file", "Xoá một tệp trong thư mục làm việc (cần người dùng cho phép).", json!({"path":{"type":"string"}}), &["path"]),
        }
    }
    fn title(&self, args: &Value) -> String {
        let verb = match self.0 { "list_dir" => "Xem thư mục", "read_file" => "Đọc tệp", "write_file" => "Ghi tệp", _ => "Xoá tệp" };
        format!("{verb}: {}", arg(args, "path"))
    }
    fn permission(&self, _args: &Value) -> &'static str {
        if matches!(self.0, "write_file" | "delete_file") { "edit" } else { "read" }
    }
    fn resource(&self, args: &Value) -> String { arg(args, "path").to_string() }
    fn offered(&self, agent: &str, _web: bool, workspace: bool) -> bool {
        agent != "chat" && workspace
    }
    fn in_workspace(&self) -> bool {
        true
    }
    fn run<'a>(&'a self, args: &'a Value, ctx: &'a ToolContext<'a>) -> ToolFuture<'a> {
        Box::pin(async move {
            let file = workspace_path(ctx.workspace.ok_or("Chọn thư mục làm việc trong Cài đặt.")?, self.0, arg(args, "path"))?;
            let text = match self.0 {
                "list_dir" => list_dir(&file)?,
                "read_file" if ctx.agent == "code" => read_lines(&file, args["offset"].as_u64().unwrap_or(1), args["limit"].as_u64().unwrap_or(400), ctx.cap)?,
                "read_file" => read_file(&file)?,
                "write_file" => write_file(&file, args["content"].as_str().ok_or("Thiếu nội dung tệp.")?)?,
                _ => {
                    fs::remove_file(&file).map_err(|e| format!("Không xoá được {}: {e}", file.display()))?;
                    format!("Đã xoá {}", file.display())
                }
            };
            // Code steps name files relative to the project folder.
            let text = match ctx.workspace { Some(root) if ctx.agent == "code" => crate::agent::relative_header(root, &text), _ => text };
            Ok(crate::agent::truncate(&text, ctx.cap))
        })
    }
}

pub(crate) fn list_dir(dir: &Path) -> Result<String, String> {
    let mut entries: Vec<String> = fs::read_dir(dir)
        .map_err(|e| format!("Không mở được thư mục {}: {e}", dir.display()))?
        .filter_map(Result::ok)
        .take(300)
        .filter_map(|entry| {
            let metadata = fs::symlink_metadata(entry.path()).ok()?;
            if is_link(&metadata) { return None; }
            let name = entry.file_name().to_string_lossy().to_string();
            Some(if metadata.is_dir() { format!("[thư mục] {name}") } else { format!("{name} ({} byte)", metadata.len()) })
        })
        .collect();
    entries.sort();
    Ok(format!("{} ({} mục):\n{}", dir.display(), entries.len(), entries.join("\n")))
}

/// A text file, or the text of a PDF/Word file.
pub(crate) fn read_file(file: &Path) -> Result<String, String> {
    use harness_core::document::{self, Document};
    use io::Read;
    let name = file.file_name().map(|name| name.to_string_lossy()).unwrap_or_default();
    let kind = Document::from_name(&name);
    let limit = if kind.is_some() { document::MAX_DOCUMENT_BYTES } else { 1_000_000 };
    let mut bytes = Vec::new();
    fs::File::open(file).and_then(|file| file.take(limit + 1).read_to_end(&mut bytes))
        .map_err(|e| format!("Không đọc được {}: {e}", file.display()))?;
    if bytes.len() as u64 > limit {
        return Err(format!("Tệp lớn hơn {} MB", limit / 1_000_000));
    }
    let text = match kind {
        Some(kind) => document::extract_text(kind, &bytes)?,
        None => String::from_utf8(bytes)
            .map_err(|_| "Tệp không phải văn bản UTF-8. read_file đọc được tệp chữ (.txt, .md, .csv, mã nguồn…), .pdf và .docx.")?,
    };
    Ok(format!("Nội dung {}:\n{text}", file.display()))
}

/// Lines `offset`.. of a text file with their numbers (code agent), within `cap` bytes, saying
/// where to continue.
pub(crate) fn read_lines(file: &Path, offset: u64, limit: u64, cap: usize) -> Result<String, String> {
    let text = read_file(file)?;
    let body = text.split_once('\n').map_or("", |(_, body)| body);
    let lines: Vec<&str> = body.lines().collect();
    let total = lines.len();
    if total == 0 {
        return Ok(format!("{} (tệp trống)", file.display()));
    }
    let start = (offset.max(1) as usize).min(total + 1);
    if start > total {
        return Err(format!("Tệp chỉ có {total} dòng."));
    }
    let mut shown = Vec::new();
    let mut size = 0;
    for (index, line) in lines.iter().enumerate().skip(start - 1).take(limit.max(1) as usize) {
        let numbered = format!("{}│ {line}", index + 1);
        if size + numbered.len() > cap.saturating_sub(300) && !shown.is_empty() {
            break;
        }
        size += numbered.len() + 1;
        shown.push(numbered);
    }
    let end = start + shown.len() - 1;
    let mut out = format!("{} (dòng {start}–{end} / {total})\n{}", file.display(), shown.join("\n"));
    if end < total {
        out.push_str(&format!("\n… còn {} dòng, đọc tiếp với offset={}", total - end, end + 1));
    }
    Ok(out)
}

pub(crate) fn write_file(file: &Path, content: &str) -> Result<String, String> {
    use harness_core::document::Document;
    let name = file.file_name().map(|name| name.to_string_lossy()).unwrap_or_default();
    match Document::from_name(&name) {
        // Markdown in, a real Word file out: a model that only writes text can still make one.
        Some(Document::Docx) => {
            let bytes = harness_core::word::docx_from_markdown(content)?;
            write_bytes(file, &bytes)?;
            Ok(format!("Đã tạo tệp Word {} ({} byte) từ nội dung Markdown", file.display(), bytes.len()))
        }
        Some(Document::Pdf) => Err("Lim chưa tạo được tệp PDF. Hãy tạo tệp .docx (viết nội dung bằng Markdown) hoặc .md thay thế.".into()),
        None => {
            write_bytes(file, content.as_bytes())?;
            Ok(format!("Đã ghi {} byte vào {}", content.len(), file.display()))
        }
    }
}

fn write_bytes(file: &Path, content: &[u8]) -> Result<(), String> {
    use io::Write;
    let temporary = file.with_file_name(format!(".open-harness-{}.tmp", uuid::Uuid::new_v4()));
    let mut output = fs::OpenOptions::new().create_new(true).write(true).open(&temporary)
        .map_err(|e| format!("Không chuẩn bị được nội dung ghi: {e}"))?;
    let ready = output.write_all(content);
    drop(output);
    if let Err(error) = ready.and_then(|_| fs::rename(&temporary, file)) {
        let _ = fs::remove_file(&temporary);
        return Err(format!("Không ghi được {}: {error}", file.display()));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn folder() -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("lim-files-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn pdf_files_are_read_as_text() {
        let dir = folder();
        let file = dir.join("Báo cáo.pdf");
        fs::write(&file, harness_core::document::sample_pdf("BT /F1 24 Tf 72 700 Td (Hello PDF) Tj ET")).unwrap();
        let text = read_file(&file).unwrap();
        assert!(text.starts_with("Nội dung "), "{text}");
        assert!(text.ends_with(":\nHello PDF"), "{text}");
        assert_eq!(read_lines(&file, 1, 400, 16_000).unwrap(), format!("{} (dòng 1–1 / 1)\n1│ Hello PDF", file.display()));
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn markdown_written_to_a_docx_becomes_a_word_file() {
        let dir = folder();
        let file = dir.join("mô tả con mèo.docx");
        let said = write_file(&file, "# Con mèo\n\nLông **vằn**.\n\n- Tai dựng").unwrap();
        assert!(said.contains("Word"), "{said}");
        assert!(fs::read(&file).unwrap().starts_with(b"PK"));
        assert!(read_file(&file).unwrap().ends_with(":\nCon mèo\nLông vằn.\nTai dựng"));
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn pdf_files_are_not_written_as_text() {
        let dir = folder();
        let error = write_file(&dir.join("bao-cao.pdf"), "# Báo cáo").unwrap_err();
        assert!(error.contains(".docx"), "{error}");
        assert!(!dir.join("bao-cao.pdf").exists());
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn other_binary_files_name_what_can_be_read() {
        let dir = folder();
        let file = dir.join("anh.bin");
        fs::write(&file, [0xff, 0xfe, 0x00, 0x81]).unwrap();
        let error = read_file(&file).unwrap_err();
        assert!(error.contains(".pdf") && error.contains(".docx"), "{error}");
        let _ = fs::remove_dir_all(dir);
    }
}
