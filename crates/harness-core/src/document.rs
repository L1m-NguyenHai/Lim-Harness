//! Plain text out of PDF and Word (.docx) files, for read_file and chat attachments.

/// Document formats whose text Lim can pull out.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Document {
    Pdf,
    Docx,
}

/// Largest PDF/DOCX file Lim opens (raw bytes on disk).
pub const MAX_DOCUMENT_BYTES: u64 = 20_000_000;

impl Document {
    /// The format named by a file's extension, if Lim can read it.
    pub fn from_name(name: &str) -> Option<Self> {
        let (_, extension) = name.rsplit_once('.')?;
        match extension.to_ascii_lowercase().as_str() {
            "pdf" => Some(Self::Pdf),
            "docx" => Some(Self::Docx),
            _ => None,
        }
    }
}

/// The text of a document, paragraphs on their own lines.
pub fn extract_text(kind: Document, bytes: &[u8]) -> Result<String, String> {
    let text = match kind {
        Document::Pdf => pdf_text(bytes)?,
        Document::Docx => docx_text(bytes)?,
    };
    let text = tidy(&text);
    if text.is_empty() {
        return Err(match kind {
            Document::Pdf => "PDF không có lớp chữ để đọc (có thể là ảnh scan).".into(),
            Document::Docx => "Tệp DOCX không có chữ.".into(),
        });
    }
    Ok(text)
}

fn pdf_text(bytes: &[u8]) -> Result<String, String> {
    // pdf-extract panics on some malformed files; a broken PDF must not take the app down.
    match std::panic::catch_unwind(|| pdf_extract::extract_text_from_mem(bytes)) {
        Ok(Ok(text)) => Ok(text),
        Ok(Err(error)) => Err(format!("Không đọc được PDF: {error}")),
        Err(_) => Err("Không đọc được PDF: tệp hỏng hoặc dùng định dạng chưa hỗ trợ.".into()),
    }
}

/// word/document.xml larger than this (uncompressed) is refused, so a zip bomb cannot fill memory.
const MAX_DOCX_XML: u64 = 64_000_000;

fn docx_text(bytes: &[u8]) -> Result<String, String> {
    use quick_xml::events::Event;
    use std::io::Read;
    let broken = |error: &dyn std::fmt::Display| format!("Không đọc được DOCX: {error}");
    let mut archive = zip::ZipArchive::new(std::io::Cursor::new(bytes)).map_err(|e| broken(&e))?;
    let entry = archive.by_name("word/document.xml").map_err(|e| broken(&e))?;
    if entry.size() > MAX_DOCX_XML {
        return Err("Tệp DOCX quá lớn để đọc.".into());
    }
    let mut xml = String::new();
    entry.take(MAX_DOCX_XML).read_to_string(&mut xml).map_err(|e| broken(&e))?;

    let mut reader = quick_xml::Reader::from_str(&xml);
    let mut out = String::new();
    let mut in_text = false;
    loop {
        match reader.read_event().map_err(|e| broken(&e))? {
            Event::Start(tag) if tag.local_name().as_ref() == "t" => in_text = true,
            Event::End(tag) => match tag.local_name().as_ref() {
                "t" => in_text = false,
                "p" => out.push('\n'),
                _ => {}
            },
            Event::Empty(tag) | Event::Start(tag) => match tag.local_name().as_ref() {
                "tab" => out.push('\t'),
                "br" | "cr" => out.push('\n'),
                _ => {}
            },
            Event::Text(text) if in_text => out.push_str(&text.xml_content(quick_xml::XmlVersion::Implicit1_0)),
            Event::GeneralRef(reference) if in_text => {
                let name = reference.xml_content(quick_xml::XmlVersion::Implicit1_0);
                let character = match reference.resolve_char_ref().ok().flatten() {
                    Some(character) => Some(character),
                    None => match name.as_ref() { "amp" => Some('&'), "lt" => Some('<'), "gt" => Some('>'), "quot" => Some('"'), "apos" => Some('\''), _ => None },
                };
                out.extend(character);
            }
            Event::Eof => break,
            _ => {}
        }
    }
    Ok(out)
}

