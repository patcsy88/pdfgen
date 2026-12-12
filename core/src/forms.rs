//! Annotations (text markup and notes on the last block) and interactive form fields (blocks in the flow).
//!
//! `Layout` records where each markup quad, note and field lands while it lays out; `Layout::finish` then asks
//! [`Layout::plan_extras`] for the object numbers (after every object the other features write, so a document
//! with neither annotations nor fields is byte-identical) and [`Layout::write_extras`] for the objects: the
//! annotation dictionaries, their appearance streams, the widgets, the radio parents and the `AcroForm`.
//! The only actions written are those of a push button (`SubmitForm`, `ResetForm`, `URI`); a script is never
//! written. A form is otherwise filled and saved by the viewer.

use super::tagged::{Rec, Sk, NONE};
use super::{pdf_text_string, winansi_code, wrap, Block, Error, Font, Layout, Writer};
use std::collections::{BTreeMap, BTreeSet};
use std::ops::Range;

/// Most bytes of the text of an annotation.
pub const MAX_ANNOT_CONTENTS_BYTES: usize = 4096;
/// Most annotations one block carries (one per [`AnnotKind`]).
pub const MAX_ANNOTS_PER_BLOCK: usize = 8;
/// Most bytes of a field name or radio group name.
pub const MAX_FIELD_NAME_BYTES: usize = 128;
/// Most bytes of the export value of a radio button.
pub const MAX_FIELD_EXPORT_BYTES: usize = 64;
/// Most buttons in one radio group.
pub const MAX_RADIO_BUTTONS: usize = 64;
/// Most bytes of the value of a text field.
pub const MAX_FIELD_VALUE_BYTES: usize = 64 << 10;
/// Most options of a drop-down list.
pub const MAX_DROPDOWN_OPTIONS: usize = 256;
/// Most bytes of one option of a drop-down list.
pub const MAX_OPTION_BYTES: usize = 256;
/// Most bytes of the tooltip of a field.
pub const MAX_TOOLTIP_BYTES: usize = 256;
/// Most bytes of the caption of a push button.
pub const MAX_CAPTION_BYTES: usize = 128;

/// The kind of an annotation added with `Document::annotate_last`.
///
/// `AnnotKind` is `non_exhaustive`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum AnnotKind {
    /// A yellow highlight over the lines of a text block (drawn with the `Multiply` blend mode, so the text stays
    /// readable).
    Highlight,
    /// A red 1 pt line at the baseline of each line of a text block.
    Underline,
    /// A red 1 pt line through the middle of each line of a text block.
    StrikeOut,
    /// A sticky note (an icon, with the text as its contents) in the left margin, level with the top of a text,
    /// image or SVG block.
    Note,
}

impl AnnotKind {
    pub(crate) fn is_markup(self) -> bool {
        !matches!(self, AnnotKind::Note)
    }

    fn subtype(self) -> &'static str {
        match self {
            AnnotKind::Highlight => "Highlight",
            AnnotKind::Underline => "Underline",
            AnnotKind::StrikeOut => "StrikeOut",
            AnnotKind::Note => "Text",
        }
    }

    fn colour(self) -> &'static str {
        match self {
            AnnotKind::Highlight | AnnotKind::Note => "[1 1 0]",
            AnnotKind::Underline | AnnotKind::StrikeOut => "[1 0 0]",
        }
    }
}

/// What a [`Field`] is.
///
/// `FieldKind` is `non_exhaustive`.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub enum FieldKind {
    /// A text field holding `value` (at most [`MAX_FIELD_VALUE_BYTES`] bytes, with no control character but TAB, LF
    /// and CR; LF and CR only if `multiline`).
    Text { value: String, multiline: bool },
    /// A check box.
    Checkbox { checked: bool },
    /// One button of the radio group `group`, which is the name of the field. `export` is the value the group takes
    /// when this button is `selected`; a group has at most one selected button. `Field::name` is ignored for a
    /// radio button, but must then be empty or equal `group`.
    Radio { group: String, export: String, selected: bool },
    /// A drop-down (combo) list.
    Dropdown { options: Vec<String>, selected: Option<usize> },
    /// A list box: a scrolling list that shows several options at once. `options` follow the rules of a drop-down
    /// (1 to [`MAX_DROPDOWN_OPTIONS`] options of 1 to [`MAX_OPTION_BYTES`] bytes, none repeated). `selected` holds
    /// the indexes of the chosen options, in range and without repeats; without `multi_select` it holds at most
    /// one. The widget shows as many options from the first as its height fits (12 pt type, 14 pt rows), the
    /// chosen ones highlighted.
    ListBox { options: Vec<String>, selected: Vec<usize>, multi_select: bool },
    /// A push button with a `caption` (1 to [`MAX_CAPTION_BYTES`] bytes, no control character, blank not allowed),
    /// drawn in Helvetica: a character outside WinAnsi is drawn (and measured) as `?`, like every built-in text.
    PushButton { caption: String, action: ButtonAction },
    /// An unsigned signature field: a dashed empty box that a viewer or an external signing tool (Acrobat,
    /// pyHanko, LibreOffice) fills in. It has no value and the document has no `/SigFlags`.
    Signature,
}

/// What a push button does when it is clicked. No script action exists: nothing here can write `/S /JavaScript`.
///
/// `ButtonAction` is `non_exhaustive`.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum ButtonAction {
    /// Nothing.
    None,
    /// Submits the values of every field of the form to `url` in HTML form encoding (a `SubmitForm` action). `url`
    /// is validated like a [`crate::Link::Uri`] (1 to [`crate::MAX_URI_BYTES`] bytes of printable ASCII) and its
    /// scheme must be `http` or `https`.
    Submit { url: String },
    /// Resets every field of the form to its default value (a `ResetForm` action).
    Reset,
    /// Opens `uri` (a `URI` action), validated exactly like a [`crate::Link::Uri`].
    Uri { uri: String },
}

/// A form field, laid out as a block (see `Document::add_field`) at the left margin, `width` by `height` points.
///
/// A check box or radio button is a square: `width` and `height` are both its side. The rules (names, sizes,
/// values) are checked by `render`, which fails with [`Error::BadField`].
#[derive(Debug, Clone, PartialEq)]
pub struct Field {
    /// 1 to [`MAX_FIELD_NAME_BYTES`] bytes of printable ASCII without `.`; unique in the document.
    pub name: String,
    pub kind: FieldKind,
    /// Check box and radio button: 8 to 100 pt, and at most the text width; every other kind: 8 to 495 pt, and at most the text width of the page.
    pub width: f32,
    /// Check box and radio button: 8 to 100 pt, and at most the text height; every other kind: 8 to 700 pt, and at most the text height of the page.
    pub height: f32,
    /// A description for assistive technology (`/TU`), 1 to [`MAX_TOOLTIP_BYTES`] bytes. PDF/UA mode requires one.
    pub tooltip: Option<String>,
    pub required: bool,
    pub read_only: bool,
}

