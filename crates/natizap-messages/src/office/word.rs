//! Word and PowerPoint parts read as paragraphs, headings and tables.

use std::path::Path;

use super::{Block, Parts, Section, TextDocument, Xml, attr, capped, walk};

/// The paragraphs of a `WordprocessingML` or `DrawingML` part: each `p`
/// element's written runs (`t`), with tabs and breaks kept, the
/// paragraph style of a Word paragraph, and whether a slide paragraph
/// stands in the title placeholder. Tables in a Word part come back as
/// table blocks in place.
#[expect(
    clippy::too_many_lines,
    reason = "one walk over a part, its table and paragraph state together"
)]
fn paragraphs(xml: &str, word: bool) -> Vec<Block> {
    let mut blocks = Vec::new();
    // The paragraph being read: its text, style and title flag.
    let mut current: Option<(String, Option<String>, bool)> = None;
    let mut in_text = false;
    let mut in_title_shape = false;
    let mut shape_depth = 0_usize;
    // A Word table being read: rows of cells, each cell its paragraphs.
    let mut table: Option<Vec<Vec<String>>> = None;
    let mut row: Option<Vec<String>> = None;
    let mut cell: Option<Vec<String>> = None;

    let finish_paragraph = |current: &mut Option<(String, Option<String>, bool)>,
                            table: &Option<Vec<Vec<String>>>,
                            cell: &mut Option<Vec<String>>,
                            blocks: &mut Vec<Block>| {
        let Some((text, style, title)) = current.take() else {
            return;
        };
        let text = text.trim().to_owned();
        if text.is_empty() {
            return;
        }
        if table.is_some() {
            if let Some(cell) = cell {
                cell.push(text);
            }
            return;
        }
        let heading = style.as_deref().and_then(heading_level);
        if title {
            blocks.push(Block::Heading(1, text));
        } else if let Some(level) = heading {
            blocks.push(Block::Heading(level, text));
        } else if style
            .as_deref()
            .is_some_and(|style| style.to_ascii_lowercase().contains("list"))
        {
            blocks.push(Block::Item(text));
        } else {
            blocks.push(Block::Paragraph(text));
        }
    };

    walk(xml, &mut |event| match event {
        Xml::Start("tbl", _) if word => table = Some(Vec::new()),
        Xml::End("tbl") if word => {
            if let Some(rows) = table.take()
                && !rows.is_empty()
            {
                blocks.push(Block::Table(rows));
            }
        }
        Xml::Start("tr", _) if table.is_some() => row = Some(Vec::new()),
        Xml::End("tr") if table.is_some() => {
            if let (Some(rows), Some(row)) = (&mut table, row.take())
                && !row.is_empty()
            {
                rows.push(row);
            }
        }
        Xml::Start("tc", _) if table.is_some() => cell = Some(Vec::new()),
        Xml::End("tc") if table.is_some() => {
            if let (Some(row), Some(cell)) = (&mut row, cell.take()) {
                row.push(cell.join("\n"));
            }
        }
        Xml::Start("sp", _) if !word => {
            shape_depth += 1;
            in_title_shape = false;
        }
        Xml::End("sp") if !word => {
            shape_depth = shape_depth.saturating_sub(1);
            if shape_depth == 0 {
                in_title_shape = false;
            }
        }
        Xml::Empty("ph", attributes) if !word => {
            if matches!(attr(&attributes, "type"), Some("title" | "ctrTitle")) {
                in_title_shape = true;
            }
        }
        Xml::Start("p", _) => {
            current = Some((String::new(), None, in_title_shape));
        }
        Xml::End("p") => {
            finish_paragraph(&mut current, &table, &mut cell, &mut blocks);
        }
        Xml::Start("pStyle", attributes) | Xml::Empty("pStyle", attributes) if word => {
            if let Some((_, style, _)) = &mut current {
                *style = attr(&attributes, "val").map(str::to_owned);
            }
        }
        Xml::Start("t", _) => in_text = true,
        Xml::End("t") => in_text = false,
        Xml::Empty("tab", _) => {
            if let Some((text, _, _)) = &mut current {
                text.push('\t');
            }
        }
        Xml::Empty("br" | "cr", _) => {
            if let Some((text, _, _)) = &mut current {
                text.push('\n');
            }
        }
        Xml::Text(text) => {
            if in_text && let Some((written, _, _)) = &mut current {
                written.push_str(&text);
            }
        }
        _ => {}
    });
    blocks
}

/// The heading level of a Word paragraph style: `Heading1`, `Heading 2`,
/// `Title`.
fn heading_level(style: &str) -> Option<u8> {
    let style = style.trim().to_ascii_lowercase();
    if style == "title" {
        return Some(1);
    }
    let level = style.strip_prefix("heading")?.trim().parse::<u8>().ok()?;
    (1..=6).contains(&level).then_some(level)
}

pub(super) fn read_docx(path: &Path) -> Result<TextDocument, String> {
    let mut parts = Parts::open(path)?;
    let Some(document) = parts.part("word/document.xml")? else {
        return Err("This document is damaged, or is not a Word document.".to_owned());
    };
    let mut sections = vec![Section {
        title: None,
        blocks: paragraphs(&document, true),
    }];
    // Headers, footers and footnotes hold words too; they follow the
    // body under their own names rather than being dropped in silence.
    for (prefix, title) in [
        ("word/header", "Header"),
        ("word/footer", "Footer"),
        ("word/footnotes", "Footnotes"),
        ("word/endnotes", "Endnotes"),
    ] {
        for name in parts.names(prefix, ".xml") {
            if let Some(xml) = parts.part(&name)? {
                let blocks = paragraphs(&xml, true);
                if !blocks.is_empty() {
                    sections.push(Section {
                        title: Some(title.to_owned()),
                        blocks,
                    });
                }
            }
        }
    }
    Ok(TextDocument {
        sections: capped(sections),
    })
}

pub(super) fn read_pptx(path: &Path) -> Result<TextDocument, String> {
    let mut parts = Parts::open(path)?;
    let slides = parts.names("ppt/slides/slide", ".xml");
    if slides.is_empty() {
        return Err("This document is damaged, or is not a PowerPoint document.".to_owned());
    }
    let mut sections = Vec::new();
    for (index, name) in slides.iter().enumerate() {
        let blocks = match parts.part(name)? {
            Some(xml) => paragraphs(&xml, false),
            None => Vec::new(),
        };
        sections.push(Section {
            title: Some(format!("Slide {}", index + 1)),
            blocks,
        });
    }
    Ok(TextDocument {
        sections: capped(sections),
    })
}
