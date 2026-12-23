use std::fs;
use std::io::{Read, Write};
use std::path::Path;
use std::process::{Command, Stdio};

use zip::ZipArchive;

pub const MAX_DOCUMENT_BYTES: u64 = 256 * 1024 * 1024;
pub const MAX_FILE_CONTENT_BYTES: usize = 16 * 1024 * 1024;
pub const MAX_SCAN_CONTENT_BYTES: usize = 32 * 1024 * 1024;

const MAX_XML_PART_BYTES: u64 = 32 * 1024 * 1024;
const MAX_WORKBOOK_CELLS: usize = 250_000;
const MAX_OCR_IMAGE_BYTES: u64 = 8 * 1024 * 1024;
const MAX_OCR_IMAGES_PER_DOCUMENT: usize = 50;
const MAX_OCR_PDF_PAGES: usize = 100;
/// Cap in-process `pdf_extract` parsing to avoid OOM/stack-overflow crashes on huge PDFs.
const MAX_IN_PROCESS_PDF_BYTES: u64 = 32 * 1024 * 1024;

#[derive(Debug)]
pub struct ExtractedText {
    pub text: String,
    pub truncated: bool,
    pub warnings: Vec<String>,
}

pub fn extract_file(
    path: &Path,
    extension: &str,
    file_size: u64,
) -> Result<Option<ExtractedText>, String> {
    let extension = extension.to_ascii_lowercase();
    let is_image = is_supported_image_extension(&extension);
    let requires_parser =
        matches!(extension.as_str(), "pdf" | "docx" | "pptx" | "xlsx" | "rtf") || is_image;
    let known_text = is_known_text_extension(&extension);

    if file_size > MAX_DOCUMENT_BYTES {
        return if requires_parser || known_text {
            Err(format!(
                "file exceeds the {} MiB extraction limit",
                MAX_DOCUMENT_BYTES / (1024 * 1024)
            ))
        } else {
            Ok(None)
        };
    }
    let current_file_size = fs::metadata(path).map_err(|error| error.to_string())?.len();
    if current_file_size > MAX_DOCUMENT_BYTES {
        return Err(format!(
            "file exceeds the {} MiB extraction limit",
            MAX_DOCUMENT_BYTES / (1024 * 1024)
        ));
    }

    let mut extracted = match extension.as_str() {
        "pdf" => extract_pdf(path)?,
        "docx" => extract_ooxml(path, OoxmlKind::Word)?,
        "pptx" => extract_ooxml(path, OoxmlKind::PowerPoint)?,
        "xlsx" => return extract_spreadsheet(path),
        _ if is_image => ExtractedText {
            text: ocr_image_path(path)?,
            truncated: false,
            warnings: Vec::new(),
        },
        "rtf" => {
            let bytes = read_document_bytes(path)?;
            ExtractedText {
                text: extract_rtf(&String::from_utf8_lossy(&bytes)),
                truncated: false,
                warnings: Vec::new(),
            }
        }
        _ => return extract_plain_text(path, known_text),
    };

    if extracted.text.trim().is_empty() {
        let warning_details = extracted.warnings.join("; ");
        return Err(if warning_details.is_empty() {
            "no extractable text was found (the document may be image-only)".into()
        } else {
            format!(
                "no extractable text was found (the document may be image-only); {warning_details}"
            )
        });
    }

    let (text, truncated) = truncate_to_utf8_boundary(extracted.text, MAX_FILE_CONTENT_BYTES);
    extracted.text = text;
    extracted.truncated |= truncated;
    Ok(Some(extracted))
}

fn is_known_text_extension(extension: &str) -> bool {
    matches!(
        extension,
        "txt"
            | "md"
            | "markdown"
            | "rst"
            | "adoc"
            | "csv"
            | "tsv"
            | "log"
            | "tex"
            | "c"
            | "h"
            | "cc"
            | "cpp"
            | "cxx"
            | "hpp"
            | "hh"
            | "cs"
            | "java"
            | "kt"
            | "kts"
            | "swift"
            | "go"
            | "rs"
            | "py"
            | "rb"
            | "php"
            | "js"
            | "jsx"
            | "ts"
            | "tsx"
            | "html"
            | "htm"
            | "css"
            | "scss"
            | "sass"
            | "less"
            | "json"
            | "jsonl"
            | "xml"
            | "yaml"
            | "yml"
            | "toml"
            | "ini"
            | "cfg"
            | "conf"
            | "sh"
            | "bash"
            | "zsh"
            | "fish"
            | "sql"
            | "dockerfile"
            | "makefile"
            | "gradle"
            | "properties"
            | "env"
            | "vue"
            | "svelte"
            | "astro"
            | "ipynb"
    )
}