/// `s` with at most 32 characters, quoted, for an error message.
fn shown(s: &str) -> String {
    let t: String = s.chars().take(32).collect();
    let mut d = format!("{t:?}");
    if t.len() < s.len() {
        d.pop();
        d.push_str("...\"");
    }
    d
}

fn bad_char(c: char) -> bool {
    c.is_control() || c == '\u{fffe}' || c == '\u{ffff}'
}

/// Checks the text of an annotation: not blank, 1 to [`MAX_ANNOT_CONTENTS_BYTES`] bytes, no control character but
/// TAB, LF and CR.
pub(crate) fn check_contents(s: &str) -> Result<(), Error> {
    let bad = |m: String| Err(Error::BadAnnotation(format!("contents {m}")));
    if s.is_empty() || s.len() > MAX_ANNOT_CONTENTS_BYTES {
        return bad(format!("is {} bytes, not 1 to {MAX_ANNOT_CONTENTS_BYTES}", s.len()));
    }
    if s.trim().is_empty() {
        return bad("is blank".into());
    }
    if let Some(c) = s.chars().find(|&c| bad_char(c) && !matches!(c, '\t' | '\n' | '\r')) {
        return bad(format!("holds the character U+{:04X}", c as u32));
    }
    Ok(())
}

fn err(i: usize, label: &str, m: impl std::fmt::Display) -> Error {
    Error::BadField(format!("block {i} (field {}): {m}", shown(label)))
}

fn check_ident(i: usize, what: &str, s: &str, max: usize, no_dot: bool) -> Result<(), Error> {
    if s.is_empty() || s.len() > max {
        return Err(err(i, s, format!("{what} is {} bytes, not 1 to {max}", s.len())));
    }
    if let Some(b) = s.bytes().find(|b| !(0x20..=0x7e).contains(b) || (no_dot && *b == b'.')) {
        return Err(err(i, s, format!("{what} holds the byte 0x{b:02X}; use printable ASCII{}", if no_dot { " without '.'" } else { "" })));
    }
    if s.trim().is_empty() {
        return Err(err(i, s, format!("{what} is blank")));
    }
    Ok(())
}

/// Checks the options of a drop-down or list box: 1 to [`MAX_DROPDOWN_OPTIONS`], each 1 to [`MAX_OPTION_BYTES`] bytes
/// without a control character, none repeated.
fn check_options(i: usize, label: &str, options: &[String]) -> Result<(), Error> {
    if options.is_empty() || options.len() > MAX_DROPDOWN_OPTIONS {
        return Err(err(i, label, format!("{} options, not 1 to {MAX_DROPDOWN_OPTIONS}", options.len())));
    }
    let mut seen = BTreeSet::new();
    for (k, o) in options.iter().enumerate() {
        if o.is_empty() || o.len() > MAX_OPTION_BYTES {
            return Err(err(i, label, format!("option {k} is {} bytes, not 1 to {MAX_OPTION_BYTES}", o.len())));
        }
        if let Some(c) = o.chars().find(|&c| bad_char(c)) {
            return Err(err(i, label, format!("option {k} holds the character U+{:04X}", c as u32)));
        }
        if !seen.insert(o.as_str()) {
            return Err(err(i, label, format!("option {k} repeats an earlier option, so the selection would be ambiguous")));
        }
    }
    Ok(())
}

/// Checks the address of a push button action as a `Link::Uri` is checked; a submit address must also be `http` or
/// `https` (a form is not posted to a mail address).
fn check_action_url(i: usize, label: &str, u: &str, submit: bool) -> Result<(), Error> {
    super::check_uri(u).map_err(|e| match e {
        Error::BadLink(m) => err(i, label, format!("button action {m}")),
        e => e,
    })?;
    // `check_uri` found a scheme.
    let scheme = u.split(':').next().unwrap_or("");
    if submit && !(scheme.eq_ignore_ascii_case("http") || scheme.eq_ignore_ascii_case("https")) {
        return Err(err(i, label, format!("button action submit address has the scheme {scheme:?}, not http or https")));
    }
    Ok(())
}

fn side(i: usize, label: &str, what: &str, v: f32, min: f32, max: f32) -> Result<(), Error> {
    if v >= min && v <= max {
        Ok(())
    } else {
        Err(err(i, label, format!("{what} must be {min} to {max} pt, got {v}")))
    }
}

struct GroupRule<'a> {
    first: usize,
    buttons: usize,
    selected: bool,
    exports: BTreeSet<&'a str>,
    required: bool,
    read_only: bool,
}

