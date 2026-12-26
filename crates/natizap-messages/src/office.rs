//! Office and plain-text documents read inside the app: the words of a
//! `.docx`, `.xlsx` or `.pptx` (a zip of XML, read with `zip` and
//! `quick-xml`, both already in the tree), and of Markdown and text
//! files, as sections of blocks the reader draws. This is a reader, not
//! Office: layout, pictures, charts, formulas as written, number
//! formats and slide positions are not reproduced; the text, headings,
//! lists, tables, sheets and slides are.

use std::io::Read as _;
use std::path::Path;

use quick_xml::XmlVersion;
use quick_xml::events::Event;
use quick_xml::reader::Reader;

/// A document kind the reader opens inside the app.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum DocumentKind {
    Pdf,
    Docx,
    Xlsx,
    Pptx,
    Markdown,
    Text,
}

impl DocumentKind {
    /// The kind of the file at `path`, by its extension; `None` for a
    /// file the reader does not open, which keeps going to the system's
    /// app as before.
    #[must_use]
    pub(crate) fn of_path(path: &Path) -> Option<Self> {
        path.extension()
            .and_then(|extension| extension.to_str())
            .and_then(Self::of_extension)
    }

    /// The kind of a document named `name`, by its extension.
    #[must_use]
    pub(crate) fn of_name(name: &str) -> Option<Self> {
        name.rsplit_once('.')
            .and_then(|(_, extension)| Self::of_extension(extension))
    }

    fn of_extension(extension: &str) -> Option<Self> {
        match extension.to_ascii_lowercase().as_str() {
            "pdf" => Some(Self::Pdf),
            "docx" => Some(Self::Docx),
            "xlsx" => Some(Self::Xlsx),
            "pptx" => Some(Self::Pptx),
            "md" | "markdown" => Some(Self::Markdown),
            "txt" => Some(Self::Text),
            _ => None,
        }
    }

    /// Whether it is drawn page by page, rather than read as text.
    #[must_use]
    pub(crate) fn is_pdf(self) -> bool {
        self == Self::Pdf
    }
}

/// One part of a text document: a sheet, a slide, a header, or the whole
/// document when it has no parts.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Section {
    pub(crate) title: Option<String>,
    pub(crate) blocks: Vec<Block>,
}

/// One piece of a text document, in reading order.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Block {
    Heading(u8, String),
    Paragraph(String),
    Item(String),
    Code(String),
    /// Rows of cells; a sheet is cut into chunks of rows so the reader
    /// can show the first chunks and offer the rest.
    Table(Vec<Vec<String>>),
}

impl Block {
    /// How much of the reader's first showing this block takes: a table
    /// chunk counts by its rows, anything else by one.
    #[must_use]
    pub(crate) fn weight(&self) -> usize {
        match self {
            Self::Table(rows) => rows.len().max(1),
            _ => 1,
        }
    }

    fn plain(&self, out: &mut String) {
        match self {
            Self::Heading(_, text) | Self::Paragraph(text) | Self::Code(text) => {
                out.push_str(text);
                out.push_str("\n\n");
            }
            Self::Item(text) => {
                out.push_str("- ");
                out.push_str(text);
                out.push('\n');
            }
            Self::Table(rows) => {
                for row in rows {
                    out.push_str(&row.join("\t"));
                    out.push('\n');
                }
                out.push('\n');
            }
        }
    }
}

/// A document read as text.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct TextDocument {
    pub(crate) sections: Vec<Section>,
}

impl TextDocument {
    /// The whole document as plain text, for copying.
    #[must_use]
    pub(crate) fn plain_text(&self) -> String {
        let mut out = String::new();
        for section in &self.sections {
            if let Some(title) = &section.title {
                out.push_str(title);
                out.push_str("\n\n");
            }
            for block in &section.blocks {
                block.plain(&mut out);
            }
        }
        out.trim_end().to_owned()
    }

    fn is_empty(&self) -> bool {
        self.sections
            .iter()
            .all(|section| section.blocks.is_empty())
    }
}