fn extract_plain_text(path: &Path, known_text: bool) -> Result<Option<ExtractedText>, String> {
    let bytes = read_document_bytes(path)?;
    let text = if let Some(text) = decode_text(&bytes) {
        text
    } else if known_text {
        return Err("file is not valid UTF-8 or UTF-16 text".into());
    } else {
        return Ok(None);
    };

    if !looks_like_text(&text) {
        return if known_text {
            Err("file contains binary data".into())
        } else {
            Ok(None)
        };
    }

    if text.trim().is_empty() {
        return Ok(None);
    }

    Ok(Some(ExtractedText {
        text,
        truncated: false,
        warnings: Vec::new(),
    }))
}

pub(crate) fn is_supported_image_extension(extension: &str) -> bool {
    matches!(
        extension,
        "png" | "jpg" | "jpeg" | "tif" | "tiff" | "bmp" | "gif" | "webp"
    )
}

fn read_document_bytes(path: &Path) -> Result<Vec<u8>, String> {
    let file = fs::File::open(path).map_err(|error| error.to_string())?;
    let mut bytes = Vec::new();
    file.take(MAX_DOCUMENT_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|error| error.to_string())?;

    if bytes.len() as u64 > MAX_DOCUMENT_BYTES {
        return Err(format!(
            "file exceeds the {} MiB extraction limit",
            MAX_DOCUMENT_BYTES / (1024 * 1024)
        ));
    }

    Ok(bytes)
}

fn extract_pdf_with_pdftotext(path: &Path) -> Result<String, String> {
    let mut cmd = Command::new("pdftotext");
    cmd.args(["-enc", "UTF-8", "-layout"]).arg(path).arg("-");
    crate::command_no_window(&mut cmd);
    let output = cmd.output().map_err(|error| {
        if error.kind() == std::io::ErrorKind::NotFound {
            "pdftotext not installed".into()
        } else {
            format!("Could not start pdftotext: {error}")
        }
    })?;

    if !output.status.success() {
        return Err(format!(
            "pdftotext failed: {}",
            String::from_utf8_lossy(&output.stderr)
                .chars()
                .take(400)
                .collect::<String>()
        ));
    }

    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}

fn extract_pdf(path: &Path) -> Result<ExtractedText, String> {
    let file_size = fs::metadata(path).map(|m| m.len()).unwrap_or(0);

    // Prefer external `pdftotext` when available: it runs out-of-process,
    // handles large PDFs with much lower memory, and cannot crash ORBIT.
    if let Ok(text) = extract_pdf_with_pdftotext(path) {
        if !text.trim().is_empty() {
            return Ok(ExtractedText {
                text,
                truncated: false,
                warnings: Vec::new(),
            });
        }
    }

    // Fallback to in-process `pdf_extract` only below the safe size limit,
    // wrapped in `catch_unwind` so malformed/huge PDFs return an error instead
    // of panicking the app.
    let text_result: Result<String, String> = if file_size <= MAX_IN_PROCESS_PDF_BYTES {
        let path_owned = path.to_path_buf();
        match std::panic::catch_unwind(std::panic::AssertUnwindSafe(move || {
            pdf_extract::extract_text(&path_owned)
        })) {
            Ok(Ok(text)) => Ok(text),
            Ok(Err(error)) => Err(error.to_string()),
            Err(_) => Err("pdf_extract panicked while parsing this PDF".into()),
        }
    } else {
        Err(format!(
            "PDF is {} MiB (exceeds {} MiB in-process parser limit); install Poppler (`pdftotext`) to extract large PDFs safely",
            file_size / (1024 * 1024),
            MAX_IN_PROCESS_PDF_BYTES / (1024 * 1024)
        ))
    };

    if let Ok(text) = &text_result {
        if !text.trim().is_empty() {
            return Ok(ExtractedText {
                text: text.clone(),
                truncated: false,
                warnings: Vec::new(),
            });
        }
    }

    match ocr_pdf(path) {
        Ok(extracted) if !extracted.text.trim().is_empty() => Ok(extracted),
        Ok(_) => Err("PDF contains no extractable text after OCR".into()),
        Err(ocr_error) => {
            let text_error = text_result
                .err()
                .map(|error| format!("PDF text extraction failed: {error}; "))
                .unwrap_or_default();
            Err(format!("{text_error}OCR failed: {ocr_error}"))
        }
    }
}