/// Checks every field of `blocks` against the rules of the design note, section 2.
pub(crate) fn check_fields(blocks: &[Block], text_w: f32, text_h: f32) -> Result<(), Error> {
    let mut names: BTreeSet<&str> = BTreeSet::new();
    let mut groups: BTreeMap<&str, GroupRule> = BTreeMap::new();
    for (i, b) in blocks.iter().enumerate() {
        let Block::Field(f) = b else { continue };
        let label = match &f.kind {
            FieldKind::Radio { group, .. } => group.as_str(),
            _ => f.name.as_str(),
        };
        check_ident(i, if matches!(f.kind, FieldKind::Radio { .. }) { "group name" } else { "name" }, label, MAX_FIELD_NAME_BYTES, true)?;
        match &f.kind {
            FieldKind::Radio { group, export, selected } => {
                if !f.name.is_empty() && f.name != *group {
                    return Err(err(i, group, format!("name {} differs from the group; leave it empty or make it the group", shown(&f.name))));
                }
                if names.contains(group.as_str()) {
                    return Err(err(i, group, "the group name is also the name of another field"));
                }
                check_ident(i, "export value", export, MAX_FIELD_EXPORT_BYTES, false)?;
                if export.contains('/') || export == "Off" {
                    return Err(err(i, group, format!("export value {} may not hold '/' or be \"Off\"", shown(export))));
                }
                let g = groups.entry(group.as_str()).or_insert_with(|| GroupRule {
                    first: i,
                    buttons: 0,
                    selected: false,
                    exports: BTreeSet::new(),
                    required: f.required,
                    read_only: f.read_only,
                });
                g.buttons += 1;
                if g.buttons > MAX_RADIO_BUTTONS {
                    return Err(err(i, group, format!("the group has more than {MAX_RADIO_BUTTONS} buttons")));
                }
                if !g.exports.insert(export.as_str()) {
                    return Err(err(i, group, format!("export value {} is used twice in the group (first button at block {})", shown(export), g.first)));
                }
                if *selected && std::mem::replace(&mut g.selected, true) {
                    return Err(err(i, group, "two buttons of the group are selected"));
                }
                if g.required != f.required || g.read_only != f.read_only {
                    return Err(err(i, group, "the buttons of a group must agree on required and read_only"));
                }
            }
            _ => {
                if groups.contains_key(f.name.as_str()) {
                    return Err(err(i, &f.name, "the name is also a radio group"));
                }
                if !names.insert(f.name.as_str()) {
                    return Err(err(i, &f.name, "the name is used by another field"));
                }
            }
        }
        match &f.kind {
            FieldKind::Checkbox { .. } | FieldKind::Radio { .. } => {
                side(i, label, "width", f.width, 8.0, 100.0f32.min(text_w))?;
                side(i, label, "height", f.height, 8.0, 100.0f32.min(text_h))?;
                if f.width != f.height {
                    return Err(err(i, label, format!("a check box or radio button is a square, got {} x {}", f.width, f.height)));
                }
            }
            _ => {
                side(i, label, "width", f.width, 8.0, 495.0f32.min(text_w))?;
                side(i, label, "height", f.height, 8.0, 700.0f32.min(text_h))?;
            }
        }
        if let Some(t) = &f.tooltip {
            if t.is_empty() || t.len() > MAX_TOOLTIP_BYTES {
                return Err(err(i, label, format!("tooltip is {} bytes, not 1 to {MAX_TOOLTIP_BYTES}", t.len())));
            }
            if let Some(c) = t.chars().find(|&c| bad_char(c) && !matches!(c, '\t' | '\n' | '\r')) {
                return Err(err(i, label, format!("tooltip holds the character U+{:04X}", c as u32)));
            }
        }
        match &f.kind {
            FieldKind::Text { value, multiline } => {
                if value.len() > MAX_FIELD_VALUE_BYTES {
                    return Err(err(i, label, format!("value is {} bytes, more than {MAX_FIELD_VALUE_BYTES}", value.len())));
                }
                if let Some(c) = value.chars().find(|&c| bad_char(c) && !matches!(c, '\t' | '\n' | '\r')) {
                    return Err(err(i, label, format!("value holds the character U+{:04X}", c as u32)));
                }
                if !multiline && value.contains(['\n', '\r']) {
                    return Err(err(i, label, "a single-line value holds a line break; set multiline"));
                }
            }
            FieldKind::Dropdown { options, selected } => {
                check_options(i, label, options)?;
                if let Some(s) = selected.filter(|s| *s >= options.len()) {
                    return Err(err(i, label, format!("selected option {s} is out of range (there are {})", options.len())));
                }
            }
            FieldKind::ListBox { options, selected, multi_select } => {
                check_options(i, label, options)?;
                if !*multi_select && selected.len() > 1 {
                    return Err(err(i, label, format!("{} options are selected in a list box that is not multi-select", selected.len())));
                }
                // More indexes than options cannot all be in range and distinct: say so before walking them.
                if selected.len() > options.len() {
                    return Err(err(i, label, format!("{} selected indexes for {} options: some are repeated or out of range", selected.len(), options.len())));
                }
                let mut seen = BTreeSet::new();
                for &s in selected {
                    if s >= options.len() {
                        return Err(err(i, label, format!("selected option {s} is out of range (there are {})", options.len())));
                    }
                    if !seen.insert(s) {
                        return Err(err(i, label, format!("selected option {s} is listed twice")));
                    }
                }
            }
            FieldKind::PushButton { caption, action } => {
                if caption.is_empty() || caption.len() > MAX_CAPTION_BYTES {
                    return Err(err(i, label, format!("caption is {} bytes, not 1 to {MAX_CAPTION_BYTES}", caption.len())));
                }
                if let Some(c) = caption.chars().find(|&c| bad_char(c)) {
                    return Err(err(i, label, format!("caption holds the character U+{:04X}", c as u32)));
                }
                if caption.trim().is_empty() {
                    return Err(err(i, label, "caption is blank"));
                }
                match action {
                    ButtonAction::None | ButtonAction::Reset => {}
                    ButtonAction::Submit { url } => check_action_url(i, label, url, true)?,
                    ButtonAction::Uri { uri } => check_action_url(i, label, uri, false)?,
                }
            }
            _ => {}
        }
    }
    Ok(())
}

// ----------------------------------------------------------------------------------------------------------------
// Appearance streams
// ----------------------------------------------------------------------------------------------------------------

/// A number for a content stream or dictionary: two decimals at most, no trailing zeros.
fn num(v: f32) -> String {
    let mut s = format!("{v:.2}");
    if s.contains('.') {
        while s.ends_with('0') {
            s.pop();
        }
        if s.ends_with('.') {
            s.pop();
        }
    }
    if s == "-0" {
        s = "0".into();
    }
    s
}

/// A PDF name for `s`: every byte outside the regular printable ASCII characters is `#XX`.
fn pdf_name(s: &str) -> String {
    let mut o = String::from("/");
    for b in s.bytes() {
        if (0x21..=0x7e).contains(&b) && !b"()<>[]{}/%#".contains(&b) {
            o.push(b as char);
        } else {
            o.push_str(&format!("#{b:02X}"));
        }
    }
    o
}

/// `s` as a literal string in WinAnsi (what Helvetica shows): other characters become `?`.
fn winansi_lit(s: &str) -> String {
    let mut o = String::with_capacity(s.len() + 2);
    o.push('(');
    for ch in s.chars() {
        match winansi_code(ch) {
            b @ (b'(' | b')' | b'\\') => {
                o.push('\\');
                o.push(b as char);
            }
            b @ 0x80..=0xFF => o.push_str(&format!("\\{b:03o}")),
            b => o.push(b as char),
        }
    }
    o.push(')');
    o
}

/// Font size of the appearance of a text field or drop-down of height `h`.
fn font_size(h: f32) -> f32 {
    (h - 4.0).min(12.0)
}

/// White background and a 1 pt black border, inside the box `w` x `h`.
fn frame(w: f32, h: f32) -> String {
    format!("1 g 0 0 {} {} re f 0 G 1 w 0.5 0.5 {} {} re S\n", num(w), num(h), num(w - 1.0), num(h - 1.0))
}

