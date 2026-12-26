//! Dependency-free XLSX (SpreadsheetML) writer using a stored-entry ZIP container.

use seda_bom::BomReport;

fn crc32(data: &[u8]) -> u32 {
    let mut crc: u32 = 0xFFFF_FFFF;
    for &b in data {
        crc ^= b as u32;
        for _ in 0..8 {
            let mask = if crc & 1 != 0 { 0xEDB8_8320 } else { 0 };
            crc = (crc >> 1) ^ mask;
        }
    }
    !crc
}

fn xml_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            // XML 1.0 forbids most control characters.
            c if (c as u32) < 0x20 && c != '\n' && c != '\r' && c != '\t' => out.push(' '),
            c => out.push(c),
        }
    }
    out
}

fn col_name(mut idx: usize) -> String {
    // 1-based column index -> A, B, ..., Z, AA, AB, ...
    let mut chars = Vec::new();
    while idx > 0 {
        idx -= 1;
        chars.push((b'A' + (idx % 26) as u8) as char);
        idx /= 26;
    }
    chars.iter().rev().collect()
}

enum Cell {
    S(String),
    N(i64),
}

fn sheet_xml(rows: &[Vec<Cell>], col_widths: &[f64], auto_filter: Option<&str>) -> String {
    let mut s = String::new();
    s.push_str("<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n");
    s.push_str("<worksheet xmlns=\"http://schemas.openxmlformats.org/spreadsheetml/2006/main\">");
    s.push_str("<sheetViews><sheetView workbookViewId=\"0\"><pane ySplit=\"1\" topLeftCell=\"A2\" activePane=\"bottomLeft\" state=\"frozen\"/></sheetView></sheetViews>");
    if !col_widths.is_empty() {
        s.push_str("<cols>");
        for (i, w) in col_widths.iter().enumerate() {
            let c = i + 1;
            s.push_str(&format!("<col min=\"{c}\" max=\"{c}\" width=\"{w}\" customWidth=\"1\"/>"));
        }
        s.push_str("</cols>");
    }
    s.push_str("<sheetData>");
    for (ri, row) in rows.iter().enumerate() {
        let r = ri + 1;
        s.push_str(&format!("<row r=\"{r}\">"));
        for (ci, cell) in row.iter().enumerate() {
            let refname = format!("{}{}", col_name(ci + 1), r);
            match cell {
                Cell::S(v) => {
                    let style = if ri == 0 { " s=\"1\"" } else { "" };
                    s.push_str(&format!(
                        "<c r=\"{refname}\"{style} t=\"inlineStr\"><is><t xml:space=\"preserve\">{}</t></is></c>",
                        xml_escape(v)
                    ));
                }
                Cell::N(v) => {
                    let style = if ri == 0 { " s=\"1\"" } else { "" };
                    s.push_str(&format!("<c r=\"{refname}\"{style}><v>{v}</v></c>"));
                }
            }
        }
        s.push_str("</row>");
    }
    s.push_str("</sheetData>");
    if let Some(f) = auto_filter {
        s.push_str(&format!("<autoFilter ref=\"{}\"/>", f));
    }
    s.push_str("</worksheet>");
    s
}

struct ZipFile {
    name: String,
    data: Vec<u8>,
    crc: u32,
    offset: u32,
}

