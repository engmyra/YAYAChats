//! Markdown and plain text read as blocks.

use std::path::Path;

use super::{Block, MAX_PART, Section, TextDocument, capped};

/// A text file's words: UTF-8, or UTF-16 when its byte order mark says
/// so, as Windows editors write it.
fn read_text_file(path: &Path) -> Result<String, String> {
    let bytes = std::fs::read(path).map_err(|_| "The file could not be read.".to_owned())?;
    if bytes.len() as u64 > MAX_PART {
        return Err("This document is too large to read here.".to_owned());
    }
    let text = if bytes.starts_with(&[0xff, 0xfe]) {
        let units: Vec<u16> = bytes[2..]
            .as_chunks::<2>()
            .0
            .iter()
            .map(|pair| u16::from_le_bytes(*pair))
            .collect();
        String::from_utf16_lossy(&units)
    } else if bytes.starts_with(&[0xfe, 0xff]) {
        let units: Vec<u16> = bytes[2..]
            .as_chunks::<2>()
            .0
            .iter()
            .map(|pair| u16::from_be_bytes(*pair))
            .collect();
        String::from_utf16_lossy(&units)
    } else {
        String::from_utf8_lossy(bytes.strip_prefix(&[0xef, 0xbb, 0xbf]).unwrap_or(&bytes))
            .into_owned()
    };
    Ok(text.replace("\r\n", "\n").replace('\r', "\n"))
}

pub(super) fn read_plain(path: &Path) -> Result<TextDocument, String> {
    let text = read_text_file(path)?;
    let blocks = text
        .split("\n\n")
        .map(str::trim)
        .filter(|paragraph| !paragraph.is_empty())
        .map(|paragraph| Block::Paragraph(paragraph.to_owned()))
        .collect();
    Ok(TextDocument {
        sections: capped(vec![Section {
            title: None,
            blocks,
        }]),
    })
}

/// Markdown read as blocks: headings, lists, quotes, code fences and
/// tables keep their shape; emphasis and link marks are taken off the
/// words. It is a reading of the file, not a rendering of every
/// Markdown rule.
pub(super) fn read_markdown(path: &Path) -> Result<TextDocument, String> {
    let text = read_text_file(path)?;
    let mut blocks = Vec::new();
    let mut paragraph: Vec<String> = Vec::new();
    let mut code: Option<Vec<String>> = None;
    let mut table: Vec<Vec<String>> = Vec::new();
    let flush_paragraph = |paragraph: &mut Vec<String>, blocks: &mut Vec<Block>| {
        if !paragraph.is_empty() {
            blocks.push(Block::Paragraph(inline(&paragraph.join(" "))));
            paragraph.clear();
        }
    };
    let flush_table = |table: &mut Vec<Vec<String>>, blocks: &mut Vec<Block>| {
        if !table.is_empty() {
            blocks.push(Block::Table(std::mem::take(table)));
        }
    };
    for line in text.lines() {
        let trimmed = line.trim();
        if let Some(fence) = code.as_mut() {
            if trimmed.starts_with("```") || trimmed.starts_with("~~~") {
                blocks.push(Block::Code(fence.join("\n")));
                code = None;
            } else {
                fence.push(line.to_owned());
            }
            continue;
        }
        if trimmed.starts_with("```") || trimmed.starts_with("~~~") {
            flush_paragraph(&mut paragraph, &mut blocks);
            flush_table(&mut table, &mut blocks);
            code = Some(Vec::new());
            continue;
        }
        if trimmed.is_empty() {
            flush_paragraph(&mut paragraph, &mut blocks);
            flush_table(&mut table, &mut blocks);
            continue;
        }
        if trimmed.starts_with('|') && trimmed.ends_with('|') && trimmed.len() > 1 {
            flush_paragraph(&mut paragraph, &mut blocks);
            let cells: Vec<String> = trimmed[1..trimmed.len() - 1]
                .split('|')
                .map(|cell| inline(cell.trim()))
                .collect();
            // The separator row under a table's head is not a row.
            if !cells
                .iter()
                .all(|cell| !cell.is_empty() && cell.chars().all(|c| c == '-' || c == ':'))
            {
                table.push(cells);
            }
            continue;
        }
        flush_table(&mut table, &mut blocks);
        let hashes = trimmed.chars().take_while(|c| *c == '#').count();
        if (1..=6).contains(&hashes) && trimmed[hashes..].starts_with(' ') {
            flush_paragraph(&mut paragraph, &mut blocks);
            blocks.push(Block::Heading(
                u8::try_from(hashes).unwrap_or(6),
                inline(trimmed[hashes..].trim()),
            ));
        } else if let Some(item) = list_item(trimmed) {
            flush_paragraph(&mut paragraph, &mut blocks);
            blocks.push(Block::Item(inline(item)));
        } else if let Some(quote) = trimmed.strip_prefix('>') {
            flush_paragraph(&mut paragraph, &mut blocks);
            blocks.push(Block::Paragraph(inline(quote.trim())));
        } else if trimmed.chars().all(|c| c == '-' || c == '*' || c == '_') && trimmed.len() >= 3 {
            flush_paragraph(&mut paragraph, &mut blocks);
        } else {
            paragraph.push(trimmed.to_owned());
        }
    }
    if let Some(fence) = code {
        blocks.push(Block::Code(fence.join("\n")));
    }
    flush_paragraph(&mut paragraph, &mut blocks);
    flush_table(&mut table, &mut blocks);
    Ok(TextDocument {
        sections: capped(vec![Section {
            title: None,
            blocks,
        }]),
    })
}

/// The words of a Markdown list line, bullet or numbered.
fn list_item(line: &str) -> Option<&str> {
    for bullet in ["- ", "* ", "+ "] {
        if let Some(item) = line.strip_prefix(bullet) {
            return Some(item.trim());
        }
    }
    let digits = line.chars().take_while(char::is_ascii_digit).count();
    if digits > 0 && (line[digits..].starts_with(". ") || line[digits..].starts_with(") ")) {
        return Some(line[digits + 2..].trim());
    }
    None
}

/// Markdown inline marks taken off: emphasis, code ticks, links and
/// images keep their words.
fn inline(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(character) = chars.next() {
        match character {
            '*' | '`' | '~' => {}
            '!' if chars.peek() == Some(&'[') => {}
            '[' => {
                let mut label = String::new();
                let mut closed = false;
                for next in chars.by_ref() {
                    if next == ']' {
                        closed = true;
                        break;
                    }
                    label.push(next);
                }
                if closed && chars.peek() == Some(&'(') {
                    // The address is dropped; the words stay.
                    let mut depth = 0;
                    for next in chars.by_ref() {
                        match next {
                            '(' => depth += 1,
                            ')' => {
                                depth -= 1;
                                if depth == 0 {
                                    break;
                                }
                            }
                            _ => {}
                        }
                    }
                    out.push_str(&label);
                } else {
                    out.push('[');
                    out.push_str(&label);
                    if closed {
                        out.push(']');
                    }
                }
            }
            _ => out.push(character),
        }
    }
    out.trim().to_owned()
}