/// A circle of radius `r` around `(cx, cy)` as four Bézier curves.
fn circle(cx: f32, cy: f32, r: f32) -> String {
    let k = 0.552_284_8 * r;
    format!(
        "{} {} m {} {} {} {} {} {} c {} {} {} {} {} {} c {} {} {} {} {} {} c {} {} {} {} {} {} c h\n",
        num(cx + r), num(cy),
        num(cx + r), num(cy + k), num(cx + k), num(cy + r), num(cx), num(cy + r),
        num(cx - k), num(cy + r), num(cx - r), num(cy + k), num(cx - r), num(cy),
        num(cx - r), num(cy - k), num(cx - k), num(cy - r), num(cx), num(cy - r),
        num(cx + k), num(cy - r), num(cx + r), num(cy - k), num(cx + r), num(cy),
    )
}

fn helvetica_width(c: char) -> u32 {
    Font::Helvetica.char_width(c)
}

/// The visible prefix of one line: characters until the line is wider than `max_w`, plus one (clipped).
fn visible_prefix(s: &str, size: f32, max_w: f32) -> &str {
    let mut units = 0u64;
    for (i, c) in s.char_indices() {
        if units as f32 * size / 1000.0 > max_w {
            return &s[..i];
        }
        units += u64::from(helvetica_width(c));
    }
    s
}

fn text_ap(w: f32, h: f32, value: &str, multiline: bool) -> String {
    let size = font_size(h);
    let mut c = frame(w, h);
    if value.is_empty() {
        return c;
    }
    c.push_str(&format!("/Tx BMC q 2 2 {} {} re W n BT /Helv {} Tf 0 g ", num(w - 4.0), num(h - 4.0), num(size)));
    if multiline {
        let lh = size * 1.2;
        let max_lines = ((h - 4.0) / lh) as usize + 1;
        let lines = wrap(value, size, w - 6.0, max_lines, helvetica_width);
        c.push_str(&format!("3 {} Td {} TL\n", num(h - 2.0 - lh + 0.2 * size), num(lh)));
        for (k, l) in lines.iter().enumerate() {
            c.push_str(&format!("{}{} Tj\n", if k == 0 { "" } else { "T* " }, winansi_lit(l)));
        }
    } else {
        let v = visible_prefix(value, size, w - 6.0);
        c.push_str(&format!("3 {} Td {} Tj\n", num((h - size) / 2.0 + 0.22 * size), winansi_lit(v)));
    }
    c.push_str("ET Q EMC\n");
    c
}

/// Height of one row of a list box, and the size of its type.
const LIST_ROW: f32 = 14.0;
const LIST_SIZE: f32 = 12.0;

/// Size of the type of a push button of height `h`.
fn button_size(h: f32) -> f32 {
    if h >= 24.0 {
        12.0
    } else {
        10.0
    }
}

/// A list box: the options from the first that the height fits (at least one), the selected ones on a light blue
/// band, clipped to the box.
fn listbox_ap(w: f32, h: f32, options: &[String], selected: &[usize]) -> String {
    let mut c = frame(w, h);
    let rows = (((h - 2.0) / LIST_ROW) as usize).max(1).min(options.len());
    c.push_str(&format!("q 1 1 {} {} re W n\n", num(w - 2.0), num(h - 2.0)));
    for (k, o) in options.iter().take(rows).enumerate() {
        let bottom = h - 1.0 - (k + 1) as f32 * LIST_ROW;
        if selected.contains(&k) {
            c.push_str(&format!("0.6 0.76 0.95 rg 1 {} {} {} re f\n", num(bottom), num(w - 2.0), num(LIST_ROW)));
        }
        let v = visible_prefix(o, LIST_SIZE, w - 6.0);
        c.push_str(&format!("BT /Helv {} Tf 0 g 3 {} Td {} Tj ET\n", num(LIST_SIZE), num(bottom + 3.6), winansi_lit(v)));
    }
    c.push_str("Q\n");
    c
}

/// A push button: grey, bevelled (white top and left, dark grey bottom and right), black 1 pt outline, the caption
/// centred (or from the left edge, clipped, when it is wider than the button).
fn button_ap(w: f32, h: f32, caption: &str) -> String {
    let (b, size) = (2.0, button_size(h));
    let mut c = format!(
        "0.75 g 0 0 {w} {h} re f\n1 g 0 0 m 0 {h} l {w} {h} l {} {} l {b} {} l {b} {b} l f\n0.4 g {w} {h} m {w} 0 l 0 0 l {b} {b} l {} {b} l {} {} l f\n0 G 1 w 0.5 0.5 {} {} re S\n",
        num(w - b), num(h - b), num(h - b), num(w - b), num(w - b), num(h - b), num(w - 1.0), num(h - 1.0),
        w = num(w), h = num(h), b = num(b),
    );
    let tw = Font::Helvetica.text_width(caption, size);
    c.push_str(&format!(
        "q 2 2 {} {} re W n BT /Helv {} Tf 0 g {} {} Td {} Tj ET Q\n",
        num(w - 4.0), num(h - 4.0), num(size), num(((w - tw) / 2.0).max(3.0)), num((h - size) / 2.0 + 0.22 * size), winansi_lit(caption)
    ));
    c
}

/// An unsigned signature field: a thin dashed grey outline and nothing else. It draws no text, so it needs no font
/// (a PDF/UA file may hold it).
fn signature_ap(w: f32, h: f32) -> String {
    format!("0.4 G 0.75 w [3 2] 0 d 0.4 0.4 {} {} re S\n", num(w - 0.8), num(h - 0.8))
}

fn dropdown_ap(w: f32, h: f32, shown_option: Option<&str>) -> String {
    let size = font_size(h);
    let mut c = frame(w, h);
    let bw = (h - 2.0).min(18.0).min(w - 2.0);
    let (cx, cy) = (w - 1.0 - bw / 2.0, h / 2.0);
    c.push_str(&format!(
        "0.85 g {} 1 {} {} re f 0 g {} {} m {} {} l {} {} l h f\n",
        num(w - 1.0 - bw), num(bw), num(h - 2.0),
        num(cx - bw * 0.22), num(cy + bw * 0.12),
        num(cx + bw * 0.22), num(cy + bw * 0.12),
        num(cx), num(cy - bw * 0.14),
    ));
    if let Some(o) = shown_option {
        let v = visible_prefix(o, size, w - 6.0 - bw);
        c.push_str(&format!(
            "/Tx BMC q 2 2 {} {} re W n BT /Helv {} Tf 0 g 3 {} Td {} Tj ET Q EMC\n",
            num(w - 4.0 - bw), num(h - 4.0), num(size), num((h - size) / 2.0 + 0.22 * size), winansi_lit(v)
        ));
    }
    c
}

