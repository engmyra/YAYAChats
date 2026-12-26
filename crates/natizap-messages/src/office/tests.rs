use std::io::Write as _;
use std::path::PathBuf;

use super::{Block, DocumentKind, read_text_document};

type TestResult = Result<(), Box<dyn std::error::Error>>;

/// A zip holding `parts`, written where a test can open it as a
/// document of `kind`.
fn document_file(
    name: &str,
    parts: &[(&str, &str)],
) -> Result<PathBuf, Box<dyn std::error::Error>> {
    let dir = std::env::temp_dir().join(format!("natizap-office-{}", std::process::id()));
    std::fs::create_dir_all(&dir)?;
    let file = dir.join(name);
    let mut zip = zip::ZipWriter::new(std::fs::File::create(&file)?);
    let options = zip::write::SimpleFileOptions::default()
        .compression_method(zip::CompressionMethod::Deflated);
    for (part, text) in parts {
        zip.start_file(*part, options)?;
        zip.write_all(text.as_bytes())?;
    }
    zip.finish()?;
    Ok(file)
}

#[test]
fn kinds_come_from_the_extension() {
    assert_eq!(DocumentKind::of_name("a.PDF"), Some(DocumentKind::Pdf));
    assert_eq!(DocumentKind::of_name("a.docx"), Some(DocumentKind::Docx));
    assert_eq!(DocumentKind::of_name("a.xlsx"), Some(DocumentKind::Xlsx));
    assert_eq!(DocumentKind::of_name("a.pptx"), Some(DocumentKind::Pptx));
    assert_eq!(DocumentKind::of_name("a.md"), Some(DocumentKind::Markdown));
    assert_eq!(DocumentKind::of_name("a.txt"), Some(DocumentKind::Text));
    assert_eq!(DocumentKind::of_name("a.doc"), None);
    assert_eq!(DocumentKind::of_name("a.zip"), None);
    assert_eq!(DocumentKind::of_name("no-extension"), None);
}

#[test]
fn reads_a_word_document_with_headings_table_and_header() -> TestResult {
    let file = document_file(
        "report.docx",
        &[
            (
                "word/document.xml",
                r#"<?xml version="1.0"?>
<w:document xmlns:w="urn:w"><w:body>
<w:p><w:pPr><w:pStyle w:val="Heading1"/></w:pPr><w:r><w:t>Site &amp; tower</w:t></w:r></w:p>
<w:p><w:r><w:t>Hello </w:t></w:r><w:r><w:t>Boss</w:t></w:r></w:p>
<w:tbl><w:tr><w:tc><w:p><w:r><w:t>Item</w:t></w:r></w:p></w:tc>
<w:tc><w:p><w:r><w:t>Qty</w:t></w:r></w:p></w:tc></w:tr>
<w:tr><w:tc><w:p><w:r><w:t>Pole</w:t></w:r></w:p></w:tc>
<w:tc><w:p><w:r><w:t>4</w:t></w:r></w:p></w:tc></w:tr></w:tbl>
</w:body></w:document>"#,
            ),
            (
                "word/header1.xml",
                r#"<w:hdr xmlns:w="urn:w"><w:p><w:r><w:t>Confidential</w:t></w:r></w:p></w:hdr>"#,
            ),
        ],
    )?;
    let document = read_text_document(&file, DocumentKind::Docx)?;
    assert_eq!(
        document.sections[0].blocks,
        vec![
            Block::Heading(1, "Site & tower".to_owned()),
            Block::Paragraph("Hello Boss".to_owned()),
            Block::Table(vec![
                vec!["Item".to_owned(), "Qty".to_owned()],
                vec!["Pole".to_owned(), "4".to_owned()],
            ]),
        ]
    );
    assert_eq!(document.sections[1].title.as_deref(), Some("Header"));
    assert!(document.plain_text().contains("Confidential"));
    Ok(())
}

