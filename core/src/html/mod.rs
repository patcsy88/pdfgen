//! The HTML/CSS adapter (design note `docs/design/html-css.md`): [`Document::add_html`] turns a documented
//! subset of HTML and CSS into the blocks the document already lays out. It is a front end, not a second layout
//! engine: every element becomes the calls a caller would write by hand (`add_text`, `heading_last`,
//! `add_table`, `add_image`, `add_field`, `link_last`, ...), and the tests compare the two PDFs byte for byte.
//!
//! * `tokenize` is the strict HTML tokenizer and tree builder;
//! * `css` parses `<style>` and `style` and resolves the cascade;
//! * `convert` walks the tree and builds the blocks.
//!
//! `add_html` is atomic: the page is converted into a scratch [`Document`] first, and only a complete result is
//! appended (its link and role entries shifted by the number of blocks already held), so an error leaves the
//! document, its side lists and its metadata exactly as they were. Nothing here opens a file or a socket; an image
//! is only ever read from the `data:` URI in its own `src`.

mod convert;
mod css;
mod tokenize;

use crate::snippet::escaped;
use crate::{Document, Error, FontId, HtmlOptions};

/// Most names [`Document::name_font`] accepts per document.
const MAX_FONT_NAMES: usize = 256;
/// Longest font name in bytes.
const MAX_FONT_NAME_BYTES: usize = 64;

/// A font name as `font-family` compares it: ASCII lowercase, runs of white space as one space, trimmed.
pub(crate) fn normalise_name(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for word in s.split_ascii_whitespace() {
        if !out.is_empty() {
            out.push(' ');
        }
        out.push_str(&word.to_ascii_lowercase());
    }
    out
}

pub(crate) fn name_font(doc: &mut Document, name: &str, font: FontId) -> Result<(), Error> {
    let bad = |m: String| Err(Error::BadFont(format!("name_font: {m}")));
    if name.is_empty() || name.len() > MAX_FONT_NAME_BYTES {
        return bad(format!("the name is {} bytes, not 1 to {MAX_FONT_NAME_BYTES}", name.len()));
    }
    if let Some(c) = name.chars().find(|&c| c.is_control() || matches!(c, ',' | '"' | '\'' | '\\')) {
        return bad(format!("the name holds the character U+{:04X}, which a CSS font-family list cannot carry", c as u32));
    }
    let key = normalise_name(name);
    if key.is_empty() {
        return bad("the name is blank".into());
    }
    doc.font_index(font)?;
    if doc.font_names.iter().any(|(k, _)| *k == key) {
        return bad(format!("the name {name:?} is already taken (names ignore case and repeated spaces)"));
    }
    if doc.font_names.len() >= MAX_FONT_NAMES {
        return bad(format!("a document holds at most {MAX_FONT_NAMES} font names"));
    }
    doc.font_names.push((key, font));
    Ok(())
}

pub(crate) fn add_html(doc: &mut Document, html: &str, options: &HtmlOptions) -> Result<(), Error> {
    let tree = tokenize::parse(html).map_err(|m| Error::BadHtml(escaped(m)))?;
    let out = convert::convert(doc, &tree, options).map_err(|m| Error::BadHtml(escaped(m)))?;
    // Everything below cannot fail: the page is valid, and the new entries only need their block indices moved.
    let base = doc.blocks.len();
    let page = out.doc;
    doc.image_held += page.image_held;
    doc.svg_held.absorb(page.svg_held);
    doc.blocks.extend(page.blocks);
    doc.links.extend(page.links.into_iter().map(|(i, l)| (i + base, l)));
    doc.roles.extend(page.roles.into_iter().map(|(i, r)| (i + base, r)));
    if doc.metadata.title.is_none() {
        doc.metadata.title = out.title;
    }
    if doc.metadata.language.is_none() {
        doc.metadata.language = out.language;
    }
    Ok(())
}