fn checkbox_ap(w: f32, h: f32, on: bool) -> String {
    let mut c = frame(w, h);
    if on {
        c.push_str(&format!(
            "0 G {} w 1 J 1 j {} {} m {} {} l {} {} l S\n",
            num((0.12 * w).max(1.0)),
            num(0.22 * w), num(0.52 * h),
            num(0.42 * w), num(0.28 * h),
            num(0.78 * w), num(0.76 * h),
        ));
    }
    c
}

fn radio_ap(w: f32, h: f32, on: bool) -> String {
    let (cx, cy, r) = (w / 2.0, h / 2.0, w / 2.0 - 0.5);
    let mut c = format!("1 g 0 G 1 w {}B\n", circle(cx, cy, r));
    if on {
        c.push_str(&format!("0 g {}f\n", circle(cx, cy, r * 0.45)));
    }
    c
}

/// The appearance streams of a field: `(state name, content)`. Every kind but a check box and a radio button has
/// one with an empty state name; check boxes `Yes` and `Off`; radio buttons their export value and `Off`.
pub(crate) fn appearances(f: &Field) -> Vec<(String, String)> {
    let (w, h) = (f.width, f.height);
    match &f.kind {
        FieldKind::Text { value, multiline } => vec![(String::new(), text_ap(w, h, value, *multiline))],
        FieldKind::Dropdown { options, selected } => {
            vec![(String::new(), dropdown_ap(w, h, selected.map(|s| options[s].as_str())))]
        }
        FieldKind::ListBox { options, selected, .. } => vec![(String::new(), listbox_ap(w, h, options, selected))],
        FieldKind::PushButton { caption, .. } => vec![(String::new(), button_ap(w, h, caption))],
        FieldKind::Signature => vec![(String::new(), signature_ap(w, h))],
        FieldKind::Checkbox { .. } => vec![("Yes".into(), checkbox_ap(w, h, true)), ("Off".into(), checkbox_ap(w, h, false))],
        FieldKind::Radio { export, .. } => vec![(export.clone(), radio_ap(w, h, true)), ("Off".into(), radio_ap(w, h, false))],
    }
}

/// The bytes the strings of a field take in the file, over-estimated, for the content cap.
fn field_strings_bytes(f: &Field) -> usize {
    // A tooltip is written as `/TU` and `/Contents` of the widget, and a third time as `/TU` of a radio parent.
    let mut n = pdf_text_string(&f.name).len() + f.tooltip.as_deref().map_or(0, |t| 3 * pdf_text_string(t).len());
    match &f.kind {
        FieldKind::Text { value, .. } => n += pdf_text_string(value).len(),
        // The group's parent object is written once per group; charging it per button over-estimates.
        FieldKind::Radio { group, export, .. } => n += 192 + pdf_text_string(group).len() + 3 * export.len(),
        FieldKind::Dropdown { options, .. } => n += options.iter().map(|o| 2 * pdf_text_string(o).len()).sum::<usize>(),
        // `/Opt` and the chosen options again as `/V`; `/I` and the keys.
        FieldKind::ListBox { options, selected, .. } => n += 64 + options.iter().map(|o| 3 * pdf_text_string(o).len()).sum::<usize>() + 12 * selected.len(),
        FieldKind::PushButton { caption, action } => {
            n += 192 + 2 * pdf_text_string(caption).len();
            if let ButtonAction::Submit { url: u } | ButtonAction::Uri { uri: u } = action {
                n += 64 + 2 * pdf_text_string(u).len();
            }
        }
        FieldKind::Checkbox { .. } | FieldKind::Signature => {}
    }
    n
}

/// Content of the appearance of one page's worth of markup quads (page coordinates).
fn markup_ap(kind: AnnotKind, quads: &[&AQuad]) -> String {
    let mut c = String::new();
    match kind {
        AnnotKind::Highlight => {
            c.push_str("/GS0 gs 1 1 0 rg\n");
            for q in quads {
                c.push_str(&format!(
                    "{} {} m {} {} l {} {} l {} {} l h f\n",
                    num(q.x0), num(q.y1), num(q.x1), num(q.y1), num(q.x1), num(q.y0), num(q.x0), num(q.y0)
                ));
            }
        }
        AnnotKind::Underline | AnnotKind::StrikeOut => {
            c.push_str("1 0 0 RG 1 w\n");
            for q in quads {
                // The baseline of a line box sits a sixth of its height above the bottom (see `Layout::text`).
                let y = if kind == AnnotKind::Underline { q.y0 + (q.y1 - q.y0) / 6.0 } else { (q.y0 + q.y1) / 2.0 };
                c.push_str(&format!("{} {} m {} {} l S\n", num(q.x0), num(y), num(q.x1), num(y)));
            }
        }
        AnnotKind::Note => {
            let q = quads[0];
            let (x, y) = (q.x0, q.y0);
            let p = |dx: f32, dy: f32| format!("{} {}", num(x + dx), num(y + dy));
            c.push_str(&format!(
                "1 1 0 rg 0 G 0.8 w {} m {} l {} l {} l {} l h B\n",
                p(3.0, 2.0), p(17.0, 2.0), p(17.0, 14.0), p(13.0, 18.0), p(3.0, 18.0)
            ));
            c.push_str(&format!("{} m {} l {} l S\n", p(13.0, 18.0), p(13.0, 14.0), p(17.0, 14.0)));
            for dy in [6.0, 9.0, 12.0] {
                c.push_str(&format!("{} m {} l S\n", p(6.0, dy), p(14.0, dy)));
            }
        }
    }
    c
}

// ----------------------------------------------------------------------------------------------------------------
// Layout
// ----------------------------------------------------------------------------------------------------------------

/// One annotation of the block being laid out, or already laid out.
pub(crate) struct AnnotRt<'a> {
    pub kind: AnnotKind,
    pub contents: &'a str,
    /// Its `Annot` structure element (PDF/UA), once the block is laid out; `NONE` otherwise.
    pub rec: u32,
    /// Quads (or the note rectangle) recorded so far.
    pub n: usize,
    /// The page of its last quad.
    pub last_page: usize,
}

/// One rectangle of an annotation on one page: a line of marked text, or the note icon.
pub(crate) struct AQuad {
    pub annot: usize,
    pub page: usize,
    pub x0: f32,
    pub y0: f32,
    pub x1: f32,
    pub y1: f32,
}

/// A field laid out: where it is and its appearance streams.
pub(crate) struct FieldPlace<'a> {
    pub field: &'a Field,
    pub page: usize,
    pub x: f32,
    pub y: f32,
    /// Its `Form` structure element (PDF/UA); `NONE` otherwise.
    pub form: u32,
    pub aps: Vec<(String, String)>,
}