fn ocr_pdf(path: &Path) -> Result<ExtractedText, String> {
    let temporary_directory = tempfile::tempdir()
        .map_err(|error| format!("Could not prepare temporary PDF pages for OCR: {error}"))?;
    let output_prefix = temporary_directory.path().join("page");
    let mut cmd = Command::new("pdftoppm");
    cmd.args(["-f", "1", "-l"])
        .arg((MAX_OCR_PDF_PAGES + 1).to_string())
        .args(["-r", "120", "-scale-to", "1800", "-png"])
        .arg(path)
        .arg(&output_prefix);
    crate::command_no_window(&mut cmd);
    let rendered = cmd.output().map_err(|error| {
            if error.kind() == std::io::ErrorKind::NotFound {
                "Poppler's pdftoppm is not installed or not on PATH; install Poppler to OCR scanned PDFs".into()
            } else {
                format!("Could not start pdftoppm: {error}")
            }
        })?;

    if !rendered.status.success() {
        return Err(format!(
            "pdftoppm could not render the PDF: {}",
            String::from_utf8_lossy(&rendered.stderr)
                .chars()
                .take(500)
                .collect::<String>()
                .trim()
        ));
    }

    let mut pages = fs::read_dir(temporary_directory.path())
        .map_err(|error| format!("Could not read rendered PDF pages: {error}"))?
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter(|page| {
            page.extension()
                .and_then(|extension| extension.to_str())
                .is_some_and(|extension| extension.eq_ignore_ascii_case("png"))
        })
        .collect::<Vec<_>>();
    pages.sort_by_key(|page| {
        page.file_stem()
            .and_then(|stem| stem.to_str())
            .and_then(|stem| stem.rsplit_once('-'))
            .and_then(|(_, page)| page.parse::<usize>().ok())
            .unwrap_or(usize::MAX)
    });

    if pages.is_empty() {
        return Err("pdftoppm did not produce any PDF page images".into());
    }

    let has_more_pages = pages.len() > MAX_OCR_PDF_PAGES;
    pages.truncate(MAX_OCR_PDF_PAGES);
    let mut text = String::new();
    for (index, page) in pages.iter().enumerate() {
        if index > 0 {
            text.push('\n');
        }
        text.push_str(&ocr_image_path(page)?);
    }

    let warnings = if has_more_pages {
        vec![format!(
            "OCR was limited to the first {MAX_OCR_PDF_PAGES} pages"
        )]
    } else {
        Vec::new()
    };

    Ok(ExtractedText {
        text,
        truncated: has_more_pages,
        warnings,
    })
}

fn ocr_image_path(path: &Path) -> Result<String, String> {
    let mut cmd = Command::new("tesseract");
    cmd.arg(path)
        .arg("stdout")
        .args(["-l", "eng", "--dpi", "150"]);
    crate::command_no_window(&mut cmd);
    let output = cmd.output().map_err(tesseract_start_error)?;
    finish_tesseract_output(output)
}