/// The most one XML part of an Office file may expand to: the file came
/// from whoever sent it, and a small zip must not expand without bound.
const MAX_PART: u64 = 64 * 1024 * 1024;
/// The most text one document is read into, in characters.
const MAX_CHARS: usize = 4_000_000;
/// The most blocks one document is read into.
const MAX_BLOCKS: usize = 20_000;

/// Reads the text document at `path`. Blocks while it reads; run it off
/// the UI thread.
///
/// # Errors
///
/// Fails with the reader's reason when the file cannot be read, is not
/// the kind its name says, or holds no text this reader can show.
pub(crate) fn read_text_document(path: &Path, kind: DocumentKind) -> Result<TextDocument, String> {
    let document = match kind {
        DocumentKind::Pdf => return Err("A PDF is drawn page by page.".to_owned()),
        DocumentKind::Docx => word::read_docx(path)?,
        DocumentKind::Xlsx => sheet::read_xlsx(path)?,
        DocumentKind::Pptx => word::read_pptx(path)?,
        DocumentKind::Markdown => plain::read_markdown(path)?,
        DocumentKind::Text => plain::read_plain(path)?,
    };
    if document.is_empty() {
        return Err(
            "No readable text was found in this document. Open it external to see it whole."
                .to_owned(),
        );
    }
    Ok(document)
}

/// Keeps a read document inside the caps, saying so where it was cut.
fn capped(mut sections: Vec<Section>) -> Vec<Section> {
    let mut chars = 0_usize;
    let mut blocks = 0_usize;
    let mut cut = false;
    for section in &mut sections {
        section.blocks.retain(|block| {
            if cut {
                return false;
            }
            blocks += 1;
            chars += block_chars(block);
            if blocks > MAX_BLOCKS || chars > MAX_CHARS {
                cut = true;
                return false;
            }
            true
        });
    }
    sections.retain(|section| !section.blocks.is_empty() || section.title.is_some());
    if cut {
        sections.push(Section {
            title: None,
            blocks: vec![Block::Paragraph(
                "… the rest of this document was not read here. Open it external to see it whole."
                    .to_owned(),
            )],
        });
    }
    sections
}

fn block_chars(block: &Block) -> usize {
    match block {
        Block::Heading(_, text)
        | Block::Paragraph(text)
        | Block::Item(text)
        | Block::Code(text) => text.chars().count(),
        Block::Table(rows) => rows
            .iter()
            .flat_map(|row| row.iter())
            .map(|cell| cell.chars().count())
            .sum(),
    }
}

/// An Office file opened as the zip it is.
struct Parts {
    zip: zip::ZipArchive<std::fs::File>,
}

impl Parts {
    fn open(path: &Path) -> Result<Self, String> {
        let file =
            std::fs::File::open(path).map_err(|_| "The file could not be read.".to_owned())?;
        let zip = zip::ZipArchive::new(file).map_err(|_| {
            "This document is damaged, or is not the kind its name says.".to_owned()
        })?;
        Ok(Self { zip })
    }

    /// The XML part at `name`, as text; `None` when the file has no such
    /// part. A part expanding past the cap is refused, not read whole.
    fn part(&mut self, name: &str) -> Result<Option<String>, String> {
        let Ok(mut entry) = self.zip.by_name(name) else {
            return Ok(None);
        };
        if entry.size() > MAX_PART {
            return Err("This document is too large to read here.".to_owned());
        }
        let mut bytes = Vec::new();
        entry
            .by_ref()
            .take(MAX_PART + 1)
            .read_to_end(&mut bytes)
            .map_err(|_| "This document could not be read.".to_owned())?;
        if bytes.len() as u64 > MAX_PART {
            return Err("This document is too large to read here.".to_owned());
        }
        Ok(Some(String::from_utf8_lossy(&bytes).into_owned()))
    }