impl<'a> Layout<'a> {
    /// Starts the annotations of the block about to be laid out.
    pub(crate) fn begin_annots(&mut self, items: &'a [(usize, AnnotKind, String)]) {
        let start = self.annots.len();
        for (_, kind, contents) in items {
            self.annots.push(AnnotRt { kind: *kind, contents, rec: NONE, n: 0, last_page: usize::MAX });
        }
        self.active_annots = start..self.annots.len();
        self.note_pending = items.iter().any(|a| a.1 == AnnotKind::Note);
    }

    /// Ends the annotations of the block just laid out: in PDF/UA mode each gets an `Annot` structure element.
    pub(crate) fn end_annots(&mut self) {
        if self.ua {
            for a in self.active_annots.clone() {
                if self.annots[a].n > 0 {
                    self.annots[a].rec = self.push_rec(Sk::Annot, 0, NONE, 0);
                }
            }
        }
        self.active_annots = 0..0;
        self.note_pending = false;
    }

    /// Charges the first quad of an annotation on a page: its dictionary, appearance stream and, in PDF/UA mode,
    /// its `/Contents` and object reference. The caller checks the size.
    fn charge_annot(&mut self, a: usize) {
        self.nav_bytes += 640 + pdf_text_string(self.annots[a].contents).len();
        if self.ua {
            self.nav_bytes += 128 + Sk::Objr.cost();
        }
    }

    /// Records the note icons of the block at `top` (the top edge of its first line, image or SVG) on `page`.
    pub(crate) fn note_here(&mut self, page: usize, top: f32) {
        if !std::mem::take(&mut self.note_pending) {
            return;
        }
        for a in self.active_annots.clone() {
            if self.annots[a].kind != AnnotKind::Note {
                continue;
            }
            let x1 = (self.page.margin_left - 5.0).max(20.0);
            let y1 = top.max(20.0);
            self.aquads.push(AQuad { annot: a, page, x0: x1 - 20.0, y0: y1 - 20.0, x1, y1 });
            self.annots[a].n += 1;
            self.annots[a].last_page = page;
            self.charge_annot(a);
        }
    }

    /// Records one line of the text block being laid out for each of its markup annotations.
    pub(crate) fn markup_quad(&mut self, page: usize, x0: f32, y0: f32, x1: f32, y1: f32) {
        for a in self.active_annots.clone() {
            if !self.annots[a].kind.is_markup() {
                continue;
            }
            self.nav_bytes += 192;
            if self.annots[a].last_page != page {
                self.annots[a].last_page = page;
                self.charge_annot(a);
            }
            self.annots[a].n += 1;
            self.aquads.push(AQuad { annot: a, page, x0, y0, x1, y1 });
        }
    }

    /// Lays out a field like an image: at the left margin, on a new page when it does not fit, 8 pt below it. It
    /// draws nothing on the page: its widget is an annotation with an appearance stream.
    pub(crate) fn field(&mut self, f: &'a Field) -> Result<(), Error> {
        if self.y - f.height < self.page.margin_bottom && !self.at_top() {
            self.new_page()?;
        }
        if self.marks_placed < self.marks.len() {
            self.place_marks(self.last(), self.y);
        }
        let y = self.y - f.height;
        let aps = appearances(f);
        self.nav_bytes += 256 + field_strings_bytes(f) + aps.iter().map(|(s, c)| 192 + c.len() + 2 * s.len()).sum::<usize>();
        let mut form = NONE;
        if self.ua {
            self.nav_bytes += 128 + Sk::Objr.cost();
            form = self.push_rec(Sk::Form, 0, NONE, 0);
        }
        self.check_size()?;
        self.fields.push(FieldPlace { field: f, page: self.last(), x: self.page.margin_left, y, form, aps });
        self.y = y - 8.0;
        Ok(())
    }
}

// ----------------------------------------------------------------------------------------------------------------
// Objects
// ----------------------------------------------------------------------------------------------------------------

/// One annotation object (one annotation on one page).
pub(crate) struct AnnotObj {
    id: usize,
    ap: usize,
    page: usize,
    annot: usize,
    quads: Range<usize>,
    rect: [f32; 4],
    key: Option<usize>,
}

pub(crate) struct RadioGroup<'a> {
    name: &'a str,
    id: usize,
    kids: Vec<usize>,
}

/// The object numbers of one widget and its appearance streams (one per state).
pub(crate) struct Widget {
    id: usize,
    aps: Range<usize>,
    parent: Option<usize>,
    key: Option<usize>,
}

enum Top {
    Single(usize),
    Radio(usize),
}

/// Everything `Layout::write_extras` needs, decided once the numbering is known.
pub(crate) struct Extras<'a> {
    order: Vec<usize>,
    annots: Vec<AnnotObj>,
    groups: Vec<RadioGroup<'a>>,
    tops: Vec<Top>,
    widgets: Vec<Widget>,
    acroform: Option<usize>,
    /// The `/Helv` font object, and in PDF/UA and PDF/A mode the descriptor next to it that this adds.
    helv: usize,
    helv_extra: Option<usize>,
    /// `(page, object)` of every annotation and widget, in the order of the page's `/Annots` entries.
    pub page_objs: Vec<(usize, usize)>,
    /// One more than the highest parent-tree key in use.
    pub next_key: usize,
}

impl Extras<'_> {
    pub(crate) fn acroform(&self) -> Option<usize> {
        self.acroform
    }
}