fn ocr_image_bytes(bytes: &[u8]) -> Result<String, String> {
    let mut cmd = Command::new("tesseract");
    cmd.args(["stdin", "stdout", "-l", "eng", "--dpi", "150"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    crate::command_no_window(&mut cmd);
    let mut child = cmd.spawn().map_err(tesseract_start_error)?;

    let Some(mut stdin) = child.stdin.take() else {
        let _ = child.kill();
        let _ = child.wait();
        return Err("Could not pass the embedded image to Tesseract".into());
    };
    let write_result = stdin.write_all(bytes);
    drop(stdin);
    if let Err(error) = write_result {
        let _ = child.kill();
        let _ = child.wait();
        return Err(format!(
            "Could not pass the embedded image to Tesseract: {error}"
        ));
    }

    finish_tesseract_output(
        child
            .wait_with_output()
            .map_err(|error| format!("Could not read Tesseract's output: {error}"))?,
    )
}

fn tesseract_start_error(error: std::io::Error) -> String {
    if error.kind() == std::io::ErrorKind::NotFound {
        "Tesseract is not installed or not on PATH; install Tesseract with English language data to OCR images and documents".into()
    } else {
        format!("Could not start Tesseract: {error}")
    }
}

fn finish_tesseract_output(output: std::process::Output) -> Result<String, String> {
    if !output.status.success() {
        return Err(format!(
            "Tesseract could not read the image: {}",
            String::from_utf8_lossy(&output.stderr)
                .chars()
                .take(500)
                .collect::<String>()
                .trim()
        ));
    }

    let text = String::from_utf8_lossy(&output.stdout).into_owned();
    Ok(truncate_to_utf8_boundary(text, MAX_FILE_CONTENT_BYTES).0)
}

fn decode_text(bytes: &[u8]) -> Option<String> {
    if let Some(without_bom) = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]) {
        return String::from_utf8(without_bom.to_vec()).ok();
    }

    if bytes.starts_with(&[0xFF, 0xFE]) || bytes.starts_with(&[0xFE, 0xFF]) {
        let little_endian = bytes[0] == 0xFF;
        let body = &bytes[2..];
        let units = body.chunks_exact(2).map(|pair| {
            if little_endian {
                u16::from_le_bytes([pair[0], pair[1]])
            } else {
                u16::from_be_bytes([pair[0], pair[1]])
            }
        });
        return Some(String::from_utf16_lossy(&units.collect::<Vec<_>>()));
    }

    match String::from_utf8(bytes.to_vec()) {
        Ok(text) => Some(text),
        Err(_) => {
            let (decoded, _) = encoding_rs::WINDOWS_1252.decode_without_bom_handling(bytes);
            Some(decoded.into_owned())
        }
    }
}

fn looks_like_text(text: &str) -> bool {
    let control_count = text
        .chars()
        .filter(|character| {
            character.is_control() && !matches!(character, '\n' | '\r' | '\t' | '\u{000C}')
        })
        .count();

    control_count.saturating_mul(100) <= text.chars().count().max(1)
}

#[derive(Clone, Copy)]
enum OoxmlKind {
    Word,
    PowerPoint,
}