fn stored_zip(files: &[(String, Vec<u8>)]) -> Vec<u8> {
    let mut out: Vec<u8> = Vec::new();
    let mut entries: Vec<ZipFile> = Vec::new();
    // Fixed DOS timestamp 2026-01-01 00:00:00 for deterministic archives.
    let dos_time: u16 = 0;
    let dos_date: u16 = ((2026u16 - 1980) << 9) | (1 << 5) | 1;
    for (name, data) in files {
        let offset = out.len() as u32;
        let crc = crc32(data);
        let name_bytes = name.as_bytes();
        let size = data.len() as u32;
        out.extend_from_slice(&0x0403_4B50u32.to_le_bytes()); // local header signature
        out.extend_from_slice(&20u16.to_le_bytes()); // version needed
        out.extend_from_slice(&0x0800u16.to_le_bytes()); // UTF-8 flag
        out.extend_from_slice(&0u16.to_le_bytes()); // stored
        out.extend_from_slice(&dos_time.to_le_bytes());
        out.extend_from_slice(&dos_date.to_le_bytes());
        out.extend_from_slice(&crc.to_le_bytes());
        out.extend_from_slice(&size.to_le_bytes());
        out.extend_from_slice(&size.to_le_bytes());
        out.extend_from_slice(&(name_bytes.len() as u16).to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes()); // extra len
        out.extend_from_slice(name_bytes);
        out.extend_from_slice(data);
        entries.push(ZipFile {
            name: name.clone(),
            data: data.clone(),
            crc,
            offset,
        });
    }
    let cd_start = out.len() as u32;
    for e in &entries {
        let name_bytes = e.name.as_bytes();
        out.extend_from_slice(&0x0201_4B50u32.to_le_bytes()); // central directory signature
        out.extend_from_slice(&20u16.to_le_bytes()); // version made by
        out.extend_from_slice(&20u16.to_le_bytes()); // version needed
        out.extend_from_slice(&0x0800u16.to_le_bytes()); // flags
        out.extend_from_slice(&0u16.to_le_bytes()); // stored
        out.extend_from_slice(&dos_time.to_le_bytes());
        out.extend_from_slice(&dos_date.to_le_bytes());
        out.extend_from_slice(&e.crc.to_le_bytes());
        out.extend_from_slice(&(e.data.len() as u32).to_le_bytes());
        out.extend_from_slice(&(e.data.len() as u32).to_le_bytes());
        out.extend_from_slice(&(name_bytes.len() as u16).to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes()); // extra
        out.extend_from_slice(&0u16.to_le_bytes()); // comment
        out.extend_from_slice(&0u16.to_le_bytes()); // disk start
        out.extend_from_slice(&0u16.to_le_bytes()); // internal attrs
        out.extend_from_slice(&0u32.to_le_bytes()); // external attrs
        out.extend_from_slice(&e.offset.to_le_bytes());
        out.extend_from_slice(name_bytes);
    }
    let cd_size = out.len() as u32 - cd_start;
    out.extend_from_slice(&0x0605_4B50u32.to_le_bytes()); // EOCD
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&(entries.len() as u16).to_le_bytes());
    out.extend_from_slice(&(entries.len() as u16).to_le_bytes());
    out.extend_from_slice(&cd_size.to_le_bytes());
    out.extend_from_slice(&cd_start.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes()); // comment len
    out
}