/// Trailing spaces off every line, at most one blank line in a row, no blank lines at the ends.
fn tidy(text: &str) -> String {
    let mut out = String::new();
    let mut blank = 0;
    for line in text.lines().map(str::trim_end) {
        if line.trim().is_empty() {
            blank += 1;
            continue;
        }
        if !out.is_empty() {
            out.push_str(if blank > 0 { "\n\n" } else { "\n" });
        }
        blank = 0;
        out.push_str(line);
    }
    out
}

/// A one-page PDF whose page draws `content` (a content stream) with Helvetica as /F1.
#[doc(hidden)]
pub fn sample_pdf(content: &str) -> Vec<u8> {
    let objects = [
        "<< /Type /Catalog /Pages 2 0 R >>".to_string(),
        "<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_string(),
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Contents 4 0 R /Resources << /Font << /F1 5 0 R >> >> >>".to_string(),
        format!("<< /Length {} >>\nstream\n{content}\nendstream", content.len()),
        "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica /Encoding /WinAnsiEncoding >>".to_string(),
    ];
    let mut out = b"%PDF-1.4\n".to_vec();
    let mut offsets = Vec::new();
    for (index, object) in objects.iter().enumerate() {
        offsets.push(out.len());
        out.extend(format!("{} 0 obj\n{object}\nendobj\n", index + 1).bytes());
    }
    let xref = out.len();
    out.extend(format!("xref\n0 {}\n0000000000 65535 f \n", objects.len() + 1).bytes());
    for offset in offsets {
        out.extend(format!("{offset:010} 00000 n \n").bytes());
    }
    out.extend(format!("trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n", objects.len() + 1).bytes());
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn docx(body: &str) -> Vec<u8> {
        let mut file = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
        let options = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
        file.start_file("word/document.xml", options).unwrap();
        write!(file, r#"<?xml version="1.0" encoding="UTF-8"?><w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body>{body}</w:body></w:document>"#).unwrap();
        file.finish().unwrap().into_inner()
    }

    #[test]
    fn formats_come_from_the_extension() {
        assert_eq!(Document::from_name("Báo cáo.PDF"), Some(Document::Pdf));
        assert_eq!(Document::from_name("docs/ke-hoach.docx"), Some(Document::Docx));
        assert_eq!(Document::from_name("ghi-chu.txt"), None);
        assert_eq!(Document::from_name("cu.doc"), None);
        assert_eq!(Document::from_name("pdf"), None);
    }

    #[test]
    fn word_paragraphs_tabs_and_breaks_become_lines() {
        let body = r#"<w:p><w:r><w:t>Xin chào</w:t></w:r><w:r><w:t xml:space="preserve"> Lim &amp; bạn</w:t></w:r></w:p><w:p><w:r><w:t>Cột 1</w:t><w:tab/><w:t>Cột 2</w:t><w:br/><w:t>Dòng sau</w:t></w:r></w:p>"#;
        assert_eq!(extract_text(Document::Docx, &docx(body)).unwrap(), "Xin chào Lim & bạn\nCột 1\tCột 2\nDòng sau");
    }

    #[test]
    fn word_tables_keep_one_cell_per_line() {
        let body = "<w:tbl><w:tr><w:tc><w:p><w:r><w:t>A</w:t></w:r></w:p></w:tc><w:tc><w:p><w:r><w:t>B</w:t></w:r></w:p></w:tc></w:tr></w:tbl><w:p><w:r><w:t>Hết</w:t></w:r></w:p>";
        assert_eq!(extract_text(Document::Docx, &docx(body)).unwrap(), "A\nB\nHết");
    }

    #[test]
    fn a_broken_word_file_says_so() {
        let error = extract_text(Document::Docx, b"not a zip").unwrap_err();
        assert!(error.contains("DOCX"), "{error}");
    }

    #[test]
    fn pdf_text_is_read() {
        let text = extract_text(Document::Pdf, &sample_pdf("BT /F1 24 Tf 72 700 Td (Hello PDF) Tj ET")).unwrap();
        assert_eq!(text, "Hello PDF");
    }

    #[test]
    fn a_pdf_without_text_says_it_may_be_scanned() {
        let error = extract_text(Document::Pdf, &sample_pdf("0 0 m 10 10 l S")).unwrap_err();
        assert!(error.contains("ảnh scan"), "{error}");
    }

    #[test]
    fn a_broken_pdf_says_so() {
        let error = extract_text(Document::Pdf, b"%PDF-1.4 garbage").unwrap_err();
        assert!(error.contains("PDF"), "{error}");
    }
}