fn extract_ooxml(path: &Path, kind: OoxmlKind) -> Result<ExtractedText, String> {
    let file = fs::File::open(path).map_err(|error| error.to_string())?;
    let mut archive =
        ZipArchive::new(file).map_err(|error| format!("invalid Office file: {error}"))?;
    let mut parts = Vec::new();
    let mut media_parts = Vec::new();
    let mut has_more_media = false;

    for index in 0..archive.len() {
        let entry = archive
            .by_index(index)
            .map_err(|error| format!("invalid Office file: {error}"))?;
        let name = entry.name().to_owned();

        let include = match kind {
            OoxmlKind::Word => {
                name == "word/document.xml"
                    || (name.starts_with("word/")
                        && (name.starts_with("word/header")
                            || name.starts_with("word/footer")
                            || name == "word/footnotes.xml"
                            || name == "word/endnotes.xml"))
                        && name.ends_with(".xml")
            }
            OoxmlKind::PowerPoint => {
                name.strip_prefix("ppt/slides/slide")
                    .is_some_and(|suffix| suffix.strip_suffix(".xml").is_some())
                    || name
                        .strip_prefix("ppt/notesSlides/notesSlide")
                        .is_some_and(|suffix| suffix.strip_suffix(".xml").is_some())
            }
        };

        if include {
            parts.push((name, index));
        } else if name.starts_with(match kind {
            OoxmlKind::Word => "word/media/",
            OoxmlKind::PowerPoint => "ppt/media/",
        }) && is_supported_image_name(&name)
        {
            if media_parts.len() < MAX_OCR_IMAGES_PER_DOCUMENT {
                media_parts.push((name, index, entry.size()));
            } else {
                has_more_media = true;
            }
        }
    }

    match kind {
        OoxmlKind::Word => parts.sort_by(|left, right| left.0.cmp(&right.0)),
        OoxmlKind::PowerPoint => parts.sort_by_key(|(name, _)| {
            if let Some(num) = name
                .strip_prefix("ppt/slides/slide")
                .and_then(|suffix| suffix.strip_suffix(".xml"))
                .and_then(|number| number.parse::<u32>().ok())
            {
                (num, 0u8)
            } else if let Some(num) = name
                .strip_prefix("ppt/notesSlides/notesSlide")
                .and_then(|suffix| suffix.strip_suffix(".xml"))
                .and_then(|number| number.parse::<u32>().ok())
            {
                (num, 1u8)
            } else {
                (u32::MAX, 2u8)
            }
        }),
    }

    let mut output = String::new();
    let mut total_part_bytes = 0u64;
    let mut truncated = false;
    let mut warnings = Vec::new();

    'parts: for (_, index) in parts {
        let mut entry = archive
            .by_index(index)
            .map_err(|error| format!("invalid Office file: {error}"))?;

        if entry.size() > MAX_XML_PART_BYTES
            || total_part_bytes.saturating_add(entry.size()) > MAX_XML_PART_BYTES * 4
        {
            return Err("Office document contains an oversized XML part".into());
        }

        total_part_bytes += entry.size();
        let mut xml = Vec::with_capacity(entry.size() as usize);
        (&mut entry)
            .take(MAX_XML_PART_BYTES + 1)
            .read_to_end(&mut xml)
            .map_err(|error| error.to_string())?;

        if xml.len() as u64 > MAX_XML_PART_BYTES {
            return Err("Office document contains an oversized XML part".into());
        }

        if matches!(kind, OoxmlKind::PowerPoint) && !output.is_empty() {
            truncated = append_limited(&mut output, "\n", MAX_FILE_CONTENT_BYTES);
            if truncated {
                break;
            }
        }

        let part_text = xml_text_nodes(&xml, "Office document")?;
        truncated = append_limited(&mut output, &part_text, MAX_FILE_CONTENT_BYTES);
        if truncated {
            break 'parts;
        }
    }

    let mut total_media_bytes = 0u64;
    for (name, index, size) in media_parts {
        if size > MAX_OCR_IMAGE_BYTES {
            warnings.push(format!("OCR skipped oversized embedded image {name}"));
            continue;
        }
        if total_media_bytes.saturating_add(size) > MAX_OCR_IMAGE_BYTES * 5 {
            warnings
                .push("OCR skipped remaining embedded images after reaching the size limit".into());
            break;
        }
        total_media_bytes += size;

        let mut entry = archive
            .by_index(index)
            .map_err(|error| format!("invalid Office image: {error}"))?;
        let mut bytes = Vec::with_capacity(size as usize);
        (&mut entry)
            .take(MAX_OCR_IMAGE_BYTES + 1)
            .read_to_end(&mut bytes)
            .map_err(|error| error.to_string())?;
        if bytes.len() as u64 > MAX_OCR_IMAGE_BYTES {
            warnings.push(format!("OCR skipped oversized embedded image {name}"));
            continue;
        }

        match ocr_image_bytes(&bytes) {
            Ok(text) if !text.trim().is_empty() => {
                let image_text = format!("\n[Text recognized in embedded image {name}]\n{text}");
                truncated |= append_limited(&mut output, &image_text, MAX_FILE_CONTENT_BYTES);
                if truncated {
                    break;
                }
            }
            Ok(_) => {}
            Err(error) => {
                let ocr_unavailable = error.contains("Tesseract is not installed");
                warnings.push(format!("OCR skipped embedded image {name}: {error}"));
                if ocr_unavailable {
                    break;
                }
            }
        }
    }

    if has_more_media {
        warnings.push(format!(
            "OCR was limited to {MAX_OCR_IMAGES_PER_DOCUMENT} embedded images"
        ));
    }

    Ok(ExtractedText {
        text: output,
        truncated,
        warnings,
    })
}

fn is_supported_image_name(name: &str) -> bool {
    Path::new(name)
        .extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| is_supported_image_extension(&extension.to_ascii_lowercase()))
}

