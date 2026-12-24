//! A small PDF for tests (PDF-U, TOOL-U-145, CORE-U-092): one content stream a page, uncompressed, a plain
//! cross-reference table, Helvetica, so a reader's text comes back as written. An empty string is an empty page.
/// A PDF of `pages`, each page's words drawn once at the top left.
#[must_use]
pub fn pdf(pages: &[&str]) -> Vec<u8> {
    pdf_with_catalog(pages, b"")
}

/// The same PDF with `entries` written as they are, any bytes, into the catalogue's dictionary after `/Pages`: what a
/// damaged file holds where a reader looks first (PDF-U-003, TOOL-U-171). They end with a space or a delimiter.
#[must_use]
pub fn pdf_with_catalog(pages: &[&str], entries: &[u8]) -> Vec<u8> {
    let kids: Vec<String> = (0..pages.len())
        .map(|i| format!("{} 0 R", 4 + 2 * i))
        .collect();
    let mut catalog = b"<< /Type /Catalog /Pages 2 0 R ".to_vec();
    catalog.extend_from_slice(entries);
    catalog.extend_from_slice(b">>");
    let mut objects = vec![
        catalog,
        format!(
            "<< /Type /Pages /Kids [{}] /Count {} >>",
            kids.join(" "),
            pages.len()
        )
        .into_bytes(),
        b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>".to_vec(),
    ];
    for (i, content) in pages.iter().enumerate() {
        let stream = if content.is_empty() {
            String::new()
        } else {
            format!("BT /F1 12 Tf 72 720 Td ({content}) Tj ET")
        };
        objects.push(format!(
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Resources << /Font << /F1 3 0 R >> >> /Contents {} 0 R >>",
            5 + 2 * i
        ).into_bytes());
        objects.push(
            format!(
                "<< /Length {} >>\nstream\n{stream}\nendstream",
                stream.len()
            )
            .into_bytes(),
        );
    }
    let mut out = b"%PDF-1.4\n".to_vec();
    let mut offsets = Vec::new();
    for (i, object) in objects.iter().enumerate() {
        offsets.push(out.len());
        out.extend_from_slice(format!("{} 0 obj\n", i + 1).as_bytes());
        out.extend_from_slice(object);
        out.extend_from_slice(b"\nendobj\n");
    }
    let xref = out.len();
    out.extend_from_slice(
        format!("xref\n0 {}\n0000000000 65535 f \n", objects.len() + 1).as_bytes(),
    );
    for offset in offsets {
        out.extend_from_slice(format!("{offset:010} 00000 n \n").as_bytes());
    }
    out.extend_from_slice(
        format!(
            "trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n",
            objects.len() + 1
        )
        .as_bytes(),
    );
    out
}
