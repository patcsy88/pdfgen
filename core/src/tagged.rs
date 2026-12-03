//! Tagged PDF (PDF/UA): the structure tree written by `Layout::finish` from a flat list of records.
//!
//! `Layout` appends one [`Rec`] per structure element and per marked-content reference while it lays out, in
//! reading order. Every record names its parent by index, and a parent always precedes its children, so the
//! tree is built with one counting pass and one fill pass (linear in the record count): no recursion, no
//! per-element allocation beyond the object text. Link annotations add their object references (`OBJR`) to the
//! list before [`write`] runs.

use super::{pdf_text_string, Writer};

/// No parent, no link record, no value.
pub(crate) const NONE: u32 = u32::MAX;

/// What a record is.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Sk {
    /// The one root element, `Document`.
    Document,
    /// `H1` to `H6`.
    Heading(u8),
    P,
    Table,
    Tr,
    /// A header cell, with a column scope.
    Th,
    Td,
    /// An image or SVG; `aux` indexes the alternative texts.
    Figure,
    /// Holds the marked content and the annotations of a linked block.
    Link,
    /// A reference to marked content: `page` and `aux` (the MCID).
    Mcr,
    /// A reference to a link annotation: `page` and `aux` (the annotation's object number).
    Objr,
    /// A note or text-markup annotation of a block (holds the object reference to the annotation).
    Annot,
    /// A form field (holds the object reference to its widget).
    Form,
}

impl Sk {
    /// An element with its own object, as opposed to a reference written inline in its parent's `/K`.
    pub(crate) fn is_elem(self) -> bool {
        !matches!(self, Sk::Mcr | Sk::Objr)
    }

    /// Bytes charged to the content cap for the record: its object or inline reference, its parent-tree entry
    /// and the bookkeeping, over-estimated.
    pub(crate) fn cost(self) -> usize {
        match self {
            Sk::Mcr => 64,
            Sk::Objr => 96,
            _ => 208,
        }
    }

    fn name(self) -> String {
        match self {
            Sk::Document => "Document".into(),
            Sk::Heading(l) => format!("H{l}"),
            Sk::P => "P".into(),
            Sk::Table => "Table".into(),
            Sk::Tr => "TR".into(),
            Sk::Th => "TH".into(),
            Sk::Td => "TD".into(),
            Sk::Figure => "Figure".into(),
            Sk::Annot => "Annot".into(),
            Sk::Form => "Form".into(),
            Sk::Link => "Link".into(),
            Sk::Mcr | Sk::Objr => unreachable!("references have no structure type"),
        }
    }
}

/// One element or reference of the tree. `parent` indexes the record list (`NONE` for the `Document`).
#[derive(Clone, Copy, Debug)]
pub(crate) struct Rec {
    pub kind: Sk,
    pub parent: u32,
    pub page: u32,
    pub aux: u32,
}

/// What [`write`] needs besides the records.
pub(crate) struct Input<'a> {
    pub recs: &'a [Rec],
    /// [`element_ids`] of `recs`.
    pub ids: &'a [u32],
    /// Alternative texts of the `Figure` records, by `aux`.
    pub alts: &'a [&'a str],
    /// Marked-content sequences on each page, so the number of MCIDs.
    pub mcids: &'a [u32],
    /// Object number of the `StructTreeRoot`; the parent tree and the namespace of the structure types are the
    /// next two, the elements follow.
    pub root: usize,
    /// Object number of the content stream of page 0; page `i` is the object `first_page + 2 * i + 1`.
    pub first_page: usize,
    /// `(StructParent key, record of its Link)` of every link annotation, ascending by key.
    pub annots: &'a [(usize, u32)],
    /// One more than the highest key of the parent tree.
    pub next_key: usize,
}

/// The namespace of the PDF 2.0 structure types (ISO 32000-2 14.8.6). ISO 14289-2 8.2.5.2 wants the `Document`
/// element in it, and every element is, so no element depends on the default namespace.
const NAMESPACE: &str = "http://iso.org/pdf2/ssn";

