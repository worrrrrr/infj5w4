//! Document preview extraction for PDF and Office files (docx / xlsx / pptx).
//! Text is extracted inside the workspace root (same confinement as the files
//! backend) and returned as bounded plain text for the Docs panel.

use crate::files;
use serde_json::{Value, json};
use std::io::{Cursor, Read};
use std::path::Path;
use wor_interface::BackendError;
use wor_model::Task;

pub const DOCUMENT_PREVIEW_CAPABILITY: &str = "document.preview";

const MAX_DOCUMENT_BYTES: u64 = 20 * 1024 * 1024;
const DEFAULT_MAX_CHARS: usize = 60_000;
const MAX_CHARS_LIMIT: usize = 500_000;

fn decode_entities(text: &str) -> String {
    text.replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
        .replace("&amp;", "&")
}

/// Walk XML linearly, collecting text inside `text_tags` and inserting
/// separators at closing `break_tags` / `tab_tags`.
fn extract_xml_text(
    xml: &str,
    text_tags: &[&str],
    break_tags: &[&str],
    tab_tags: &[&str],
) -> String {
    let mut out = String::new();
    let mut index = 0usize;
    while index < xml.len() {
        let Some(lt_rel) = xml[index..].find('<') else {
            break;
        };
        let start = index + lt_rel;
        let Some(gt_rel) = xml[start..].find('>') else {
            break;
        };
        let tag_end = start + gt_rel;
        let raw_tag = &xml[start + 1..tag_end];
        let closing = raw_tag.starts_with('/');
        let name = raw_tag
            .trim_start_matches('/')
            .split(|ch: char| ch.is_whitespace() || ch == '/')
            .next()
            .unwrap_or("");
        if closing && break_tags.contains(&name) {
            out.push('\n');
        } else if closing && tab_tags.contains(&name) {
            out.push('\t');
        } else if !closing && text_tags.contains(&name) && !raw_tag.ends_with('/') {
            let content_start = tag_end + 1;
            let closing_tag = format!("</{name}>");
            if let Some(end_rel) = xml[content_start..].find(&closing_tag) {
                let content = &xml[content_start..content_start + end_rel];
                out.push_str(&decode_entities(content));
                index = content_start + end_rel + closing_tag.len();
                continue;
            }
        }
        index = tag_end + 1;
    }
    out
}

fn zip_matching_names(bytes: &[u8], prefix: &str, suffix: &str) -> Result<Vec<String>, String> {
    let mut archive = zip::ZipArchive::new(Cursor::new(bytes))
        .map_err(|err| format!("invalid Office/ZIP document: {err}"))?;
    let mut names = Vec::new();
    for index in 0..archive.len() {
        if let Ok(file) = archive.by_index(index) {
            let name = file.name().to_string();
            if name.starts_with(prefix) && name.ends_with(suffix) {
                names.push(name);
            }
        }
    }
    names.sort();
    Ok(names)
}

fn read_zip_entry(bytes: &[u8], name: &str) -> Result<Option<String>, String> {
    let mut archive = zip::ZipArchive::new(Cursor::new(bytes))
        .map_err(|err| format!("invalid Office/ZIP document: {err}"))?;
    match archive.by_name(name) {
        Ok(mut file) => {
            let mut content = String::new();
            file.read_to_string(&mut content)
                .map_err(|err| format!("failed to read '{name}' from document: {err}"))?;
            Ok(Some(content))
        }
        Err(zip::result::ZipError::FileNotFound) => Ok(None),
        Err(err) => Err(format!("failed to open '{name}' in document: {err}")),
    }
}

fn extract_docx(bytes: &[u8]) -> Result<String, String> {
    let xml = read_zip_entry(bytes, "word/document.xml")?
        .ok_or_else(|| "DOCX document has no word/document.xml".to_string())?;
    Ok(extract_xml_text(&xml, &["w:t"], &["w:p"], &["w:tc"]))
}

fn extract_pptx(bytes: &[u8]) -> Result<String, String> {
    let slides = zip_matching_names(bytes, "ppt/slides/slide", ".xml")?;
    if slides.is_empty() {
        return Err("PPTX document has no slides".to_string());
    }
    let mut out = String::new();
    for (index, name) in slides.iter().enumerate() {
        let Some(xml) = read_zip_entry(bytes, name)? else {
            continue;
        };
        let text = extract_xml_text(&xml, &["a:t"], &["a:p"], &[]);
        out.push_str(&format!("Slide {}:\n{}\n", index + 1, text.trim()));
    }
    Ok(out)
}

fn first_tag_inner(xml: &str, tag: &str) -> Option<String> {
    let open = format!("<{tag}");
    let start = xml.find(&open)?;
    let gt = xml[start..].find('>')? + start;
    if xml[start..gt].ends_with('/') {
        return Some(String::new());
    }
    let content_start = gt + 1;
    let close = format!("</{tag}>");
    let end = xml[content_start..].find(&close)? + content_start;
    Some(decode_entities(&xml[content_start..end]))
}