/// Build an Excel `.xlsx` workbook with "BOM" and "Issues" sheets.
pub fn bom_to_xlsx(report: &BomReport) -> Result<Vec<u8>, String> {
    let headers = [
        "Item",
        "Quantity",
        "References",
        "Value",
        "MPN",
        "LCSC",
        "Manufacturer",
        "Package",
        "Footprint",
        "Description",
        "Lifecycle",
        "SourcingVerified",
        "DNP",
        "Alternates",
        "SourcingNote",
    ];
    let mut rows: Vec<Vec<Cell>> = Vec::new();
    rows.push(headers.iter().map(|h| Cell::S((*h).to_string())).collect());
    for r in &report.rows {
        rows.push(vec![
            Cell::N(r.item as i64),
            Cell::N(r.quantity as i64),
            Cell::S(r.refs.join(" ")),
            Cell::S(r.value.clone()),
            Cell::S(r.mpn.clone()),
            Cell::S(r.lcsc.clone()),
            Cell::S(r.manufacturer.clone()),
            Cell::S(r.package.clone()),
            Cell::S(r.footprint_id.clone()),
            Cell::S(r.description.clone()),
            Cell::S(r.lifecycle.clone()),
            Cell::S(if r.sourcing_verified { "yes".into() } else { "no".into() }),
            Cell::S(r.dnp_refs.join(" ")),
            Cell::S(r.alternates.join(" ")),
            Cell::S(r.sourcing_note.clone()),
        ]);
    }
    let widths = [6.0, 9.0, 22.0, 16.0, 22.0, 14.0, 24.0, 16.0, 18.0, 40.0, 12.0, 16.0, 14.0, 18.0, 40.0];
    let last_col = col_name(headers.len());
    let filter = format!("A1:{}{}", last_col, rows.len().max(1));
    let bom_sheet = sheet_xml(&rows, &widths, Some(&filter));

    let mut issues: Vec<Vec<Cell>> = vec![vec![
        Cell::S("Severity".into()),
        Cell::S("Code".into()),
        Cell::S("Message".into()),
    ]];
    for i in &report.issues {
        issues.push(vec![
            Cell::S(i.severity.clone()),
            Cell::S(i.code.clone()),
            Cell::S(i.message.clone()),
        ]);
    }
    let issues_sheet = sheet_xml(&issues, &[10.0, 24.0, 90.0], Some(&format!("A1:C{}", issues.len().max(1))));

    let content_types = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types">
<Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/>
<Default Extension="xml" ContentType="application/xml"/>
<Override PartName="/xl/workbook.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml"/>
<Override PartName="/xl/worksheets/sheet1.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml"/>
<Override PartName="/xl/worksheets/sheet2.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml"/>
<Override PartName="/xl/styles.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.styles+xml"/>
</Types>"#;
    let root_rels = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
<Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="xl/workbook.xml"/>
</Relationships>"#;
    let workbook = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<workbook xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships">
<sheets>
<sheet name="BOM" sheetId="1" r:id="rId1"/>
<sheet name="Issues" sheetId="2" r:id="rId2"/>
</sheets>
</workbook>"#;
    let workbook_rels = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
<Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/sheet1.xml"/>
<Relationship Id="rId2" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/sheet2.xml"/>
<Relationship Id="rId3" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/styles" Target="styles.xml"/>
</Relationships>"#;
    let styles = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<styleSheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main">
<fonts count="2"><font><sz val="11"/><name val="Calibri"/></font><font><b/><sz val="11"/><name val="Calibri"/></font></fonts>
<fills count="2"><fill><patternFill patternType="none"/></fill><fill><patternFill patternType="gray125"/></fill></fills>
<borders count="1"><border><left/><right/><top/><bottom/><diagonal/></border></borders>
<cellStyleXfs count="1"><xf numFmtId="0" fontId="0" fillId="0" borderId="0"/></cellStyleXfs>
<cellXfs count="2"><xf numFmtId="0" fontId="0" fillId="0" borderId="0" xfId="0"/><xf numFmtId="0" fontId="1" fillId="0" borderId="0" xfId="0" applyFont="1"/></cellXfs>
<cellStyles count="1"><cellStyle name="Normal" xfId="0" builtinId="0"/></cellStyles>
</styleSheet>"#;

    let files = vec![
        ("[Content_Types].xml".to_string(), content_types.as_bytes().to_vec()),
        ("_rels/.rels".to_string(), root_rels.as_bytes().to_vec()),
        ("xl/workbook.xml".to_string(), workbook.as_bytes().to_vec()),
        ("xl/_rels/workbook.xml.rels".to_string(), workbook_rels.as_bytes().to_vec()),
        ("xl/styles.xml".to_string(), styles.as_bytes().to_vec()),
        ("xl/worksheets/sheet1.xml".to_string(), bom_sheet.into_bytes()),
        ("xl/worksheets/sheet2.xml".to_string(), issues_sheet.into_bytes()),
    ];
    Ok(stored_zip(&files))
}