fn extract_spreadsheet(path: &Path) -> Result<Option<ExtractedText>, String> {
    let file = fs::File::open(path).map_err(|error| error.to_string())?;
    let mut archive =
        ZipArchive::new(file).map_err(|error| format!("invalid spreadsheet file: {error}"))?;
    let mut shared_strings_index = None;
    let mut workbook_index = None;
    let mut worksheets = Vec::new();

    for index in 0..archive.len() {
        let entry = archive
            .by_index(index)
            .map_err(|error| format!("invalid spreadsheet file: {error}"))?;
        let name = entry.name().to_owned();

        if name == "xl/sharedStrings.xml" {
            shared_strings_index = Some(index);
        } else if name == "xl/workbook.xml" {
            workbook_index = Some(index);
        } else if name.starts_with("xl/worksheets/sheet") && name.ends_with(".xml") {
            worksheets.push((name, index));
        }
    }

    worksheets.sort_by_key(|(name, _)| {
        name.strip_prefix("xl/worksheets/sheet")
            .and_then(|suffix| suffix.strip_suffix(".xml"))
            .and_then(|number| number.parse::<u32>().ok())
            .unwrap_or(u32::MAX)
    });

    let mut total_part_bytes = 0u64;
    let shared_strings = if let Some(index) = shared_strings_index {
        let xml = read_xml_part(&mut archive, index, &mut total_part_bytes)?;
        parse_shared_strings(&xml)?
    } else {
        Vec::new()
    };

    let sheet_names: Vec<String> = if let Some(index) = workbook_index {
        read_xml_part(&mut archive, index, &mut total_part_bytes)
            .ok()
            .and_then(|xml| {
                parse_xml(&xml, "workbook").ok().map(|doc| {
                    doc.descendants()
                        .filter(|node| node.is_element() && node.tag_name().name() == "sheet")
                        .filter_map(|node| node.attribute("name").map(str::to_string))
                        .collect()
                })
            })
            .unwrap_or_default()
    } else {
        Vec::new()
    };

    let mut output = String::new();
    let mut remaining_cells = MAX_WORKBOOK_CELLS;
    let mut truncated = false;

    'sheets: for (sheet_index, (_, index)) in worksheets.iter().enumerate() {
        if remaining_cells == 0 {
            truncated = true;
            break;
        }

        let xml = read_xml_part(&mut archive, *index, &mut total_part_bytes)?;
        let document = parse_xml(&xml, "spreadsheet")?;

        if !output.is_empty() {
            if append_limited(&mut output, "\n", MAX_FILE_CONTENT_BYTES) {
                truncated = true;
                break;
            }
        }
        let sheet_heading = sheet_names
            .get(sheet_index)
            .cloned()
            .unwrap_or_else(|| format!("Sheet {}", sheet_index + 1));
        if append_limited(&mut output, &sheet_heading, MAX_FILE_CONTENT_BYTES) {
            truncated = true;
            break;
        }
        if append_limited(&mut output, "\n", MAX_FILE_CONTENT_BYTES) {
            truncated = true;
            break;
        }

        for row in document
            .descendants()
            .filter(|node| node.is_element() && node.tag_name().name() == "row")
        {
            if remaining_cells == 0 {
                truncated = true;
                break;
            }

            let mut first_cell = true;
            for cell in row
                .children()
                .filter(|node| node.is_element() && node.tag_name().name() == "c")
            {
                remaining_cells -= 1;
                if !first_cell {
                    if append_limited(&mut output, "\t", MAX_FILE_CONTENT_BYTES) {
                        truncated = true;
                        break 'sheets;
                    }
                }
                first_cell = false;
                let cell_text = spreadsheet_cell_text(cell, &shared_strings);
                if append_limited(&mut output, &cell_text, MAX_FILE_CONTENT_BYTES) {
                    truncated = true;
                    break 'sheets;
                }
            }
            if append_limited(&mut output, "\n", MAX_FILE_CONTENT_BYTES) {
                truncated = true;
                break 'sheets;
            }
        }
    }

    if worksheets.is_empty() {
        return Err("spreadsheet contains no readable worksheets".into());
    }
    if output.trim().is_empty() {
        return Err("spreadsheet contains no readable cell text".into());
    }

    Ok(Some(ExtractedText {
        text: output,
        truncated,
        warnings: Vec::new(),
    }))
}

fn read_xml_part(
    archive: &mut ZipArchive<fs::File>,
    index: usize,
    total_part_bytes: &mut u64,
) -> Result<Vec<u8>, String> {
    let mut entry = archive
        .by_index(index)
        .map_err(|error| format!("invalid Office file: {error}"))?;

    if entry.size() > MAX_XML_PART_BYTES
        || total_part_bytes.saturating_add(entry.size()) > MAX_XML_PART_BYTES * 4
    {
        return Err("Office document contains oversized XML data".into());
    }

    *total_part_bytes += entry.size();
    let mut xml = Vec::with_capacity(entry.size() as usize);
    (&mut entry)
        .take(MAX_XML_PART_BYTES + 1)
        .read_to_end(&mut xml)
        .map_err(|error| error.to_string())?;
    if xml.len() as u64 > MAX_XML_PART_BYTES {
        return Err("Office document contains oversized XML data".into());
    }

    Ok(xml)
}

fn parse_xml<'a>(bytes: &'a [u8], document_type: &str) -> Result<roxmltree::Document<'a>, String> {
    let xml = std::str::from_utf8(bytes)
        .map_err(|_| format!("{document_type} contains invalid XML text"))?;
    roxmltree::Document::parse(xml)
        .map_err(|error| format!("{document_type} XML is invalid: {error}"))
}

