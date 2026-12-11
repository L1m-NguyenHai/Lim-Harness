//! The text of a PDF/Word file attached in the chat composer.
use harness_core::document::{self, Document};

/// Body: the file's bytes. Header `x-document-kind`: "pdf" or "docx".
#[tauri::command]
pub async fn extract_document(request: tauri::ipc::Request<'_>) -> Result<String, String> {
    let tauri::ipc::InvokeBody::Raw(bytes) = request.body() else {
        return Err("Thiếu nội dung tệp.".into());
    };
    let kind = request.headers().get("x-document-kind").and_then(|value| value.to_str().ok()).unwrap_or_default().to_string();
    let bytes = bytes.clone();
    tauri::async_runtime::spawn_blocking(move || document_text(&kind, &bytes)).await.map_err(|e| e.to_string())?
}

fn document_text(kind: &str, bytes: &[u8]) -> Result<String, String> {
    let kind = Document::from_name(&format!("tệp.{kind}")).ok_or("Chỉ trích được chữ từ tệp .pdf và .docx.")?;
    if bytes.len() as u64 > document::MAX_DOCUMENT_BYTES {
        return Err(format!("Tệp lớn hơn {} MB.", document::MAX_DOCUMENT_BYTES / 1_000_000));
    }
    document::extract_text(kind, bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pdf_attachments_give_their_text() {
        let pdf = document::sample_pdf("BT /F1 24 Tf 72 700 Td (Hello PDF) Tj ET");
        assert_eq!(document_text("pdf", &pdf).unwrap(), "Hello PDF");
    }

    #[test]
    fn other_kinds_are_refused() {
        let error = document_text("exe", b"MZ").unwrap_err();
        assert!(error.contains(".pdf") && error.contains(".docx"), "{error}");
    }

    #[test]
    fn files_over_the_limit_are_refused() {
        let big = vec![0u8; document::MAX_DOCUMENT_BYTES as usize + 1];
        let error = document_text("pdf", &big).unwrap_err();
        assert!(error.contains("20 MB"), "{error}");
    }
}