    /// The names of the parts under `prefix` ending in `suffix`, sorted
    /// by the number in the name, so slide 2 comes before slide 10.
    fn names(&mut self, prefix: &str, suffix: &str) -> Vec<String> {
        let mut names: Vec<String> = self
            .zip
            .file_names()
            .filter_map(Result::ok)
            .map(std::borrow::Cow::into_owned)
            .filter(|name| name.starts_with(prefix) && name.ends_with(suffix))
            .collect();
        names.sort_by_key(|name| {
            name.chars()
                .filter(char::is_ascii_digit)
                .collect::<String>()
                .parse::<usize>()
                .unwrap_or(0)
        });
        names
    }
}

/// One thing in an XML part, with names cut to their local part, so
/// `w:p`, `a:p` and `p` all read as `p`.
enum Xml<'a> {
    Start(&'a str, Vec<(String, String)>),
    Empty(&'a str, Vec<(String, String)>),
    End(&'a str),
    Text(String),
}

fn local(name: &[u8]) -> &str {
    let name = std::str::from_utf8(name).unwrap_or("");
    name.rsplit(':').next().unwrap_or(name)
}

fn attributes(start: &quick_xml::events::BytesStart<'_>) -> Vec<(String, String)> {
    start
        .attributes()
        .filter_map(Result::ok)
        .map(|attribute| {
            (
                local(attribute.key.as_ref()).to_owned(),
                attribute
                    .normalized_value(XmlVersion::Implicit1_0)
                    .map_or_default(std::borrow::Cow::into_owned),
            )
        })
        .collect()
}

fn attr<'a>(attributes: &'a [(String, String)], name: &str) -> Option<&'a str> {
    attributes
        .iter()
        .find(|(key, _)| key == name)
        .map(|(_, value)| value.as_str())
}

/// Walks the XML in `text`, handing each thing to `seen`. A part that
/// stops parsing is walked as far as it got: half a document read is
/// better than none, and the caller still says when nothing was found.
fn walk(text: &str, seen: &mut impl FnMut(Xml<'_>)) {
    let mut reader = Reader::from_str(text);
    loop {
        match reader.read_event() {
            Ok(Event::Start(start)) => {
                let name = local(start.name().as_ref()).to_owned();
                seen(Xml::Start(&name, attributes(&start)));
            }
            Ok(Event::Empty(start)) => {
                let name = local(start.name().as_ref()).to_owned();
                seen(Xml::Empty(&name, attributes(&start)));
            }
            Ok(Event::End(end)) => {
                let name = local(end.name().as_ref()).to_owned();
                seen(Xml::End(&name));
            }
            Ok(Event::Text(text)) => {
                if let Ok(text) = text.decode() {
                    seen(Xml::Text(text.into_owned()));
                }
            }
            Ok(Event::CData(text)) => {
                if let Ok(text) = text.decode() {
                    seen(Xml::Text(text.into_owned()));
                }
            }
            Ok(Event::GeneralRef(reference)) => {
                if let Ok(name) = reference.decode() {
                    seen(Xml::Text(entity(&name)));
                }
            }
            Ok(Event::Eof) | Err(_) => break,
            Ok(_) => {}
        }
    }
}

/// What an entity reference stands for: the five XML names and a
/// character reference; anything else is kept as written.
fn entity(name: &str) -> String {
    match name {
        "amp" => "&".to_owned(),
        "lt" => "<".to_owned(),
        "gt" => ">".to_owned(),
        "quot" => "\"".to_owned(),
        "apos" => "'".to_owned(),
        _ => {
            let code = name
                .strip_prefix("#x")
                .or_else(|| name.strip_prefix("#X"))
                .and_then(|hex| u32::from_str_radix(hex, 16).ok())
                .or_else(|| {
                    name.strip_prefix('#')
                        .and_then(|decimal| decimal.parse::<u32>().ok())
                });
            code.and_then(char::from_u32)
                .map_or_else(|| format!("&{name};"), |character| character.to_string())
        }
    }
}

mod plain;
mod sheet;
mod word;

#[cfg(test)]
mod tests;