#[test]
fn reads_a_workbook_by_sheet_with_shared_strings() -> TestResult {
    let file = document_file(
        "prices.xlsx",
        &[
            (
                "xl/workbook.xml",
                r#"<workbook xmlns:r="urn:r"><sheets>
<sheet name="Zone 1" sheetId="7" r:id="rId1"/>
<sheet name="Zone 2" sheetId="9" r:id="rId2"/>
</sheets></workbook>"#,
            ),
            (
                "xl/_rels/workbook.xml.rels",
                r#"<Relationships>
<Relationship Id="rId1" Target="worksheets/sheet1.xml"/>
<Relationship Id="rId2" Target="worksheets/sheet2.xml"/>
</Relationships>"#,
            ),
            (
                "xl/sharedStrings.xml",
                "<sst><si><t>Item</t></si><si><r><t>Mo</t></r><r><t>b</t></r></si></sst>",
            ),
            (
                "xl/worksheets/sheet1.xml",
                r#"<worksheet><sheetData>
<row r="1"><c r="A1" t="s"><v>0</v></c><c r="C1"><v>42.5</v></c></row>
<row r="2"><c r="A2" t="s"><v>1</v></c><c r="B2"><f>1+2</f><v>3</v></c>
<c r="C2" t="inlineStr"><is><t>per team</t></is></c></row>
</sheetData></worksheet>"#,
            ),
            (
                "xl/worksheets/sheet2.xml",
                r#"<worksheet><sheetData>
<row r="1"><c r="A1" t="str"><v>Second</v></c></row>
</sheetData></worksheet>"#,
            ),
        ],
    )?;
    let document = read_text_document(&file, DocumentKind::Xlsx)?;
    assert_eq!(document.sections.len(), 2);
    assert_eq!(document.sections[0].title.as_deref(), Some("Zone 1"));
    assert_eq!(
        document.sections[0].blocks,
        vec![Block::Table(vec![
            vec!["Item".to_owned(), String::new(), "42.5".to_owned()],
            vec!["Mob".to_owned(), "3".to_owned(), "per team".to_owned()],
        ])]
    );
    assert_eq!(document.sections[1].title.as_deref(), Some("Zone 2"));
    Ok(())
}

#[test]
fn reads_slides_in_number_order_with_titles() -> TestResult {
    let slide = |title: &str, body: &str| {
        format!(
            r#"<p:sld xmlns:p="urn:p" xmlns:a="urn:a"><p:cSld><p:spTree>
<p:sp><p:nvSpPr><p:nvPr><p:ph type="title"/></p:nvPr></p:nvSpPr>
<p:txBody><a:p><a:r><a:t>{title}</a:t></a:r></a:p></p:txBody></p:sp>
<p:sp><p:txBody><a:p><a:r><a:t>{body}</a:t></a:r></a:p></p:txBody></p:sp>
</p:spTree></p:cSld></p:sld>"#
        )
    };
    let file = document_file(
        "deck.pptx",
        &[
            ("ppt/slides/slide10.xml", &slide("Tenth", "last")),
            ("ppt/slides/slide2.xml", &slide("Second", "middle")),
            ("ppt/slides/slide1.xml", &slide("First", "start")),
        ],
    )?;
    let document = read_text_document(&file, DocumentKind::Pptx)?;
    let titles: Vec<&str> = document
        .sections
        .iter()
        .filter_map(|section| section.title.as_deref())
        .collect();
    assert_eq!(titles, vec!["Slide 1", "Slide 2", "Slide 3"]);
    assert_eq!(
        document.sections[0].blocks,
        vec![
            Block::Heading(1, "First".to_owned()),
            Block::Paragraph("start".to_owned()),
        ]
    );
    assert_eq!(
        document.sections[2].blocks[0],
        Block::Heading(1, "Tenth".to_owned())
    );
    Ok(())
}

#[test]
fn reads_markdown_and_text() -> TestResult {
    let dir = std::env::temp_dir().join(format!("natizap-office-{}", std::process::id()));
    std::fs::create_dir_all(&dir)?;
    let markdown = dir.join("notes.md");
    std::fs::write(
        &markdown,
        "# Plan\n\nSee [the file](https://example.test) **now**.\n\n- one\n- two\n\n\
         | A | B |\n|---|---|\n| 1 | 2 |\n\n```\ncode <here>\n```\n",
    )?;
    let document = read_text_document(&markdown, DocumentKind::Markdown)?;
    assert_eq!(
        document.sections[0].blocks,
        vec![
            Block::Heading(1, "Plan".to_owned()),
            Block::Paragraph("See the file now.".to_owned()),
            Block::Item("one".to_owned()),
            Block::Item("two".to_owned()),
            Block::Table(vec![
                vec!["A".to_owned(), "B".to_owned()],
                vec!["1".to_owned(), "2".to_owned()],
            ]),
            Block::Code("code <here>".to_owned()),
        ]
    );

    // A Windows text file: UTF-16 with its byte order mark.
    let text = dir.join("notes.txt");
    let mut bytes = vec![0xff, 0xfe];
    for unit in "First\r\n\r\nSecond".encode_utf16() {
        bytes.extend(unit.to_le_bytes());
    }
    std::fs::write(&text, bytes)?;
    let document = read_text_document(&text, DocumentKind::Text)?;
    assert_eq!(
        document.sections[0].blocks,
        vec![
            Block::Paragraph("First".to_owned()),
            Block::Paragraph("Second".to_owned()),
        ]
    );
    Ok(())
}

#[test]
fn a_file_that_is_not_the_kind_it_says_says_so() -> TestResult {
    let dir = std::env::temp_dir().join(format!("natizap-office-{}", std::process::id()));
    std::fs::create_dir_all(&dir)?;
    let file = dir.join("fake.docx");
    std::fs::write(&file, b"not a zip")?;
    assert!(read_text_document(&file, DocumentKind::Docx).is_err());
    Ok(())
}
