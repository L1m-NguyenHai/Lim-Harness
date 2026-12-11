//! A Word (.docx) file from Markdown, so a model that only writes text can still make a formatted
//! document: headings, bold/italic/code, bullet and numbered lists, tables, quotes, code blocks
//! and rules.
use std::io::Write;

/// The .docx bytes of `markdown`.
pub fn docx_from_markdown(markdown: &str) -> Result<Vec<u8>, String> {
    let (body, numbered_lists) = body(markdown);
    let document = format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><w:body>{body}<w:sectPr><w:pgSz w:w="11906" w:h="16838"/><w:pgMar w:top="1440" w:right="1440" w:bottom="1440" w:left="1440" w:header="708" w:footer="708" w:gutter="0"/></w:sectPr></w:body></w:document>"#
    );
    let parts = [
        ("[Content_Types].xml", CONTENT_TYPES.to_string()),
        ("_rels/.rels", ROOT_RELS.to_string()),
        ("word/_rels/document.xml.rels", DOCUMENT_RELS.to_string()),
        ("word/document.xml", document),
        ("word/styles.xml", STYLES.to_string()),
        ("word/numbering.xml", numbering(numbered_lists)),
    ];
    let mut file = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    let options = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
    for (name, xml) in parts {
        file.start_file(name, options).map_err(|e| e.to_string())?;
        file.write_all(xml.as_bytes()).map_err(|e| e.to_string())?;
    }
    Ok(file.finish().map_err(|e| e.to_string())?.into_inner())
}

