//! PDF-U-003: a file with a long run of bytes the reader skips (control and Latin-1 bytes, stray semicolons, bytes
//! from 0xA0 up) ends in an answer, never in a crash: the reader opens it, or refuses it as damaged. Each case runs in
//! a process of its own, on a thread with the stack of the runtime's file workers (tokio's blocking threads, 2 MiB),
//! so a case that takes its process down is named with the others instead of ending the run.
use std::{env, process::Command, thread};
use tqa_pdf::{Document, OpenError};

type TestResult = Result<(), Box<dyn std::error::Error>>;

/// Which case the child runs, and how long its run is (bytes; 200,000 by default).
const CASE: &str = "TQA_PDF_LONG_RUN_CASE";
const LENGTH: &str = "TQA_PDF_LONG_RUN_LENGTH";
/// The stack of the runtime's file workers: tokio's blocking threads, which `read_file` reads a PDF on.
const STACK: usize = 2 * 1024 * 1024;
/// The words of the file's one page.
const WORDS: &str = "Quarterly numbers";

/// The run of `case`, `length` bytes long; `none` is the same file without one.
fn run_of(case: &str, length: usize) -> Option<Vec<u8>> {
    Some(match case {
        "control" => vec![0x1B; length],
        "latin1" => vec![0x85; length],
        "semicolon-bell" => b";\x07".repeat(length / 2),
        "high" => vec![0xE9; length],
        "none" => Vec::new(),
        _ => return None,
    })
}

/// A one-page PDF whose catalogue holds `run` before a number, where a reader looks first, with a correct
/// cross-reference table: nothing else in it is damaged.
fn pdf(run: &[u8]) -> Vec<u8> {
    let content = format!("BT /F1 12 Tf 72 720 Td ({WORDS}) Tj ET");
    let mut catalog = b"<< /Type /Catalog /Pages 2 0 R /Extra ".to_vec();
    catalog.extend_from_slice(run);
    catalog.extend_from_slice(b" 42 >>");
    let objects: Vec<Vec<u8>> = vec![
        catalog,
        b"<< /Type /Pages /Kids [4 0 R] /Count 1 >>".to_vec(),
        b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>".to_vec(),
        b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Resources << /Font << /F1 3 0 R >> >> /Contents 5 0 R >>"
            .to_vec(),
        format!(
            "<< /Length {} >>\nstream\n{content}\nendstream",
            content.len()
        )
        .into_bytes(),
    ];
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

/// What the reader made of the file, in words; `None` when it answered as it should: the one page read, or the file
/// refused as damaged.
fn wrong(opened: Result<Document, OpenError>) -> Option<String> {
    match opened {
        Ok(document) if document.page_count() == 1 => match document.text(1) {
            Ok(page) if page.text.contains(WORDS) => None,
            Ok(page) => Some(format!("page 1 reads {:?}", page.text)),
            Err(error) => Some(format!("page 1 refused: {error}")),
        },
        Ok(document) => Some(format!("{} pages", document.page_count())),
        Err(OpenError::Damaged(_)) => None,
        Err(error) => Some(format!("refused: {error}")),
    }
}

/// The child: reads its case on a 2 MiB thread and fails when the answer is wrong. Without the case it does nothing,
/// so the whole suite runs it as a test that passes.
// TEST: PDF-U-003
#[test]
fn pdf_u_003_child() -> TestResult {
    let Ok(case) = env::var(CASE) else {
        return Ok(());
    };
    let length = env::var(LENGTH).map_or(Ok(200_000), |length| length.parse())?;
    let run = run_of(&case, length).ok_or("no such case")?;
    let bytes = pdf(&run);
    let answer = thread::Builder::new()
        .stack_size(STACK)
        .spawn(move || wrong(Document::open(bytes)))?
        .join()
        .map_err(|_| "the reader panicked")?;
    match answer {
        None => Ok(()),
        Some(answer) => Err(format!("{case}: {answer}").into()),
    }
}

// TEST: PDF-U-003
#[test]
fn pdf_u_003_long_runs_of_skipped_bytes_end_in_an_answer_never_a_crash() -> TestResult {
    let mut wrong = Vec::new();
    for case in ["none", "control", "latin1", "semicolon-bell", "high"] {
        let output = Command::new(env::current_exe()?)
            .args(["--exact", "pdf_u_003_child", "--test-threads=1"])
            .env(CASE, case)
            .output()?;
        if !output.status.success() {
            // An abort says why on stderr ("has overflowed its stack"), a wrong answer on stdout ("Error: ...").
            let said = format!(
                "{}{}",
                String::from_utf8_lossy(&output.stderr),
                String::from_utf8_lossy(&output.stdout)
            );
            let why = said
                .lines()
                .find(|line| line.contains("overflowed") || line.starts_with("Error:"))
                .unwrap_or("nothing said");
            wrong.push(format!(
                "{case}: the reader's process ended with {} ({why})",
                output.status
            ));
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
    Ok(())
}