/// The object number of each element record (0 for a reference, which has none), as [`write`] numbers them: the
/// elements follow the root, the parent tree and the namespace, in record order.
pub(crate) fn element_ids(recs: &[Rec], root: usize) -> Vec<u32> {
    let mut next = root + 3;
    recs.iter()
        .enumerate()
        .map(|(i, r)| {
            debug_assert!(r.parent == NONE || (r.parent as usize) < i, "a parent precedes its children");
            if r.kind.is_elem() {
                next += 1;
                (next - 1) as u32
            } else {
                0
            }
        })
        .collect()
}

/// Writes the `StructTreeRoot`, the parent tree, the namespace and every element, as objects `root`, `root + 1`,
/// `root + 2`, `root + 3`...
pub(crate) fn write(w: &mut Writer, t: &Input) {
    let recs = t.recs;
    let n = recs.len();
    let id = t.ids;
    // Children of each record, in record order: a counting sort by parent.
    let mut start = vec![0u32; n + 1];
    for r in recs.iter().filter(|r| r.parent != NONE) {
        start[r.parent as usize + 1] += 1;
    }
    for i in 0..n {
        start[i + 1] += start[i];
    }
    let mut kids = vec![0u32; start[n] as usize];
    let mut fill = start.clone();
    for (i, r) in recs.iter().enumerate().filter(|(_, r)| r.parent != NONE) {
        let p = r.parent as usize;
        kids[fill[p] as usize] = i as u32;
        fill[p] += 1;
    }
    let page_obj = |p: u32| t.first_page + 2 * p as usize + 1;
    for (i, r) in recs.iter().enumerate().filter(|(_, r)| r.kind.is_elem()) {
        let parent = if r.parent == NONE { t.root } else { id[r.parent as usize] as usize };
        let mut d = format!("<< /Type /StructElem /S /{} /NS {} 0 R /P {parent} 0 R", r.kind.name(), t.root + 2);
        if r.kind == Sk::Figure {
            d.push_str(&format!(" /Alt {}", pdf_text_string(t.alts[r.aux as usize])));
        }
        if r.kind == Sk::Th {
            d.push_str(" /A << /O /Table /Scope /Column >>");
        }
        let ks = &kids[start[i] as usize..start[i + 1] as usize];
        if !ks.is_empty() {
            d.push_str(" /K [");
            for &k in ks {
                let c = &recs[k as usize];
                match c.kind {
                    Sk::Mcr => d.push_str(&format!("<< /Type /MCR /Pg {} 0 R /MCID {} >> ", page_obj(c.page), c.aux)),
                    Sk::Objr => d.push_str(&format!("<< /Type /OBJR /Pg {} 0 R /Obj {} 0 R >> ", page_obj(c.page), c.aux)),
                    _ => d.push_str(&format!("{} 0 R ", id[k as usize])),
                }
            }
            d.push(']');
        }
        d.push_str(" >>");
        w.obj(id[i] as usize, d.into_bytes());
    }
    // Parent tree: page `p` (`/StructParents p`) maps each MCID to the element holding its reference; each
    // annotation key maps to its `Link`.
    let mut off = vec![0usize; t.mcids.len() + 1];
    for (p, &m) in t.mcids.iter().enumerate() {
        off[p + 1] = off[p] + m as usize;
    }
    let mut owner = vec![NONE; off[t.mcids.len()]];
    for r in recs.iter().filter(|r| r.kind == Sk::Mcr) {
        owner[off[r.page as usize] + r.aux as usize] = r.parent;
    }
    let mut nums = String::from("<< /Nums [");
    for p in 0..t.mcids.len() {
        nums.push_str(&format!("{p} ["));
        for &o in &owner[off[p]..off[p + 1]] {
            if o == NONE {
                nums.push_str("null ");
            } else {
                nums.push_str(&format!("{} 0 R ", id[o as usize]));
            }
        }
        nums.push_str("] ");
    }
    for &(key, link) in t.annots {
        nums.push_str(&format!("{key} {} 0 R ", id[link as usize]));
    }
    nums.push_str("] >>");
    w.obj(t.root + 1, nums.into_bytes());
    w.obj(t.root + 2, format!("<< /Type /Namespace /NS ({NAMESPACE}) >>").into_bytes());
    w.obj(
        t.root,
        format!(
            "<< /Type /StructTreeRoot /K [{} 0 R] /ParentTree {} 0 R /ParentTreeNextKey {} /Namespaces [{} 0 R] >>",
            id[0],
            t.root + 1,
            t.next_key,
            t.root + 2
        )
        .into_bytes(),
    );
}