fn extract_xlsx(bytes: &[u8]) -> Result<String, String> {
    let shared: Vec<String> = match read_zip_entry(bytes, "xl/sharedStrings.xml")? {
        Some(xml) => {
            let raw = extract_xml_text(&xml, &["t"], &["si"], &[]);
            raw.lines().map(str::to_string).collect()
        }
        None => Vec::new(),
    };
    let sheets = zip_matching_names(bytes, "xl/worksheets/sheet", ".xml")?;
    if sheets.is_empty() {
        return Err("XLSX document has no worksheets".to_string());
    }
    let mut out = String::new();
    for (sheet_index, name) in sheets.iter().enumerate() {
        let Some(xml) = read_zip_entry(bytes, name)? else {
            continue;
        };
        out.push_str(&format!("Sheet {}:\n", sheet_index + 1));
        let mut rest = xml.as_str();
        while let Some(pos) = rest.find("<c") {
            let after = &rest[pos + 2..];
            // Only real cell elements (not e.g. <cols>).
            if !after.starts_with(|ch: char| ch.is_whitespace() || ch == '>' || ch == '/') {
                rest = after;
                continue;
            }
            let Some(gt) = rest[pos..].find('>') else {
                break;
            };
            let cell_start = pos;
            let tag_end = pos + gt;
            let raw_tag = &rest[cell_start + 2..tag_end];
            if raw_tag.ends_with('/') {
                out.push('\t');
                rest = &rest[tag_end + 1..];
                continue;
            }
            let Some(close_rel) = rest[tag_end + 1..].find("</c>") else {
                break;
            };
            let content = &rest[tag_end + 1..tag_end + 1 + close_rel];
            let cell_type = raw_tag
                .split("t=\"")
                .nth(1)
                .and_then(|part| part.split('"').next())
                .unwrap_or("");
            let value = if cell_type == "s" {
                first_tag_inner(content, "v")
                    .and_then(|raw| raw.trim().parse::<usize>().ok())
                    .and_then(|idx| shared.get(idx).cloned())
                    .unwrap_or_default()
            } else if cell_type == "inlineStr" {
                first_tag_inner(content, "t").unwrap_or_default()
            } else {
                first_tag_inner(content, "v").unwrap_or_default()
            };
            out.push_str(value.trim());
            out.push('\t');
            rest = &rest[tag_end + 1 + close_rel + 4..];
        }
        out.push('\n');
    }
    Ok(out)
}

fn extract_pdf(bytes: &[u8]) -> Result<String, String> {
    pdf_extract::extract_text_from_mem(bytes)
        .map_err(|err| format!("failed to extract PDF text: {err}"))
}

fn normalize_text(text: &str) -> String {
    let mut lines: Vec<String> = text
        .replace("\r\n", "\n")
        .replace('\r', "\n")
        .lines()
        .map(|line| line.trim_end().to_string())
        .collect();
    while lines.first().is_some_and(|line| line.trim().is_empty()) {
        lines.remove(0);
    }
    while lines.last().is_some_and(|line| line.trim().is_empty()) {
        lines.pop();
    }
    lines.join("\n")
}