fn xml_text_nodes(bytes: &[u8], document_type: &str) -> Result<String, String> {
    let document = parse_xml(bytes, document_type)?;
    let mut output = String::new();

    for node in document
        .descendants()
        .filter(|node| node.is_element() && node.tag_name().name() == "t")
    {
        if let Some(text) = node.text() {
            output.push_str(text);
            output.push(' ');
        }
    }

    Ok(output)
}

fn parse_shared_strings(xml: &[u8]) -> Result<Vec<String>, String> {
    let document = parse_xml(xml, "spreadsheet shared strings")?;
    let mut strings = Vec::new();

    for item in document
        .descendants()
        .filter(|node| node.is_element() && node.tag_name().name() == "si")
    {
        let mut value = String::new();
        for text in item
            .descendants()
            .filter(|node| node.is_element() && node.tag_name().name() == "t")
        {
            if let Some(text) = text.text() {
                value.push_str(text);
            }
        }
        strings.push(value);
    }

    Ok(strings)
}

fn spreadsheet_cell_text(cell: roxmltree::Node<'_, '_>, shared_strings: &[String]) -> String {
    let value = cell
        .children()
        .find(|node| node.is_element() && node.tag_name().name() == "v")
        .and_then(|node| node.text())
        .unwrap_or_default();

    match cell.attribute("t").unwrap_or("") {
        "s" => value
            .parse::<usize>()
            .ok()
            .and_then(|index| shared_strings.get(index))
            .cloned()
            .unwrap_or_default(),
        "inlineStr" => cell
            .descendants()
            .filter(|node| node.is_element() && node.tag_name().name() == "t")
            .filter_map(|node| node.text())
            .collect(),
        "b" => {
            if value == "1" {
                "TRUE".into()
            } else {
                "FALSE".into()
            }
        }
        _ => value.to_owned(),
    }
}

fn append_limited(output: &mut String, text: &str, max_bytes: usize) -> bool {
    let remaining = max_bytes.saturating_sub(output.len());
    if text.len() <= remaining {
        output.push_str(text);
        return false;
    }

    let mut boundary = remaining;
    while !text.is_char_boundary(boundary) {
        boundary -= 1;
    }
    output.push_str(&text[..boundary]);
    true
}

fn extract_rtf(input: &str) -> String {
    #[derive(Clone)]
    struct State {
        skip: bool,
        unicode_fallback: usize,
    }

    let mut chars = input.chars().peekable();
    let mut state = State {
        skip: false,
        unicode_fallback: 1,
    };
    let mut groups = Vec::new();
    let mut output = String::new();
    let mut skip_destination = false;

    while let Some(character) = chars.next() {
        match character {
            '{' => groups.push(state.clone()),
            '}' => {
                if let Some(previous) = groups.pop() {
                    state = previous;
                }
            }
            '\\' => {
                let Some(next) = chars.next() else {
                    break;
                };

                if !next.is_ascii_alphabetic() {
                    if next == '*' {
                        skip_destination = true;
                    } else if !state.skip {
                        match next {
                            '\\' | '{' | '}' => output.push(next),
                            '~' => output.push(' '),
                            '_' => output.push('-'),
                            '\'' => {
                                let first = chars.next();
                                let second = chars.next();
                                if let (Some(first), Some(second)) = (first, second) {
                                    if let Ok(value) =
                                        u8::from_str_radix(&format!("{first}{second}"), 16)
                                    {
                                        output.push(decode_rtf_byte(value));
                                    }
                                }
                            }
                            _ => {}
                        }
                    }
                    continue;
                }

                let mut word = String::from(next);
                while chars
                    .peek()
                    .is_some_and(|character| character.is_ascii_alphabetic())
                {
                    word.push(chars.next().unwrap_or_default());
                }

                let mut sign = 1i32;
                if chars.peek() == Some(&'-') {
                    sign = -1;
                    chars.next();
                }

                let mut number = String::new();
                while chars
                    .peek()
                    .is_some_and(|character| character.is_ascii_digit())
                {
                    number.push(chars.next().unwrap_or_default());
                }

                if chars.peek() == Some(&' ') {
                    chars.next();
                }

                let parameter = number.parse::<i32>().ok().map(|number| number * sign);

                if skip_destination {
                    state.skip = true;
                    skip_destination = false;
                }

                if matches!(
                    word.as_str(),
                    "fonttbl"
                        | "colortbl"
                        | "stylesheet"
                        | "info"
                        | "pict"
                        | "object"
                        | "header"
                        | "footer"
                        | "filetbl"
                        | "listtable"
                        | "listoverridetable"
                ) {
                    state.skip = true;
                }

                if word == "uc" {
                    state.unicode_fallback = parameter.unwrap_or(1).max(0) as usize;
                } else if word == "u" && !state.skip {
                    if let Some(unit) = parameter {
                        output.push(char::from_u32(unit.rem_euclid(65_536) as u32).unwrap_or('�'));
                    }
                    skip_rtf_fallback(&mut chars, state.unicode_fallback);
                } else if !state.skip {
                    match word.as_str() {
                        "par" | "line" => output.push('\n'),
                        "tab" => output.push('\t'),
                        _ => {}
                    }
                }
            }
            _ if !state.skip => output.push(character),
            _ => {}
        }
    }

    output
}

