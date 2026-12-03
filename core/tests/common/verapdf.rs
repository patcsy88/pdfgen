//! veraPDF (the PDF Association's reference PDF/A validator, a Java tool) as a test oracle.
//!
//! `validate` writes the PDF to `target/test-pdfs/<name>.pdf`, runs `verapdf --flavour <flavour>
//! --format xml` on it and returns one message per failed rule (empty = the file conforms). The
//! report is read with a minimal `std`-only scanner: veraPDF's XML is flat and machine generated.
//!
//! veraPDF is found on `PATH`. When it is missing, `validate` panics if `PDFGEN_REQUIRE_VERAPDF=1`
//! (CI sets it) and otherwise prints a notice and returns an empty `Vec`, so a local run skips.
//! Pinned release: see `.github/workflows/ci.yml`.
#![allow(dead_code)]

use std::io::ErrorKind;
use std::path::PathBuf;
use std::process::Command;

fn required() -> bool {
    std::env::var("PDFGEN_REQUIRE_VERAPDF").is_ok_and(|v| v == "1")
}

/// Whether `verapdf` runs. Panics instead of returning `false` when `PDFGEN_REQUIRE_VERAPDF=1`.
pub fn available() -> bool {
    match Command::new("verapdf").arg("--version").output() {
        Ok(o) if o.status.success() => true,
        Ok(o) => panic!("`verapdf --version` failed ({}): {}", o.status, String::from_utf8_lossy(&o.stderr)),
        Err(e) if e.kind() == ErrorKind::NotFound => {
            assert!(!required(), "PDFGEN_REQUIRE_VERAPDF=1 but `verapdf` is not on PATH");
            eprintln!("verapdf not on PATH: skipping PDF/A validation (set PDFGEN_REQUIRE_VERAPDF=1 to fail instead)");
            false
        }
        Err(e) => panic!("cannot run verapdf: {e}"),
    }
}

/// Validates `pdf` against the veraPDF profile `flavour` (`"4"` for PDF/A-4, `"ua2"` for PDF/UA-2, ...)
/// and returns the failed rules as `"<clause>-<test>: <description> (<n> checks, first: <context>: <message>)"`.
/// Panics when veraPDF cannot process the file at all (a parse failure is not a pass).
pub fn validate(pdf: &[u8], flavour: &str, name: &str) -> Vec<String> {
    if !available() {
        return Vec::new();
    }
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../target/test-pdfs");
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join(format!("{name}.pdf"));
    std::fs::write(&path, pdf).unwrap();
    let out = Command::new("verapdf")
        .args(["--flavour", flavour, "--format", "xml"])
        .arg(&path)
        .output()
        .unwrap_or_else(|e| panic!("cannot run verapdf: {e}"));
    let xml = String::from_utf8_lossy(&out.stdout);
    assert!(
        xml.contains("<validationReport "),
        "veraPDF produced no validation report for {name} (flavour {flavour}, {}): {}{}",
        out.status,
        xml.lines().filter(|l| l.contains("exceptionMessage")).collect::<Vec<_>>().join("\n"),
        String::from_utf8_lossy(&out.stderr)
    );
    let failures = failed_rules(&xml);
    if failures.is_empty() && attr(tag_of(&xml, "<validationReport "), "isCompliant") != Some("true") {
        return vec![format!("{name}: veraPDF reports the file as non-compliant but lists no failed rule")];
    }
    failures
}

/// The failed `<rule>` elements of a veraPDF XML report, formatted as in [`validate`].
fn failed_rules(xml: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut rest = xml;
    while let Some(i) = rest.find("<rule ") {
        let seg = &rest[i..];
        let end = seg.find("</rule>").unwrap_or(seg.len());
        let rule = &seg[..end];
        rest = &seg[end..];
        let head = tag_of(rule, "<rule ");
        if attr(head, "status") != Some("failed") {
            continue;
        }
        let description = between(rule, "<description>", "</description>").unwrap_or("");
        let mut msg = format!(
            "{}-{}: {} ({} checks",
            attr(head, "clause").unwrap_or("?"),
            attr(head, "testNumber").unwrap_or("?"),
            unescape(description),
            attr(head, "failedChecks").unwrap_or("?")
        );
        if let (Some(ctx), Some(m)) = (between(rule, "<context>", "</context>"), between(rule, "<errorMessage>", "</errorMessage>")) {
            msg.push_str(&format!(", first: {}: {}", unescape(ctx), unescape(m)));
        }
        msg.push(')');
        out.push(msg);
    }
    out
}

/// The opening tag of the first `open` (`"<rule "`) in `s`, from `<` to the first `>`.
fn tag_of<'a>(s: &'a str, open: &str) -> &'a str {
    let Some(i) = s.find(open) else { return "" };
    let t = &s[i..];
    &t[..t.find('>').unwrap_or(t.len())]
}

/// The value of `name="..."` in an opening tag.
fn attr<'a>(tag: &'a str, name: &str) -> Option<&'a str> {
    let pat = format!(" {name}=\"");
    let i = tag.find(&pat)? + pat.len();
    let t = &tag[i..];
    Some(&t[..t.find('"')?])
}

fn between<'a>(s: &'a str, open: &str, close: &str) -> Option<&'a str> {
    let i = s.find(open)? + open.len();
    let t = &s[i..];
    Some(&t[..t.find(close)?])
}

fn unescape(s: &str) -> String {
    s.replace("&lt;", "<").replace("&gt;", ">").replace("&quot;", "\"").replace("&apos;", "'").replace("&amp;", "&")
}