pub fn preview(task: &Task) -> Result<Value, BackendError> {
    let root = files::root_for(task)?;
    let rel = files::relative_path(task.input.get("path").and_then(Value::as_str))?;
    if rel.as_os_str().is_empty() {
        return Err(BackendError::invalid_input(
            "document.preview requires a non-empty 'path'",
        ));
    }
    let file = files::resolve(&root, &rel)?;
    let meta = std::fs::metadata(&file).map_err(|err| {
        BackendError::execution(format!(
            "cannot stat '{}': {err}",
            files::display_rel(&root, &file)
        ))
    })?;
    if !meta.is_file() {
        return Err(BackendError::invalid_input(format!(
            "'{}' is not a file",
            files::display_rel(&root, &file)
        )));
    }
    if meta.len() > MAX_DOCUMENT_BYTES {
        return Err(BackendError::invalid_input(format!(
            "document is too large ({} bytes, maximum {MAX_DOCUMENT_BYTES})",
            meta.len()
        )));
    }
    let ext = file
        .extension()
        .and_then(|value| value.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    let kind = match ext.as_str() {
        "pdf" => "pdf",
        "docx" => "docx",
        "xlsx" => "xlsx",
        "pptx" => "pptx",
        other => {
            return Err(BackendError::invalid_input(format!(
                "unsupported document type '.{other}': supported pdf, docx, xlsx, pptx"
            )));
        }
    };
    let bytes = std::fs::read(&file).map_err(|err| {
        BackendError::execution(format!(
            "cannot read '{}': {err}",
            files::display_rel(&root, &file)
        ))
    })?;
    let extracted = match kind {
        "pdf" => extract_pdf(&bytes),
        "docx" => extract_docx(&bytes),
        "xlsx" => extract_xlsx(&bytes),
        "pptx" => extract_pptx(&bytes),
        _ => unreachable!(),
    }
    .map_err(BackendError::execution)?;
    let text = normalize_text(&extracted);
    let max_chars = task
        .input
        .get("max_chars")
        .and_then(Value::as_u64)
        .map(|value| (value as usize).clamp(500, MAX_CHARS_LIMIT))
        .unwrap_or(DEFAULT_MAX_CHARS);
    let total_chars = text.chars().count();
    let truncated = total_chars > max_chars;
    let text = if truncated {
        text.chars().take(max_chars).collect::<String>()
    } else {
        text
    };
    Ok(json!({
        "root": root_display(&root),
        "path": files::display_rel(&root, &file),
        "kind": kind,
        "text": text,
        "chars": total_chars,
        "truncated": truncated,
        "bytes": bytes.len(),
    }))
}

fn root_display(root: &Path) -> String {
    let text = root.display().to_string();
    text.strip_prefix(r"\\?\").unwrap_or(&text).to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use wor_interface::Backend;
    use wor_model::{Capability, TaskRequest, TaskStatus};

    fn doc_task(input: Value) -> Task {
        let request =
            TaskRequest::new(Capability::new(DOCUMENT_PREVIEW_CAPABILITY).unwrap(), input);
        Task {
            id: "doc-test".into(),
            capability: request.capability,
            input: request.input,
            timeout_ms: Some(10_000),
            status: TaskStatus::Running,
            backend_id: Some("embedded.files".into()),
            output: None,
            error: None,
            created_at_ms: 0,
            started_at_ms: None,
            finished_at_ms: None,
            requested_by: None,
        }
    }

    /// Build a minimal single-page PDF with a correct xref table.
    fn minimal_pdf(text: &str) -> Vec<u8> {
        let stream = format!("BT /F1 12 Tf 72 720 Td ({text}) Tj ET");
        let objects = [
            "<< /Type /Catalog /Pages 2 0 R >>".to_string(),
            "<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_string(),
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Resources << /Font << /F1 5 0 R >> >> /Contents 4 0 R >>".to_string(),
            format!("<< /Length {} >>\nstream\n{stream}\nendstream", stream.len()),
            "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>".to_string(),
        ];
        let mut pdf = String::from("%PDF-1.4\n");
        let mut offsets = Vec::new();
        for (index, body) in objects.iter().enumerate() {
            offsets.push(pdf.len());
            pdf.push_str(&format!("{} 0 obj\n{}\nendobj\n", index + 1, body));
        }
        let xref_offset = pdf.len();
        pdf.push_str(&format!("xref\n0 {}\n", objects.len() + 1));
        pdf.push_str("0000000000 65535 f \n");
        for offset in &offsets {
            pdf.push_str(&format!("{offset:010} 00000 n \n"));
        }
        pdf.push_str(&format!(
            "trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref_offset}\n%%EOF\n",
            objects.len() + 1
        ));
        pdf.into_bytes()
    }

    fn zip_bytes(entries: &[(&str, &str)]) -> Vec<u8> {
        let mut buffer = Cursor::new(Vec::new());
        {
            let mut writer = zip::ZipWriter::new(&mut buffer);
            let options = zip::write::SimpleFileOptions::default()
                .compression_method(zip::CompressionMethod::Deflated);
            for (name, content) in entries {
                writer.start_file(*name, options).unwrap();
                writer.write_all(content.as_bytes()).unwrap();
            }
            writer.finish().unwrap();
        }
        buffer.into_inner()
    }

    #[test]
    fn extracts_pdf_text() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("sample.pdf");
        std::fs::write(&path, minimal_pdf("WOR PDF Preview")).unwrap();
        let backend = crate::FilesBackend::embedded();
        let output = backend
            .execute(&doc_task(json!({
                "root": dir.path().display().to_string(),
                "path": "sample.pdf"
            })))
            .unwrap();
        assert_eq!(output["kind"], "pdf");
        let text = output["text"].as_str().unwrap();
        assert!(text.contains("WOR PDF Preview"), "extracted: {text:?}");
        assert_eq!(output["truncated"], false);
    }

    #[test]
    fn extracts_docx_pptx_and_xlsx_text() {
        let dir = tempfile::tempdir().unwrap();
        let docx = zip_bytes(&[(
            "word/document.xml",
            "<w:document><w:body><w:p><w:r><w:t>Hello</w:t></w:r><w:r><w:t xml:space=\"preserve\"> DOCX &amp; more</w:t></w:r></w:p><w:p><w:r><w:t>Second line</w:t></w:r></w:p></w:body></w:document>",
        )]);
        std::fs::write(dir.path().join("sample.docx"), docx).unwrap();
        let pptx = zip_bytes(&[
            (
                "ppt/slides/slide2.xml",
                "<p:sld><a:p><a:r><a:t>Second slide</a:t></a:r></a:p></p:sld>",
            ),
            (
                "ppt/slides/slide1.xml",
                "<p:sld><a:p><a:r><a:t>Title slide</a:t></a:r></a:p><a:p><a:r><a:t>More text</a:t></a:r></a:p></p:sld>",
            ),
        ]);
        std::fs::write(dir.path().join("sample.pptx"), pptx).unwrap();
        let xlsx = zip_bytes(&[
            (
                "xl/sharedStrings.xml",
                "<sst><si><t>Name</t></si><si><t>Score</t></si><si><t>Alice</t></si></sst>",
            ),
            (
                "xl/worksheets/sheet1.xml",
                "<worksheet><sheetData><row r=\"1\"><c r=\"A1\" t=\"s\"><v>0</v></c><c r=\"B1\" t=\"s\"><v>1</v></c></row><row r=\"2\"><c r=\"A2\" t=\"s\"><v>2</v></c><c r=\"B2\"><v>42</v></c></row></sheetData></worksheet>",
            ),
        ]);
        std::fs::write(dir.path().join("sample.xlsx"), xlsx).unwrap();
        let backend = crate::FilesBackend::embedded();
        let root = dir.path().display().to_string();

        let docx_out = backend
            .execute(&doc_task(json!({"root": root, "path": "sample.docx"})))
            .unwrap();
        assert_eq!(docx_out["kind"], "docx");
        let docx_text = docx_out["text"].as_str().unwrap();
        assert!(docx_text.contains("Hello DOCX & more"), "{docx_text:?}");
        assert!(docx_text.contains("\nSecond line"), "{docx_text:?}");

        let pptx_out = backend
            .execute(&doc_task(json!({"root": root, "path": "sample.pptx"})))
            .unwrap();
        assert_eq!(pptx_out["kind"], "pptx");
        let pptx_text = pptx_out["text"].as_str().unwrap();
        assert!(pptx_text.contains("Slide 1:"), "{pptx_text:?}");
        assert!(pptx_text.contains("Title slide"), "{pptx_text:?}");
        assert!(pptx_text.contains("Slide 2:"), "{pptx_text:?}");
        assert!(pptx_text.contains("Second slide"), "{pptx_text:?}");

        let xlsx_out = backend
            .execute(&doc_task(json!({"root": root, "path": "sample.xlsx"})))
            .unwrap();
        assert_eq!(xlsx_out["kind"], "xlsx");
        let xlsx_text = xlsx_out["text"].as_str().unwrap();
        assert!(xlsx_text.contains("Name\tScore"), "{xlsx_text:?}");
        assert!(xlsx_text.contains("Alice\t42"), "{xlsx_text:?}");
    }

    #[test]
    fn truncates_and_rejects_non_documents() {
        let dir = tempfile::tempdir().unwrap();
        let mut long_pdf = minimal_pdf(&"A".repeat(600));
        // Make sure it is still a valid PDF; max_chars clamps to 500.
        long_pdf.extend_from_slice(b"");
        std::fs::write(dir.path().join("long.pdf"), long_pdf).unwrap();
        std::fs::write(dir.path().join("plain.txt"), "text").unwrap();
        std::fs::write(dir.path().join("broken.docx"), b"not a zip").unwrap();
        let backend = crate::FilesBackend::embedded();
        let root = dir.path().display().to_string();
        let truncated = backend
            .execute(&doc_task(
                json!({"root": root, "path": "long.pdf", "max_chars": 5}),
            ))
            .unwrap();
        assert_eq!(truncated["truncated"], true);
        assert_eq!(truncated["text"].as_str().unwrap().chars().count(), 500);

        let err = backend
            .execute(&doc_task(json!({"root": root, "path": "plain.txt"})))
            .unwrap_err();
        assert_eq!(err.kind, wor_interface::BackendErrorKind::InvalidInput);
        assert!(
            err.message.contains("unsupported document type"),
            "{}",
            err.message
        );

        let err = backend
            .execute(&doc_task(json!({"root": root, "path": "broken.docx"})))
            .unwrap_err();
        assert_eq!(err.kind, wor_interface::BackendErrorKind::Execution);
        assert!(
            err.message.contains("invalid Office/ZIP"),
            "{}",
            err.message
        );

        let err = backend
            .execute(&doc_task(json!({"root": root, "path": "../escape.pdf"})))
            .unwrap_err();
        assert_eq!(err.kind, wor_interface::BackendErrorKind::InvalidInput);
    }
}
