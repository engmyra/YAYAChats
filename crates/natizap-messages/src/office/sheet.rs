//! Excel workbooks read sheet by sheet, as tables of cached values.

use std::collections::HashMap;
use std::path::Path;

use super::{Block, Parts, Section, TextDocument, Xml, attr, capped, walk};

/// The most rows read from one sheet, and columns kept in a row.
const MAX_ROWS: usize = 10_000;
const MAX_COLUMNS: usize = 64;
/// Rows in one table block of a sheet.
const TABLE_CHUNK: usize = 50;

/// The shared strings of a workbook: each `si` element's written runs
/// together.
fn shared_strings(xml: &str) -> Vec<String> {
    let mut strings = Vec::new();
    let mut current: Option<String> = None;
    let mut in_text = false;
    walk(xml, &mut |event| match event {
        Xml::Start("si", _) => current = Some(String::new()),
        Xml::End("si") => {
            if let Some(text) = current.take() {
                strings.push(text);
            }
        }
        Xml::Start("t", _) => in_text = true,
        Xml::End("t") => in_text = false,
        Xml::Text(text) if in_text => {
            if let Some(current) = &mut current {
                current.push_str(&text);
            }
        }
        _ => {}
    });
    strings
}

/// A workbook's sheets: name and part, in workbook order. The part comes
/// from the workbook's relationships; a sheet whose relationship is
/// missing falls back to its number, as Excel numbers them.
fn sheets(parts: &mut Parts) -> Result<Vec<(String, String)>, String> {
    let Some(workbook) = parts.part("xl/workbook.xml")? else {
        return Err("This document is damaged, or is not an Excel document.".to_owned());
    };
    let mut targets: HashMap<String, String> = HashMap::new();
    if let Some(rels) = parts.part("xl/_rels/workbook.xml.rels")? {
        walk(&rels, &mut |event| {
            if let Xml::Empty("Relationship", attributes) | Xml::Start("Relationship", attributes) =
                event
                && let (Some(id), Some(target)) =
                    (attr(&attributes, "Id"), attr(&attributes, "Target"))
            {
                let target = target.trim_start_matches('/');
                let target = if target.starts_with("xl/") {
                    target.to_owned()
                } else {
                    format!("xl/{target}")
                };
                targets.insert(id.to_owned(), target);
            }
        });
    }
    let mut sheets = Vec::new();
    walk(&workbook, &mut |event| {
        if let Xml::Empty("sheet", attributes) | Xml::Start("sheet", attributes) = event {
            let name = attr(&attributes, "name").unwrap_or("Sheet").to_owned();
            // The relationship id is `r:id`; its local name is `id`,
            // and the sheet's own `sheetId` is a different number.
            let part = attr(&attributes, "id")
                .and_then(|id| targets.get(id).cloned())
                .unwrap_or_else(|| format!("xl/worksheets/sheet{}.xml", sheets.len() + 1));
            sheets.push((name, part));
        }
    });
    if sheets.is_empty() {
        return Err("This document is damaged, or is not an Excel document.".to_owned());
    }
    Ok(sheets)
}

/// The column a cell reference stands in, from its letters: `A1` is 0,
/// `AA1` is 26.
fn column_of(reference: &str) -> Option<usize> {
    let mut column = 0_usize;
    let mut letters = 0;
    for character in reference.chars() {
        if character.is_ascii_alphabetic() {
            column = column * 26 + (character.to_ascii_uppercase() as usize - 'A' as usize + 1);
            letters += 1;
        } else {
            break;
        }
    }
    (letters > 0).then(|| column - 1)
}

/// One sheet's rows. A cell shows its cached value: a formula's last
/// calculated answer, a shared string, or the number as stored — number
/// formats (dates, currency, percent) are the workbook's styling and are
/// not applied here.
fn sheet_rows(xml: &str, shared: &[String]) -> (Vec<Vec<String>>, bool) {
    let mut rows: Vec<Vec<String>> = Vec::new();
    let mut row: Option<Vec<String>> = None;
    // The cell being read: its column, its kind, and its text.
    let mut cell: Option<(usize, Option<String>, String)> = None;
    let mut in_value = false;
    let mut in_inline = false;
    let mut truncated = false;
    walk(xml, &mut |event| match event {
        Xml::Start("row", _) => {
            if rows.len() >= MAX_ROWS {
                truncated = true;
            }
            row = Some(Vec::new());
        }
        Xml::End("row") => {
            if let Some(row) = row.take()
                && rows.len() < MAX_ROWS
                && row.iter().any(|cell| !cell.trim().is_empty())
            {
                rows.push(row);
            }
        }
        Xml::Start("c", attributes) => {
            let column = attr(&attributes, "r")
                .and_then(column_of)
                .unwrap_or_else(|| row.as_ref().map_or(0, Vec::len));
            cell = Some((
                column,
                attr(&attributes, "t").map(str::to_owned),
                String::new(),
            ));
        }
        Xml::Empty("c", attributes) => {
            let column = attr(&attributes, "r")
                .and_then(column_of)
                .unwrap_or_else(|| row.as_ref().map_or(0, Vec::len));
            if let Some(row) = &mut row
                && column < MAX_COLUMNS
                && row.len() <= column
            {
                row.resize(column + 1, String::new());
            }
        }
        Xml::End("c") => {
            if let (Some(row), Some((column, kind, text))) = (&mut row, cell.take())
                && column < MAX_COLUMNS
            {
                let value = match kind.as_deref() {
                    Some("s") => text
                        .trim()
                        .parse::<usize>()
                        .ok()
                        .and_then(|index| shared.get(index).cloned())
                        .unwrap_or_default(),
                    Some("b") => match text.trim() {
                        "1" => "TRUE".to_owned(),
                        "0" => "FALSE".to_owned(),
                        other => other.to_owned(),
                    },
                    _ => text.trim().to_owned(),
                };
                if row.len() <= column {
                    row.resize(column + 1, String::new());
                }
                row[column] = value;
            }
        }
        Xml::Start("v", _) => in_value = true,
        Xml::End("v") => in_value = false,
        Xml::Start("is", _) => in_inline = true,
        Xml::End("is") => in_inline = false,
        Xml::Start("t", _) if in_inline => in_value = true,
        Xml::End("t") if in_inline => in_value = false,
        Xml::Text(text) if in_value => {
            if let Some((_, _, written)) = &mut cell {
                written.push_str(&text);
            }
        }
        _ => {}
    });
    (rows, truncated)
}

pub(super) fn read_xlsx(path: &Path) -> Result<TextDocument, String> {
    let mut parts = Parts::open(path)?;
    let shared = match parts.part("xl/sharedStrings.xml")? {
        Some(xml) => shared_strings(&xml),
        None => Vec::new(),
    };
    let mut sections = Vec::new();
    for (name, part) in sheets(&mut parts)? {
        let mut blocks = Vec::new();
        if let Some(xml) = parts.part(&part)? {
            let (rows, truncated) = sheet_rows(&xml, &shared);
            for chunk in rows.chunks(TABLE_CHUNK) {
                blocks.push(Block::Table(chunk.to_vec()));
            }
            if truncated {
                blocks.push(Block::Paragraph(format!(
                    "… only the first {MAX_ROWS} rows of this sheet are read here. \
                     Open it external to see it whole."
                )));
            }
        }
        sections.push(Section {
            title: Some(name),
            blocks,
        });
    }
    Ok(TextDocument {
        sections: capped(sections),
    })
}