fn skip_rtf_fallback(chars: &mut std::iter::Peekable<std::str::Chars<'_>>, count: usize) {
    for _ in 0..count {
        if chars.next().is_none() {
            break;
        }
    }
}

fn decode_rtf_byte(value: u8) -> char {
    const WINDOWS_1252_SPECIALS: [char; 32] = [
        '€', '�', '‚', 'ƒ', '„', '…', '†', '‡', 'ˆ', '‰', 'Š', '‹', 'Œ', '�', 'Ž', '�', '�', '‘',
        '’', '“', '”', '•', '–', '—', '˜', '™', 'š', '›', 'œ', '�', 'ž', 'Ÿ',
    ];

    if (0x80..=0x9F).contains(&value) {
        WINDOWS_1252_SPECIALS[(value - 0x80) as usize]
    } else {
        char::from(value)
    }
}

pub fn truncate_to_utf8_boundary(text: String, max_bytes: usize) -> (String, bool) {
    if text.len() <= max_bytes {
        return (text, false);
    }

    let mut boundary = max_bytes;
    while !text.is_char_boundary(boundary) {
        boundary -= 1;
    }

    (text[..boundary].to_owned(), true)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_utf8_plain_text_and_skips_binary_files() {
        let root = std::env::temp_dir().join(format!("orbit-extraction-{}", std::process::id()));
        fs::create_dir_all(&root).unwrap();
        let text_path = root.join("notes.md");
        let binary_path = root.join("image.bin");
        fs::write(&text_path, "hello world").unwrap();
        fs::write(&binary_path, [0, 159, 146, 150]).unwrap();

        let text = match extract_file(&text_path, "md", 11) {
            Ok(Some(text)) => text,
            Ok(None) => panic!("plain-text file should produce extracted content"),
            Err(error) => panic!("plain-text extraction failed: {error}"),
        };
        assert_eq!(text.text, "hello world");
        assert!(extract_file(&binary_path, "bin", 4).unwrap().is_none());
    }

    #[test]
    fn extracts_rtf_text_and_unicode_controls() {
        let text = extract_rtf(r"{\rtf1 Hello\par caf\'e9 \u-26902?}");
        assert!(text.contains("Hello\n"));
        assert!(text.contains("café"));
        assert!(text.contains('雪'));
    }

    #[test]
    fn reads_text_nodes_and_xml_entities_from_office_documents() {
        let xml = br#"<w:document xmlns:w="urn:word"><w:t>Law &amp; order</w:t></w:document>"#;
        assert_eq!(
            xml_text_nodes(xml, "test document").unwrap(),
            "Law & order "
        );
    }

    #[test]
    fn joins_rich_text_runs_in_spreadsheet_shared_strings() {
        let xml = br#"<sst><si><r><t>Orbit</t></r><r><t> files</t></r></si></sst>"#;
        assert_eq!(parse_shared_strings(xml).unwrap(), vec!["Orbit files"]);
    }

    #[test]
    fn content_limit_keeps_utf8_boundaries() {
        let (text, truncated) = truncate_to_utf8_boundary("a雪b".into(), 2);
        assert_eq!(text, "a");
        assert!(truncated);
    }

    #[test]
    fn rejects_supported_documents_over_size_limit() {
        let error = match extract_file(Path::new("unused.pdf"), "pdf", MAX_DOCUMENT_BYTES + 1) {
            Err(error) => error,
            Ok(_) => panic!("oversized PDF should be rejected"),
        };
        assert!(error.contains("extraction limit"));
    }
}