/// Lists numbered 2, 3, … each restart at 1; numId 1 is the bullet list.
fn numbering(numbered_lists: usize) -> String {
    let levels = |format: &str, texts: [&str; 3]| {
        texts.iter().enumerate().map(|(level, text)| format!(
            r#"<w:lvl w:ilvl="{level}"><w:start w:val="1"/><w:numFmt w:val="{format}"/><w:lvlText w:val="{text}"/><w:lvlJc w:val="left"/><w:pPr><w:ind w:left="{}" w:hanging="360"/></w:pPr></w:lvl>"#,
            720 * (level + 1)
        )).collect::<String>()
    };
    let mut xml = format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><w:numbering xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:abstractNum w:abstractNumId="0"><w:multiLevelType w:val="hybridMultilevel"/>{}</w:abstractNum><w:abstractNum w:abstractNumId="1"><w:multiLevelType w:val="hybridMultilevel"/>{}</w:abstractNum><w:num w:numId="1"><w:abstractNumId w:val="0"/></w:num>"#,
        levels("bullet", ["•", "◦", "▪"]),
        levels("decimal", ["%1.", "%2.", "%3."]),
    );
    for list in 0..numbered_lists {
        xml.push_str(&format!(r#"<w:num w:numId="{}"><w:abstractNumId w:val="1"/><w:lvlOverride w:ilvl="0"><w:startOverride w:val="1"/></w:lvlOverride></w:num>"#, list + 2));
    }
    xml.push_str("</w:numbering>");
    xml
}

/// document.xml body blocks, and how many numbered lists they hold.
fn body(markdown: &str) -> (String, usize) {
    let lines: Vec<&str> = markdown.lines().collect();
    let mut out = String::new();
    let mut numbered_lists = 0;
    let mut in_numbered_list = false;
    let mut last_was_table = false;
    let mut index = 0;
    while index < lines.len() {
        let line = lines[index].trim_end();
        let trimmed = line.trim_start();
        index += 1;
        last_was_table = false;
        if trimmed.starts_with("```") {
            while index < lines.len() && !lines[index].trim_start().starts_with("```") {
                out.push_str(&paragraph(Some("Code"), "", &runs_plain(lines[index])));
                index += 1;
            }
            index += 1; // closing fence
            in_numbered_list = false;
            continue;
        }
        if trimmed.is_empty() {
            continue;
        }
        if let Some((level, text)) = heading(trimmed) {
            out.push_str(&paragraph(Some(&format!("Heading{level}")), "", &runs(text)));
        } else if is_rule(trimmed) {
            out.push_str(r#"<w:p><w:pPr><w:pBdr><w:bottom w:val="single" w:sz="6" w:space="1" w:color="auto"/></w:pBdr></w:pPr></w:p>"#);
        } else if let Some(text) = trimmed.strip_prefix('>') {
            out.push_str(&paragraph(Some("Quote"), "", &runs(text.trim_start())));
        } else if trimmed.starts_with('|') && lines.get(index).is_some_and(|next| is_separator(next)) {
            let mut rows = vec![cells(trimmed)];
            index += 1; // separator
            while index < lines.len() && lines[index].trim_start().starts_with('|') {
                rows.push(cells(lines[index].trim()));
                index += 1;
            }
            out.push_str(&table(&rows));
            last_was_table = true;
        } else if let Some((ordered, text)) = list_item(trimmed) {
            let level = ((line.len() - trimmed.len()) / 2).min(2);
            let list = if ordered {
                if !in_numbered_list {
                    numbered_lists += 1;
                }
                numbered_lists + 1
            } else {
                1
            };
            if ordered {
                in_numbered_list = true;
            }
            let numbering = format!(r#"<w:numPr><w:ilvl w:val="{level}"/><w:numId w:val="{list}"/></w:numPr>"#);
            out.push_str(&paragraph(Some("ListParagraph"), &numbering, &runs(text)));
            continue;
        } else {
            out.push_str(&paragraph(None, "", &runs(trimmed)));
        }
        in_numbered_list = false;
    }
    // Word wants a paragraph after a table that ends the body.
    if last_was_table || out.is_empty() {
        out.push_str("<w:p/>");
    }
    (out, numbered_lists)
}

fn paragraph(style: Option<&str>, extra: &str, runs: &str) -> String {
    let style = style.map(|s| format!(r#"<w:pStyle w:val="{s}"/>"#)).unwrap_or_default();
    if style.is_empty() && extra.is_empty() {
        format!("<w:p>{runs}</w:p>")
    } else {
        format!("<w:p><w:pPr>{style}{extra}</w:pPr>{runs}</w:p>")
    }
}

fn heading(line: &str) -> Option<(usize, &str)> {
    let level = line.chars().take_while(|c| *c == '#').count();
    let text = line[level..].strip_prefix(' ')?;
    (1..=6).contains(&level).then_some((level, text.trim()))
}

fn is_rule(line: &str) -> bool {
    let compact: String = line.chars().filter(|c| !c.is_whitespace()).collect();
    compact.len() >= 3 && ['-', '*', '_'].iter().any(|mark| compact.chars().all(|c| c == *mark))
}

/// `- item`, `* item`, `+ item` or `1. item` / `1) item`; true when numbered.
fn list_item(line: &str) -> Option<(bool, &str)> {
    for bullet in ["- ", "* ", "+ "] {
        if let Some(text) = line.strip_prefix(bullet) {
            return Some((false, text.trim()));
        }
    }
    let digits = line.chars().take_while(char::is_ascii_digit).count();
    if digits == 0 || digits > 3 {
        return None;
    }
    let rest = &line[digits..];
    rest.strip_prefix(". ").or_else(|| rest.strip_prefix(") ")).map(|text| (true, text.trim()))
}

fn is_separator(line: &str) -> bool {
    let line = line.trim();
    line.starts_with('|') && line.contains('-') && line.chars().all(|c| matches!(c, '|' | '-' | ':' | ' '))
}

fn cells(line: &str) -> Vec<String> {
    let inner = line.trim().trim_start_matches('|');
    let inner = inner.strip_suffix('|').unwrap_or(inner);
    inner.split('|').map(|cell| cell.trim().to_string()).collect()
}

fn table(rows: &[Vec<String>]) -> String {
    let columns = rows.iter().map(Vec::len).max().unwrap_or(1);
    let mut xml = String::from(r#"<w:tbl><w:tblPr><w:tblStyle w:val="TableGrid"/><w:tblW w:w="5000" w:type="pct"/></w:tblPr><w:tblGrid>"#);
    for _ in 0..columns {
        xml.push_str(&format!(r#"<w:gridCol w:w="{}"/>"#, 9026 / columns));
    }
    xml.push_str("</w:tblGrid>");
    for (row_index, row) in rows.iter().enumerate() {
        xml.push_str(if row_index == 0 { "<w:tr><w:trPr><w:tblHeader/></w:trPr>" } else { "<w:tr>" });
        for column in 0..columns {
            let text = row.get(column).map(String::as_str).unwrap_or_default();
            let content = if row_index == 0 { runs(&format!("**{}**", text.trim_matches('*'))) } else { runs(text) };
            xml.push_str(&format!(r#"<w:tc><w:tcPr><w:tcW w:w="{}" w:type="dxa"/></w:tcPr><w:p>{content}</w:p></w:tc>"#, 9026 / columns));
        }
        xml.push_str("</w:tr>");
    }
    xml.push_str("</w:tbl>");
    xml
}

fn escape(text: &str) -> String {
    text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

fn run(text: &str, bold: bool, italic: bool, code: bool) -> String {
    if text.is_empty() {
        return String::new();
    }
    let mut properties = String::new();
    if code {
        properties.push_str(r#"<w:rFonts w:ascii="Consolas" w:hAnsi="Consolas"/>"#);
    }
    if bold {
        properties.push_str("<w:b/>");
    }
    if italic {
        properties.push_str("<w:i/>");
    }
    let properties = if properties.is_empty() { String::new() } else { format!("<w:rPr>{properties}</w:rPr>") };
    format!(r#"<w:r>{properties}<w:t xml:space="preserve">{}</w:t></w:r>"#, escape(text))
}

fn runs_plain(text: &str) -> String {
    run(text, false, false, false)
}

/// Runs of one line: **bold**, *italic* (or _italic_), ***both***, `code`, [text](url).
fn runs(text: &str) -> String {
    let chars: Vec<char> = text.chars().collect();
    let (mut bold, mut italic, mut code) = (false, false, false);
    let mut out = String::new();
    let mut buffer = String::new();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if c == '`' {
            out.push_str(&run(&buffer, bold, italic, code));
            buffer.clear();
            code = !code;
            i += 1;
            continue;
        }
        if code {
            buffer.push(c);
            i += 1;
            continue;
        }
        if c == '*' || (c == '_' && (i == 0 || !chars[i - 1].is_alphanumeric() || chars.get(i + 1).is_none_or(|n| !n.is_alphanumeric()))) {
            let count = chars[i..].iter().take_while(|m| **m == c).count();
            let before = i.checked_sub(1).map(|p| chars[p]);
            let after = chars.get(i + count).copied();
            // "5 * 3": a mark with spaces on both sides is just a character.
            if before.is_none_or(char::is_whitespace) && after.is_none_or(char::is_whitespace) {
                buffer.extend(std::iter::repeat_n(c, count));
                i += count;
                continue;
            }
            out.push_str(&run(&buffer, bold, italic, code));
            buffer.clear();
            match count {
                1 => italic = !italic,
                2 => bold = !bold,
                _ => {
                    bold = !bold;
                    italic = !italic;
                }
            }
            i += count;
            continue;
        }
        if c == '[' {
            if let Some(close) = chars[i..].iter().position(|m| *m == ']').map(|p| p + i) {
                if chars.get(close + 1) == Some(&'(') {
                    if let Some(end) = chars[close..].iter().position(|m| *m == ')').map(|p| p + close) {
                        let label: String = chars[i + 1..close].iter().collect();
                        let url: String = chars[close + 2..end].iter().collect();
                        buffer.push_str(&format!("{label} ({url})"));
                        i = end + 1;
                        continue;
                    }
                }
            }
        }
        buffer.push(c);
        i += 1;
    }
    out.push_str(&run(&buffer, bold, italic, code));
    out
}

const CONTENT_TYPES: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/word/document.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/><Override PartName="/word/styles.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.styles+xml"/><Override PartName="/word/numbering.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.numbering+xml"/></Types>"#;

const ROOT_RELS: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="word/document.xml"/></Relationships>"#;

const DOCUMENT_RELS: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/styles" Target="styles.xml"/><Relationship Id="rId2" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/numbering" Target="numbering.xml"/></Relationships>"#;

const STYLES: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><w:styles xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:docDefaults><w:rPrDefault><w:rPr><w:rFonts w:ascii="Calibri" w:hAnsi="Calibri" w:eastAsia="Calibri" w:cs="Calibri"/><w:sz w:val="24"/><w:szCs w:val="24"/><w:lang w:val="vi-VN"/></w:rPr></w:rPrDefault><w:pPrDefault><w:pPr><w:spacing w:after="120" w:line="276" w:lineRule="auto"/></w:pPr></w:pPrDefault></w:docDefaults><w:style w:type="paragraph" w:default="1" w:styleId="Normal"><w:name w:val="Normal"/><w:qFormat/></w:style><w:style w:type="paragraph" w:styleId="Heading1"><w:name w:val="heading 1"/><w:basedOn w:val="Normal"/><w:next w:val="Normal"/><w:qFormat/><w:pPr><w:keepNext/><w:spacing w:before="360" w:after="120"/><w:outlineLvl w:val="0"/></w:pPr><w:rPr><w:b/><w:color w:val="1F3864"/><w:sz w:val="36"/><w:szCs w:val="36"/></w:rPr></w:style><w:style w:type="paragraph" w:styleId="Heading2"><w:name w:val="heading 2"/><w:basedOn w:val="Normal"/><w:next w:val="Normal"/><w:qFormat/><w:pPr><w:keepNext/><w:spacing w:before="240" w:after="80"/><w:outlineLvl w:val="1"/></w:pPr><w:rPr><w:b/><w:color w:val="2F5496"/><w:sz w:val="30"/><w:szCs w:val="30"/></w:rPr></w:style><w:style w:type="paragraph" w:styleId="Heading3"><w:name w:val="heading 3"/><w:basedOn w:val="Normal"/><w:next w:val="Normal"/><w:qFormat/><w:pPr><w:keepNext/><w:spacing w:before="200" w:after="60"/><w:outlineLvl w:val="2"/></w:pPr><w:rPr><w:b/><w:color w:val="2F5496"/><w:sz w:val="26"/><w:szCs w:val="26"/></w:rPr></w:style><w:style w:type="paragraph" w:styleId="Heading4"><w:name w:val="heading 4"/><w:basedOn w:val="Normal"/><w:next w:val="Normal"/><w:qFormat/><w:pPr><w:keepNext/><w:outlineLvl w:val="3"/></w:pPr><w:rPr><w:b/><w:i/></w:rPr></w:style><w:style w:type="paragraph" w:styleId="Heading5"><w:name w:val="heading 5"/><w:basedOn w:val="Normal"/><w:next w:val="Normal"/><w:qFormat/><w:pPr><w:keepNext/><w:outlineLvl w:val="4"/></w:pPr><w:rPr><w:b/></w:rPr></w:style><w:style w:type="paragraph" w:styleId="Heading6"><w:name w:val="heading 6"/><w:basedOn w:val="Normal"/><w:next w:val="Normal"/><w:qFormat/><w:pPr><w:keepNext/><w:outlineLvl w:val="5"/></w:pPr><w:rPr><w:i/></w:rPr></w:style><w:style w:type="paragraph" w:styleId="ListParagraph"><w:name w:val="List Paragraph"/><w:basedOn w:val="Normal"/><w:qFormat/><w:pPr><w:spacing w:after="60"/><w:ind w:left="720"/></w:pPr></w:style><w:style w:type="paragraph" w:styleId="Quote"><w:name w:val="Quote"/><w:basedOn w:val="Normal"/><w:qFormat/><w:pPr><w:pBdr><w:left w:val="single" w:sz="18" w:space="8" w:color="A5A5A5"/></w:pBdr><w:ind w:left="576"/></w:pPr><w:rPr><w:i/><w:color w:val="595959"/></w:rPr></w:style><w:style w:type="paragraph" w:styleId="Code"><w:name w:val="Code"/><w:basedOn w:val="Normal"/><w:pPr><w:shd w:val="clear" w:color="auto" w:fill="F2F2F2"/><w:spacing w:after="0" w:line="240" w:lineRule="auto"/></w:pPr><w:rPr><w:rFonts w:ascii="Consolas" w:hAnsi="Consolas"/><w:sz w:val="20"/><w:szCs w:val="20"/></w:rPr></w:style><w:style w:type="table" w:default="1" w:styleId="TableNormal"><w:name w:val="Normal Table"/><w:tblPr><w:tblInd w:w="0" w:type="dxa"/><w:tblCellMar><w:top w:w="0" w:type="dxa"/><w:left w:w="108" w:type="dxa"/><w:bottom w:w="0" w:type="dxa"/><w:right w:w="108" w:type="dxa"/></w:tblCellMar></w:tblPr></w:style><w:style w:type="table" w:styleId="TableGrid"><w:name w:val="Table Grid"/><w:basedOn w:val="TableNormal"/><w:pPr><w:spacing w:after="0"/></w:pPr><w:tblPr><w:tblBorders><w:top w:val="single" w:sz="4" w:space="0" w:color="auto"/><w:left w:val="single" w:sz="4" w:space="0" w:color="auto"/><w:bottom w:val="single" w:sz="4" w:space="0" w:color="auto"/><w:right w:val="single" w:sz="4" w:space="0" w:color="auto"/><w:insideH w:val="single" w:sz="4" w:space="0" w:color="auto"/><w:insideV w:val="single" w:sz="4" w:space="0" w:color="auto"/></w:tblBorders></w:tblPr></w:style></w:styles>"#;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::document::{extract_text, Document};
    use std::io::Read;

    fn part(docx: &[u8], name: &str) -> String {
        let mut archive = zip::ZipArchive::new(std::io::Cursor::new(docx)).unwrap();
        let mut text = String::new();
        archive.by_name(name).unwrap().read_to_string(&mut text).unwrap();
        text
    }

    fn well_formed(xml: &str) {
        let mut reader = quick_xml::Reader::from_str(xml);
        reader.config_mut().check_end_names = true;
        loop {
            match reader.read_event() {
                Ok(quick_xml::events::Event::Eof) => break,
                Ok(_) => {}
                Err(error) => panic!("{error}: {xml}"),
            }
        }
    }

    #[test]
    fn every_part_of_the_package_is_present_and_well_formed() {
        let docx = docx_from_markdown("# Mèo\n\nXin chào").unwrap();
        for name in ["[Content_Types].xml", "_rels/.rels", "word/document.xml", "word/_rels/document.xml.rels", "word/styles.xml", "word/numbering.xml"] {
            well_formed(&part(&docx, name));
        }
    }

    #[test]
    fn headings_and_inline_styles_become_word_formatting() {
        let docx = docx_from_markdown("# Con mèo\n\n## Ngoại hình\n\nLông **vằn** và mắt *xanh*, ***rất*** đẹp với `mã`.").unwrap();
        let xml = part(&docx, "word/document.xml");
        assert!(xml.contains(r#"<w:pStyle w:val="Heading1"/>"#) && xml.contains(r#"<w:pStyle w:val="Heading2"/>"#));
        assert!(xml.contains(r#"<w:rPr><w:b/></w:rPr><w:t xml:space="preserve">vằn</w:t>"#), "{xml}");
        assert!(xml.contains(r#"<w:rPr><w:i/></w:rPr><w:t xml:space="preserve">xanh</w:t>"#), "{xml}");
        assert!(xml.contains(r#"<w:rPr><w:b/><w:i/></w:rPr><w:t xml:space="preserve">rất</w:t>"#), "{xml}");
        assert!(xml.contains(r#"<w:rFonts w:ascii="Consolas" w:hAnsi="Consolas"/></w:rPr><w:t xml:space="preserve">mã</w:t>"#), "{xml}");
        assert_eq!(extract_text(Document::Docx, &docx).unwrap(), "Con mèo\nNgoại hình\nLông vằn và mắt xanh, rất đẹp với mã.");
    }

    #[test]
    fn lists_are_word_lists_and_each_numbered_list_starts_at_one() {
        let docx = docx_from_markdown("- một\n  - con\n* hai\n\n1. a\n2. b\n\nĐoạn\n\n1. c").unwrap();
        let xml = part(&docx, "word/document.xml");
        assert!(xml.contains(r#"<w:numPr><w:ilvl w:val="1"/><w:numId w:val="1"/></w:numPr>"#), "{xml}");
        assert!(xml.contains(r#"<w:numId w:val="2"/>"#) && xml.contains(r#"<w:numId w:val="3"/>"#), "{xml}");
        let numbering = part(&docx, "word/numbering.xml");
        assert!(numbering.contains(r#"<w:num w:numId="3"><w:abstractNumId w:val="1"/><w:lvlOverride w:ilvl="0"><w:startOverride w:val="1"/></w:lvlOverride></w:num>"#), "{numbering}");
        assert_eq!(extract_text(Document::Docx, &docx).unwrap(), "một\ncon\nhai\na\nb\nĐoạn\nc");
    }

    #[test]
    fn tables_have_a_header_row_and_borders() {
        let docx = docx_from_markdown("| Đặc điểm | Mô tả |\n|---|:---:|\n| Lông | **vằn** |\n| Mắt | xanh |").unwrap();
        let xml = part(&docx, "word/document.xml");
        assert!(xml.contains("<w:tbl>") && xml.contains(r#"<w:tblStyle w:val="TableGrid"/>"#) && xml.contains("<w:tblHeader/>"), "{xml}");
        assert!(part(&docx, "word/styles.xml").contains("<w:tblBorders>"));
        assert_eq!(extract_text(Document::Docx, &docx).unwrap(), "Đặc điểm\nMô tả\nLông\nvằn\nMắt\nxanh");
    }

    #[test]
    fn quotes_code_blocks_and_rules() {
        let docx = docx_from_markdown("> Một câu trích\n\n```rust\nfn main() {}\n```\n\n---\n\nHết").unwrap();
        let xml = part(&docx, "word/document.xml");
        assert!(xml.contains(r#"<w:pStyle w:val="Quote"/>"#) && xml.contains(r#"<w:pStyle w:val="Code"/>"#) && xml.contains("<w:pBdr>"), "{xml}");
        assert_eq!(extract_text(Document::Docx, &docx).unwrap(), "Một câu trích\nfn main() {}\n\nHết");
    }

    #[test]
    fn special_characters_are_escaped() {
        let docx = docx_from_markdown("Giá < 5 & > 2 \"đẹp\" 'xinh'").unwrap();
        assert_eq!(extract_text(Document::Docx, &docx).unwrap(), "Giá < 5 & > 2 \"đẹp\" 'xinh'");
    }

    #[test]
    fn a_lone_star_between_spaces_is_kept() {
        let docx = docx_from_markdown("5 * 3 = 15").unwrap();
        assert_eq!(extract_text(Document::Docx, &docx).unwrap(), "5 * 3 = 15");
    }
}