impl<'a> Layout<'a> {
    /// Numbers the objects of annotations and fields from `first`, and in PDF/UA mode adds the object references
    /// to `recs` and `annot_keys` (keys from `key`, ascending). `builtin` is whether object 3 is Helvetica.
    pub(crate) fn plan_extras(&self, first: usize, builtin: bool, recs: &mut Vec<Rec>, annot_keys: &mut Vec<(usize, u32)>, mut key: usize) -> Extras<'a> {
        let mut next = first;
        let mut order: Vec<usize> = (0..self.aquads.len()).collect();
        order.sort_by_key(|&k| (self.aquads[k].annot, self.aquads[k].page));
        let mut annots = Vec::new();
        let mut s = 0;
        while s < order.len() {
            let (a, p) = (self.aquads[order[s]].annot, self.aquads[order[s]].page);
            let mut e = s + 1;
            while e < order.len() && (self.aquads[order[e]].annot, self.aquads[order[e]].page) == (a, p) {
                e += 1;
            }
            let rect = order[s..e].iter().fold([f32::MAX, f32::MAX, f32::MIN, f32::MIN], |r, &k| {
                let q = &self.aquads[k];
                [r[0].min(q.x0), r[1].min(q.y0), r[2].max(q.x1), r[3].max(q.y1)]
            });
            let mut key_here = None;
            if self.ua {
                let owner = self.annots[a].rec;
                debug_assert!(owner != NONE, "an annotation that drew a rectangle has an Annot element");
                recs.push(Rec { kind: Sk::Objr, parent: owner, page: p as u32, aux: next as u32 });
                annot_keys.push((key, owner));
                key_here = Some(key);
                key += 1;
            }
            annots.push(AnnotObj { id: next, ap: next + 1, page: p, annot: a, quads: s..e, rect, key: key_here });
            next += 2;
            s = e;
        }
        let mut groups: Vec<RadioGroup> = Vec::new();
        let mut group_of: BTreeMap<&str, usize> = BTreeMap::new();
        let mut tops = Vec::new();
        let mut widgets = Vec::with_capacity(self.fields.len());
        for (pi, pl) in self.fields.iter().enumerate() {
            let mut parent = None;
            match &pl.field.kind {
                FieldKind::Radio { group, .. } => {
                    let gi = match group_of.get(group.as_str()) {
                        Some(&gi) => gi,
                        None => {
                            groups.push(RadioGroup { name: group, id: next, kids: Vec::new() });
                            next += 1;
                            group_of.insert(group, groups.len() - 1);
                            tops.push(Top::Radio(groups.len() - 1));
                            groups.len() - 1
                        }
                    };
                    groups[gi].kids.push(pi);
                    parent = Some(groups[gi].id);
                }
                _ => tops.push(Top::Single(pi)),
            }
            let id = next;
            let aps = id + 1..id + 1 + pl.aps.len();
            next = aps.end;
            let mut key_here = None;
            if self.ua {
                recs.push(Rec { kind: Sk::Objr, parent: pl.form, page: pl.page as u32, aux: id as u32 });
                annot_keys.push((key, pl.form));
                key_here = Some(key);
                key += 1;
            }
            widgets.push(Widget { id, aps, parent, key: key_here });
        }
        let mut page_objs: Vec<(usize, usize)> = annots.iter().map(|a| (a.page, a.id)).collect();
        page_objs.extend(self.fields.iter().zip(&widgets).map(|(p, w)| (p.page, w.id)));
        let (mut acroform, mut helv, mut helv_extra) = (None, 3, None);
        if !self.fields.is_empty() {
            acroform = Some(next);
            next += 1;
            if !builtin {
                helv = next;
                helv_extra = Some(next + 1);
            }
        }
        Extras { order, annots, groups, tops, widgets, acroform, helv, helv_extra, page_objs, next_key: key }
    }

    /// Writes the objects `plan_extras` numbered.
    pub(crate) fn write_extras(&self, w: &mut Writer, ex: &Extras, first_page: usize) {
        let page_obj = |p: usize| first_page + 2 * p + 1;
        let flate = |w: &mut Writer, id: usize, bbox: [f32; 4], res: &str, content: &str| {
            let data = w.deflater.deflate(content.as_bytes());
            // `Resources` is required of a form XObject in PDF 2.0, also when the content needs none.
            let res = if res.is_empty() { " /Resources << >>" } else { res };
            w.stream(
                id,
                format!(
                    "<< /Type /XObject /Subtype /Form /BBox [{} {} {} {}]{res} /Filter /FlateDecode /Length {} >>",
                    num(bbox[0]), num(bbox[1]), num(bbox[2]), num(bbox[3]), data.len()
                ),
                data,
            );
        };
        let ua_key = |k: Option<usize>| k.map(|k| format!(" /StructParent {k}")).unwrap_or_default();
        for a in &ex.annots {
            let rt = &self.annots[a.annot];
            let quads: Vec<&AQuad> = ex.order[a.quads.clone()].iter().map(|&k| &self.aquads[k]).collect();
            let r = a.rect;
            let mut d = format!(
                "<< /Type /Annot /Subtype /{} /Rect [{} {} {} {}] /Contents {} /C {} /F 4 /P {} 0 R",
                rt.kind.subtype(), num(r[0]), num(r[1]), num(r[2]), num(r[3]), pdf_text_string(rt.contents), rt.kind.colour(), page_obj(a.page)
            );
            if rt.kind.is_markup() {
                d.push_str(" /QuadPoints [");
                for (n, q) in quads.iter().enumerate() {
                    if n > 0 {
                        d.push(' ');
                    }
                    d.push_str(&format!(
                        "{} {} {} {} {} {} {} {}",
                        num(q.x0), num(q.y1), num(q.x1), num(q.y1), num(q.x0), num(q.y0), num(q.x1), num(q.y0)
                    ));
                }
                d.push(']');
            } else {
                d.push_str(" /Name /Note");
            }
            d.push_str(&format!("{} /AP << /N {} 0 R >> >>", ua_key(a.key), a.ap));
            w.obj(a.id, d.into_bytes());
            let res = if rt.kind == AnnotKind::Highlight { " /Resources << /ExtGState << /GS0 << /Type /ExtGState /BM /Multiply >> >> >>" } else { "" };
            flate(w, a.ap, r, res, &markup_ap(rt.kind, &quads));
        }
        for g in &ex.groups {
            let first = self.fields[g.kids[0]].field;
            let FieldKind::Radio { .. } = &first.kind else { unreachable!("a radio group holds radio buttons") };
            let selected = g.kids.iter().find_map(|&k| match &self.fields[k].field.kind {
                FieldKind::Radio { export, selected: true, .. } => Some(pdf_name(export)),
                _ => None,
            });
            let mut d = format!(
                "<< /FT /Btn /Ff {} /T {} /V {} /DA (/Helv 0 Tf 0 g) /Kids [",
                flags(first) | (1 << 15) | (1 << 14),
                pdf_text_string(g.name),
                selected.as_deref().unwrap_or("/Off")
            );
            for (n, &k) in g.kids.iter().enumerate() {
                if n > 0 {
                    d.push(' ');
                }
                d.push_str(&format!("{} 0 R", ex.widgets[k].id));
            }
            d.push(']');
            if let Some(t) = g.kids.iter().find_map(|&k| self.fields[k].field.tooltip.as_deref()) {
                d.push_str(&format!(" /TU {}", pdf_text_string(t)));
            }
            d.push_str(" >>");
            w.obj(g.id, d.into_bytes());
        }
        for (pl, wd) in self.fields.iter().zip(&ex.widgets) {
            let f = pl.field;
            let rect = [pl.x, pl.y, pl.x + f.width, pl.y + f.height];
            let mut d = format!(
                "<< /Type /Annot /Subtype /Widget /Rect [{} {} {} {}] /P {} 0 R /F 4",
                num(rect[0]), num(rect[1]), num(rect[2]), num(rect[3]), page_obj(pl.page)
            );
            if let Some(t) = &f.tooltip {
                // `/Contents` repeats the tooltip: PDF/UA-2 8.10.2.3 wants it for a widget without a visible label.
                let t = pdf_text_string(t);
                d.push_str(&format!(" /TU {t} /Contents {t}"));
            }
            d.push_str(&ua_key(wd.key));
            let size = font_size(f.height);
            let state = |name: &str| pdf_name(name);
            let mut res = String::new();
            match &f.kind {
                FieldKind::Text { value, multiline } => {
                    d.push_str(&format!(" /FT /Tx /Ff {} /T {}", flags(f) | if *multiline { 1 << 12 } else { 0 }, pdf_text_string(&f.name)));
                    if !value.is_empty() {
                        d.push_str(&format!(" /V {}", pdf_text_string(value)));
                    }
                    d.push_str(&format!(" /DA (/Helv {} Tf 0 g) /AP << /N {} 0 R >>", num(size), wd.aps.start));
                    res = format!(" /Resources << /Font << /Helv {} 0 R >> >>", ex.helv);
                }
                FieldKind::Dropdown { options, selected } => {
                    d.push_str(&format!(" /FT /Ch /Ff {} /T {} /Opt [", flags(f) | (1 << 17), pdf_text_string(&f.name)));
                    for (n, o) in options.iter().enumerate() {
                        if n > 0 {
                            d.push(' ');
                        }
                        d.push_str(&pdf_text_string(o));
                    }
                    d.push(']');
                    if let Some(s) = selected {
                        d.push_str(&format!(" /V {}", pdf_text_string(&options[*s])));
                    }
                    d.push_str(&format!(" /DA (/Helv {} Tf 0 g) /AP << /N {} 0 R >>", num(size), wd.aps.start));
                    res = format!(" /Resources << /Font << /Helv {} 0 R >> >>", ex.helv);
                }
                FieldKind::ListBox { options, selected, multi_select } => {
                    d.push_str(&format!(" /FT /Ch /Ff {} /T {} /Opt [", flags(f) | if *multi_select { 1 << 21 } else { 0 }, pdf_text_string(&f.name)));
                    for (n, o) in options.iter().enumerate() {
                        if n > 0 {
                            d.push(' ');
                        }
                        d.push_str(&pdf_text_string(o));
                    }
                    d.push_str("] /TI 0");
                    if !selected.is_empty() {
                        // `/I` is ascending by the standard; `/V` follows it.
                        let mut idx = selected.clone();
                        idx.sort_unstable();
                        let vals: Vec<String> = idx.iter().map(|&k| pdf_text_string(&options[k])).collect();
                        if *multi_select {
                            d.push_str(&format!(" /V [{}]", vals.join(" ")));
                        } else {
                            d.push_str(&format!(" /V {}", vals[0]));
                        }
                        let nums: Vec<String> = idx.iter().map(usize::to_string).collect();
                        d.push_str(&format!(" /I [{}]", nums.join(" ")));
                    }
                    d.push_str(&format!(" /DA (/Helv {} Tf 0 g) /AP << /N {} 0 R >>", num(LIST_SIZE), wd.aps.start));
                    res = format!(" /Resources << /Font << /Helv {} 0 R >> >>", ex.helv);
                }
                FieldKind::PushButton { caption, action } => {
                    d.push_str(&format!(
                        " /FT /Btn /Ff {} /T {} /MK << /CA {} /BC [0] /BG [0.75] >> /DA (/Helv {} Tf 0 g)",
                        flags(f) | (1 << 16), pdf_text_string(&f.name), pdf_text_string(caption), num(button_size(f.height))
                    ));
                    match action {
                        ButtonAction::None => {}
                        // Flags 4 is ExportFormat: the values go out in HTML form encoding.
                        ButtonAction::Submit { url } => {
                            d.push_str(&format!(" /A << /S /SubmitForm /F << /Type /Filespec /FS /URL /F {} >> /Flags 4 >>", pdf_text_string(url)))
                        }
                        ButtonAction::Reset => d.push_str(" /A << /S /ResetForm >>"),
                        ButtonAction::Uri { uri } => d.push_str(&format!(" /A << /S /URI /URI {} >>", pdf_text_string(uri))),
                    }
                    d.push_str(&format!(" /AP << /N {} 0 R >>", wd.aps.start));
                    res = format!(" /Resources << /Font << /Helv {} 0 R >> >>", ex.helv);
                }
                FieldKind::Signature => {
                    d.push_str(&format!(" /FT /Sig /Ff {} /T {} /AP << /N {} 0 R >>", flags(f), pdf_text_string(&f.name), wd.aps.start));
                }
                FieldKind::Checkbox { checked } => {
                    let st = if *checked { "/Yes" } else { "/Off" };
                    d.push_str(&format!(
                        " /FT /Btn /Ff {} /T {} /V {st} /AS {st} /DA (/Helv 0 Tf 0 g) /AP << /N << /Yes {} 0 R /Off {} 0 R >> >>",
                        flags(f), pdf_text_string(&f.name), wd.aps.start, wd.aps.start + 1
                    ));
                }
                FieldKind::Radio { export, selected, .. } => {
                    let parent = wd.parent.expect("a radio button has a parent");
                    let on = state(export);
                    d.push_str(&format!(
                        " /Parent {parent} 0 R /AS {} /AP << /N << {on} {} 0 R /Off {} 0 R >> >>",
                        if *selected { on.as_str() } else { "/Off" }, wd.aps.start, wd.aps.start + 1
                    ));
                }
            }
            d.push_str(" >>");
            w.obj(wd.id, d.into_bytes());
            for (n, (_, content)) in pl.aps.iter().enumerate() {
                flate(w, wd.aps.start + n, [0.0, 0.0, f.width, f.height], &res, content);
            }
        }
        if let Some(id) = ex.acroform {
            let mut d = String::from("<< /Fields [");
            for (n, t) in ex.tops.iter().enumerate() {
                if n > 0 {
                    d.push(' ');
                }
                let obj = match t {
                    Top::Single(pi) => ex.widgets[*pi].id,
                    Top::Radio(gi) => ex.groups[*gi].id,
                };
                d.push_str(&format!("{obj} 0 R"));
            }
            d.push_str(&format!("] /DA (/Helv 0 Tf 0 g) /DR << /Font << /Helv {} 0 R >> >> >>", ex.helv));
            w.obj(id, d.into_bytes());
            if let Some(desc) = ex.helv_extra {
                super::write_builtin_font(w, Font::Helvetica, ex.helv, desc);
            }
        }
    }
}

/// The `/Ff` bits every field kind shares: read-only (1) and required (2).
fn flags(f: &Field) -> u32 {
    u32::from(f.read_only) | (u32::from(f.required) << 1)
}
