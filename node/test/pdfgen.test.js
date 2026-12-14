// Tests for the koffi wrapper. Every PDF is written to node/test-output/ and must pass
// `qpdf --check`; the Arlington and content-stream checks then run over the whole
// directory via `PDFGEN_CHECK_DIR=node/test-output cargo test -p pdfgen-core --test external_pdfs`.
// qpdf is not a PDF 2.0 conformance validator; see README.md for what the checks cover.
import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import { cpSync, existsSync, mkdirSync, mkdtempSync, readFileSync, realpathSync, rmSync, symlinkSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { dirname, join } from 'node:path';
import { before, describe, it } from 'node:test';
import { fileURLToPath, pathToFileURL } from 'node:url';
import { Worker } from 'node:worker_threads';
import { AnnotKind, Band, ButtonAction, Font, Limit, MetadataField, PageSlot, PdfaLevel, PdfDocument, PdfError, PdfTable, PdfUaLevel, Permission } from '../src/index.js';
import { n } from '../src/native.js';
import { ITERATIONS, WORKERS, buildDocument } from './stress-worker.js';

const outDir = join(dirname(fileURLToPath(import.meta.url)), '..', 'test-output');

before(() => {
  rmSync(outDir, { recursive: true, force: true });
  mkdirSync(outDir, { recursive: true });
});

function qpdf(...args) {
  const r = spawnSync('qpdf', args, { encoding: 'utf8' });
  if (r.error) throw new Error('qpdf must be installed to run these tests (apt install qpdf)', { cause: r.error });
  return { status: r.status, output: r.stdout + r.stderr };
}

/** Writes the PDF to test-output/, requires `qpdf --check` to exit 0, returns the path. */
function checked(name, pdf) {
  const path = join(outDir, name);
  writeFileSync(path, pdf);
  const r = qpdf('--check', path);
  assert.equal(r.status, 0, `qpdf --check exited ${r.status} for ${name}:\n${r.output}`);
  return path;
}

function pageCount(path) {
  const r = qpdf('--show-npages', path);
  assert.equal(r.status, 0, r.output);
  return Number(r.output.trim());
}

/** The PDF with all streams and object streams decompressed, as text. */
function qdf(path) {
  const out = `${path}.qdf`;
  const r = qpdf('--qdf', '--object-streams=disable', path, out);
  assert.ok(r.status === 0 || r.status === 3, r.output);
  const text = readFileSync(out, 'latin1');
  rmSync(out);
  return text;
}

function gradient(w, h, channels) {
  const px = Buffer.alloc(w * h * channels);
  for (let i = 0; i < px.length; i++) px[i] = (i * 7) & 0xff;
  return px;
}

/**
 * Minimal valid baseline grayscale JPEG (flat mid-gray); `w` and `h` multiples of 8.
 * One 8x8 block is a DC code "0" plus an EOB code "0", each a 1-bit Huffman code.
 * Port of `gray_jpeg` in core/tests/pdf.rs, so qpdf can decode the DCT stream.
 */
function grayJpeg(w, h) {
  const be16 = (v) => [v >> 8, v & 0xff];
  const blocks = (w / 8) * (h / 8);
  const bits = blocks * 2;
  const data = Buffer.alloc(Math.ceil(bits / 8));
  const pad = data.length * 8 - bits;
  if (pad > 0) data[data.length - 1] |= (1 << pad) - 1;
  return Buffer.concat([
    Buffer.from([0xff, 0xd8, 0xff, 0xdb, 0x00, 0x43, 0x00]),
    Buffer.alloc(64, 1),
    Buffer.from([0xff, 0xc0, 0x00, 0x0b, 0x08, ...be16(h), ...be16(w), 0x01, 0x01, 0x11, 0x00]),
    ...[0x00, 0x10].map((classId) =>
      Buffer.concat([Buffer.from([0xff, 0xc4, 0x00, 0x14, classId, 0x01]), Buffer.alloc(15), Buffer.from([0x00])]),
    ),
    Buffer.from([0xff, 0xda, 0x00, 0x08, 0x01, 0x01, 0x00, 0x00, 0x3f, 0x00]),
    data,
    Buffer.from([0xff, 0xd9]),
  ]);
}

function render(build) {
  const doc = new PdfDocument();
  try {
    build(doc);
    return doc.render();
  } finally {
    doc.dispose();
  }
}

describe('text', () => {
  it('reports the native version', () => {
    assert.match(PdfDocument.nativeVersion, /^\d+\.\d+\.\d+/);
  });

  it('draws text, including non-ASCII Latin-1, as PDF 2.0', () => {
    const pdf = render((d) => d.addText('Hello from Node, café', Font.Helvetica, 14));
    assert.equal(pdf.subarray(0, 8).toString('latin1'), '%PDF-2.0');
    const text = qdf(checked('text.pdf', pdf));
    assert.match(text, /\/F1 14 Tf/);
    assert.equal(pageCount(join(outDir, 'text.pdf')), 1);
  });

  it('wraps long text onto further pages', () => {
    const pdf = render((d) => {
      for (let i = 0; i < 120; i++) d.addText(`Line ${i}: the quick brown fox jumps over the lazy dog.`, Font.Helvetica, 12);
    });
    assert.ok(pageCount(checked('flow.pdf', pdf)) >= 2);
  });

  it('is byte-identical for identical input', () => {
    const make = () => render((d) => d.addText('same', Font.Courier, 10));
    assert.deepEqual(make(), make());
  });

  it('renders an empty document as valid PDF', () => {
    assert.equal(pageCount(checked('empty.pdf', render(() => {}))), 1);
  });
});

describe('fonts', () => {
  it('declares and uses all four built-in faces', () => {
    const pdf = render((d) => {
      d.addText('sans', Font.Helvetica, 12)
        .addText('sans bold', Font.HelveticaBold, 12)
        .addText('mono', Font.Courier, 12)
        .addText('mono bold', Font.CourierBold, 12);
    });
    const text = qdf(checked('fonts.pdf', pdf));
    for (const base of ['Helvetica', 'Helvetica-Bold', 'Courier', 'Courier-Bold']) {
      assert.ok(text.includes(`/BaseFont /${base}`), `missing /BaseFont /${base}`);
    }
    for (const f of ['F1', 'F2', 'F3', 'F4']) assert.match(text, new RegExp(`/${f} 12 Tf`));
  });

  it('rejects an unknown font code and a bad size with the native message', () => {
    const doc = new PdfDocument();
    try {
      assert.throws(() => doc.addText('x', 99, 12), (e) => e instanceof PdfError && e.code === -3 && /font/.test(e.message));
      assert.throws(() => doc.addText('x', 1.5, 12), RangeError); // not cut to 1, the bold face
      assert.throws(() => doc.setPageBandStyle(Band.Header, 1.5, 9), RangeError);
      assert.throws(() => doc.addText('x', Font.Helvetica, 0), (e) => e instanceof PdfError && e.code === -3);
      assert.throws(() => doc.addText('x', Font.Helvetica, Number.NaN), (e) => e instanceof PdfError && e.code === -3);
    } finally {
      doc.dispose();
    }
  });
});

// Custom-font PDFs are Type0, which the Arlington check over test-output/ cannot validate yet, so they go to
// the OS temp dir (with a .pdf extension, which qpdf under AppArmor requires) and are deleted afterwards.
const fixtureFont = join(dirname(fileURLToPath(import.meta.url)), '..', '..', 'ffi', 'tests', 'fixtures', 'pdfgen-test.ttf');

function loadFixtureFont() {
  try {
    return readFileSync(fixtureFont);
  } catch (e) {
    throw new Error(`font fixture missing at ${fixtureFont}`, { cause: e });
  }
}

/** Requires `qpdf --check` to pass on the PDF, written to a temp dir that is removed; returns the qdf text. */
function checkedTemp(name, pdf) {
  const dir = mkdtempSync(join(tmpdir(), 'pdfgen-font-'));
  try {
    const path = join(dir, `${name}.pdf`);
    writeFileSync(path, pdf);
    const r = qpdf('--check', path);
    assert.equal(r.status, 0, `qpdf --check exited ${r.status} for ${name}:\n${r.output}`);
    return qdf(path);
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
}

describe('custom fonts', () => {
  it('draws text in an added TrueType font as Type0', () => {
    const ttf = loadFixtureFont();
    const pdf = render((d) => {
      const f = d.addFont(ttf);
      assert.ok(f.code >= 12);
      d.addText('ABCD W i \u00c4 \u0416 \u4e2d \u{1f600}', f, 14).addText('built-in still works', Font.Helvetica, 12);
    });
    const text = checkedTemp('custom', pdf);
    assert.match(text, /\/Type0/);
    assert.ok(text.includes('/BaseFont /Helvetica'));
  });

  it('gives two fonts distinct usable handles', () => {
    const ttf = loadFixtureFont();
    const pdf = render((d) => {
      const a = d.addFont(ttf);
      const b = d.addFont(ttf);
      assert.notEqual(a.code, b.code);
      d.addText('AB', a, 12).addText('CD', b, 12);
    });
    checkedTemp('two', pdf);
  });

  it('rejects a handle from another document before any native call, and works with other documents alive', () => {
    const ttf = loadFixtureFont();
    const d1 = new PdfDocument();
    const d2 = new PdfDocument();
    try {
      const f1 = d1.addFont(ttf);
      assert.throws(() => d2.addText('A', f1, 12), (e) => e instanceof TypeError && /different/.test(e.message));
      d1.addText('A', f1, 12);
      checkedTemp('others', d1.render());
    } finally {
      d1.dispose();
      d2.dispose();
    }
  });

  it('reports bad font bytes and empty bytes with the library error', () => {
    const doc = new PdfDocument();
    try {
      for (const bytes of [Buffer.from('junkjunk'), new Uint8Array(0)]) {
        assert.throws(() => doc.addFont(bytes), (e) => e instanceof PdfError && e.code === -4 && /bad font/.test(e.message));
      }
      assert.throws(() => doc.addFont('x'), TypeError);
    } finally {
      doc.dispose();
    }
  });

  it('behaves like any other call after the document is disposed', () => {
    const ttf = loadFixtureFont();
    const doc = new PdfDocument();
    const f = doc.addFont(ttf);
    doc.dispose();
    assert.throws(() => doc.addFont(ttf), /disposed/);
    assert.throws(() => doc.addText('A', f, 12), /disposed/);
  });
});

describe('tables', () => {
  const sample = () =>
    new PdfTable([120, 80, 80], 10).setHeader('Item', 'Qty', 'Price').addRow('Widget', '4', '3.50').addRow('Gadget', '12', '19.99');

  it('renders header, cells and borders', () => {
    const pdf = render((d) => {
      const t = sample();
      d.addTable(t);
      t.dispose();
    });
    const text = qdf(checked('table.pdf', pdf));
    for (const cell of ['Item', 'Qty', 'Price', 'Widget', 'Gadget', '19.99']) {
      assert.ok(text.includes(cell), `cell ${cell} not found in content stream`);
    }
  });

  it('wraps long cell text inside its column', () => {
    const pdf = render((d) => {
      const t = new PdfTable([60, 60], 10).setHeader('A', 'B').addRow('a very long cell that has to wrap across several lines', 'x');
      d.addTable(t);
      t.dispose();
    });
    checked('table_wrap.pdf', pdf);
  });

  it('splits a long table across pages and repeats the header', () => {
    const pdf = render((d) => {
      const t = new PdfTable([100, 100], 10).setHeader('HEADERCELL', 'Value');
      for (let i = 0; i < 150; i++) t.addRow(`row ${i}`, String(i));
      d.addTable(t);
      t.dispose();
    });
    const path = checked('table_pages.pdf', pdf);
    const pages = pageCount(path);
    assert.ok(pages >= 2, `expected a table spanning pages, got ${pages}`);
    assert.equal(qdf(path).split('HEADERCELL').length - 1, pages, 'header repeats once per page');
  });

  it('copies the table into the document, so disposing it afterwards is safe', () => {
    const t = sample();
    const doc = new PdfDocument();
    try {
      doc.addTable(t);
      t.dispose();
      t.dispose();
      checked('table_disposed.pdf', doc.render());
    } finally {
      doc.dispose();
    }
  });

  it('rejects strings with an embedded NUL instead of truncating them', () => {
    const doc = new PdfDocument();
    const t = new PdfTable([50, 50]);
    try {
      assert.throws(() => doc.addText('AAA\0BBB'), (e) => e instanceof TypeError && /text/.test(e.message) && /NUL/.test(e.message));
      assert.throws(() => t.setHeader('ok', 'A\0B'), (e) => e instanceof TypeError && /cells\[1\]/.test(e.message));
      assert.throws(() => t.addRow('A\0B'), (e) => e instanceof TypeError && /cells\[0\]/.test(e.message));
    } finally {
      t.dispose();
      doc.dispose();
    }
  });

  it('sizes the table from the widths it copied, not from a lying array', () => {
    class Liar extends Array {
      *[Symbol.iterator]() {
        yield 40; // one width, although length says four
      }
    }
    const t = new PdfTable(Liar.of(10, 20, 30, 40));
    const doc = new PdfDocument();
    try {
      t.addRow('a', 'b'); // two cells: only a one-column table rejects this at layout
      doc.addTable(t);
      assert.throws(() => doc.render(), (e) => e instanceof PdfError && e.code === -4 && /more cells than columns/.test(e.message));
    } finally {
      t.dispose();
      doc.dispose();
    }
  });

  it('rejects bad table arguments', () => {
    assert.throws(() => new PdfTable([]), (e) => e instanceof PdfError && e.code === -3);
    assert.throws(() => new PdfTable([0], 10), PdfError);
    assert.throws(() => new PdfTable([100], -1), PdfError);
    const t = new PdfTable([50, 50]);
    try {
      assert.throws(() => t.addRow('a', 1), TypeError);
      t.addRow('short row is fine');
      // A row with more cells than columns is only detected when the document is laid out.
      t.addRow('a', 'b', 'c');
      const doc = new PdfDocument();
      try {
        doc.addTable(t);
        assert.throws(() => doc.render(), (e) => e instanceof PdfError && e.code === -4 && /more cells than columns/.test(e.message));
      } finally {
        doc.dispose();
      }
    } finally {
      t.dispose();
    }
  });
});

describe('images', () => {
  it('embeds RGB and gray raw pixels as Flate image XObjects', () => {
    const pdf = render((d) => {
      d.addRawImage(16, 16, 3, gradient(16, 16, 3), 100).addRawImage(8, 8, 1, gradient(8, 8, 1), 50);
    });
    const text = qdf(checked('images.pdf', pdf));
    assert.match(text, /\/Subtype \/Image/);
    assert.match(text, /\/ColorSpace \/DeviceRGB/);
    assert.match(text, /\/ColorSpace \/DeviceGray/);
    assert.match(text, /\/Width 16/);
  });

  it('embeds a JPEG unchanged, and qpdf can decode it', () => {
    const jpeg = grayJpeg(64, 32);
    const path = checked('jpeg.pdf', render((d) => d.addJpeg(jpeg, 128)));
    const raw = readFileSync(path);
    assert.ok(raw.includes(jpeg), 'jpeg bytes embedded verbatim');
    const text = raw.toString('latin1');
    assert.match(text, /\/Filter \/DCTDecode/);
    assert.match(text, /\/ColorSpace \/DeviceGray/);
    assert.match(text, /\/Width 64 \/Height 32/);
  });

  it('embeds a PNG with alpha as an image plus a soft mask, and qpdf can decode it', () => {
    // 4x2 RGBA, alpha 40, 100, 160, 220 across each row.
    const png = Buffer.from(
      '89504e470d0a1a0a0000000d49484452000000040000000208060000007fa87d630000002749444154789c63606038a161c37022a582e1c4822d0c27ee3030a4000552800229408194137700d5920eb1363860360000000049454e44ae426082',
      'hex',
    );
    const path = checked('png.pdf', render((d) => d.addPng(png, 64)));
    const text = readFileSync(path).toString('latin1');
    assert.match(text, /\/Width 4 \/Height 2/);
    assert.match(text, /\/SMask/);
  });

  it('accepts a Uint8Array as well as a Buffer', () => {
    checked('image_u8.pdf', render((d) => d.addRawImage(4, 4, 1, new Uint8Array(16), 40)));
  });

  it('sends the real size of a Uint8Array subclass that lies about its length', () => {
    class Liar extends Uint8Array {
      get length() {
        return 100000; // far past the 12 real bytes
      }
    }
    checked('image_liar.pdf', render((d) => d.addRawImage(2, 2, 3, new Liar(12), 40)));
  });

  it('rejects invalid images with the native message', () => {
    const doc = new PdfDocument();
    try {
      assert.throws(() => doc.addRawImage(4, 4, 2, new Uint8Array(32), 40), (e) => e instanceof PdfError && /channels/.test(e.message));
      assert.throws(() => doc.addRawImage(4, 4, 3, new Uint8Array(5), 40), (e) => e instanceof PdfError && e.code === -4);
      assert.throws(() => doc.addRawImage(4, 4, 1, new Uint8Array(16), 0), PdfError);
      assert.throws(() => doc.addJpeg(Buffer.from('not a jpeg'), 40), PdfError);
      assert.throws(() => doc.addPng(Buffer.from('not a png'), 40), (e) => e instanceof PdfError && e.code === -4);
      assert.throws(() => doc.addPng('png', 40), TypeError);
      assert.throws(() => doc.addRawImage(-1, 4, 1, new Uint8Array(16), 40), RangeError);
      assert.throws(() => doc.addRawImage(4, 4, 1, 'pixels', 40), TypeError);
    } finally {
      doc.dispose();
    }
  });
});

const SVG =
  '<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 100 50">' +
  '<rect x="10" y="5" width="30" height="20" fill="#f00" fill-opacity="0.5"/>' +
  '<path d="M0 0 L100 50" stroke="blue"/><text x="5" y="45" font-size="8">Hi</text></svg>';

describe('svg', () => {
  it('draws an SVG as vector operators, not an image', () => {
    const path = checked('svg.pdf', render((d) => d.addSvg(SVG, 200)));
    const text = qdf(path);
    // A 100 x 50 viewBox at 200 pt is 200 x 100 pt, clipped at the top margin (y 792 - 100).
    assert.match(text, /50 692 200 100 re W n/);
    assert.match(text, /2 0 0 -2 50 792 cm/);
    assert.match(text, /1 0 0 rg/);
    assert.match(text, /0 0 1 RG/);
    assert.match(text, /0 0 m\n100 50 l\nB/); // an open path is filled (black by default) as well as stroked
    assert.match(text, /\(Hi\) Tj/);
    assert.match(text, /\/Type \/ExtGState/);
    assert.doesNotMatch(text, /\/Subtype \/Image/);
    assert.equal(pageCount(path), 1);
  });

  it('accepts a string, a Buffer and a Uint8Array alike', () => {
    const expected = render((d) => d.addSvg(SVG, 120));
    assert.ok(render((d) => d.addSvg(Buffer.from(SVG), 120)).equals(expected));
    assert.ok(render((d) => d.addSvg(new Uint8Array(Buffer.from(SVG)), 120)).equals(expected));
    checked('svg_alike.pdf', expected);
  });

  it('sends a string as UTF-8', () => {
    const svg = '<svg viewBox="0 0 100 20"><text x="1" y="15" font-size="10">caf\u00e9 \u4e2d</text></svg>';
    const text = qdf(checked('svg_utf8.pdf', render((d) => d.addSvg(svg, 100))));
    // The WinAnsi byte E9 (qdf is read as latin1) and `?` for a character outside WinAnsi.
    assert.ok(text.includes('(caf\u00e9 ?) Tj'));
  });

  it('sends the real size of a Uint8Array subclass that lies about its length', () => {
    class Liar extends Uint8Array {
      get length() {
        return 10000000;
      }
    }
    checked('svg_liar.pdf', render((d) => d.addSvg(new Liar(Buffer.from(SVG)), 50)));
  });

  it('throws a PdfError with the line and the feature for a rejected SVG, and changes nothing', () => {
    const doc = new PdfDocument();
    try {
      doc.addText('kept', Font.Helvetica, 12);
      const before = doc.render();
      assert.throws(
        () => doc.addSvg('<svg viewBox="0 0 10 10">\n<pattern id="g"/></svg>', 100),
        (e) => e instanceof PdfError && e.code === -4 && /line 2/.test(e.message) && /pattern/.test(e.message),
      );
      assert.throws(
        () => doc.addSvg('<svg viewBox="0 0 10 10"><rect width="1" height="1" fill="url(x.svg#g)"/></svg>', 100),
        (e) => e instanceof PdfError && /paint server/.test(e.message),
      );
      assert.throws(() => doc.addSvg('<!DOCTYPE svg [<!ENTITY x "y">]><svg viewBox="0 0 1 1"/>', 100), (e) => e instanceof PdfError && /DOCTYPE/.test(e.message));
      assert.throws(() => doc.addSvg(Buffer.from([0x3c, 0x73, 0xff]), 100), (e) => e instanceof PdfError && /UTF-8/.test(e.message));
      assert.throws(() => doc.addSvg(Buffer.alloc((8 << 20) + 1, 0x20), 100), (e) => e instanceof PdfError && /bytes/.test(e.message));
      assert.ok(doc.render().equals(before));
    } finally {
      doc.dispose();
    }
  });

  it('checks the width and the argument types', () => {
    const doc = new PdfDocument();
    try {
      for (const w of [0, -1, NaN, Infinity]) {
        assert.throws(() => doc.addSvg(SVG, w), (e) => e instanceof PdfError && e.code === -3 && /svg width/.test(e.message), `width ${w}`);
      }
      assert.throws(() => doc.addSvg(12, 100), TypeError);
      assert.throws(() => doc.addSvg(null, 100), TypeError);
      assert.throws(() => doc.addSvg(['<svg/>'], 100), TypeError);
      assert.throws(() => doc.addSvg('<svg viewBox="0 0 1 1">\ud800</svg>', 100), TypeError);
    } finally {
      doc.dispose();
    }
  });

  it('can be a link, an anchor target and a bookmark target', () => {
    const pdf = render((d) => {
      d.addBookmark('Figure', 1).addAnchor('fig').addSvg(SVG, 100).linkLastToUri('https://example.com/f');
      d.addText('see the figure').linkLastToAnchor('fig');
    });
    const text = qdf(checked('svg_links.pdf', pdf));
    assert.equal(text.split('/Subtype /Link').length - 1, 2);
    assert.match(text, /\/URI \(https:\/\/example\.com\/f\)/);
    assert.match(text, /\/Outlines/);
  });

  it('stacks and flows to new pages like an image', () => {
    // 300 pt high and 8 pt apart: two to a page.
    const pdf = render((d) => {
      for (let i = 0; i < 5; i++) d.addSvg('<svg viewBox="0 0 400 300"/>', 400);
    });
    assert.equal(pageCount(checked('svg_flow.pdf', pdf)), 3);
  });

  it('is byte-identical for identical input and fails on a disposed document', () => {
    assert.ok(render((d) => d.addSvg(SVG, 90)).equals(render((d) => d.addSvg(SVG, 90))));
    const doc = new PdfDocument();
    doc.dispose();
    assert.throws(() => doc.addSvg(SVG, 100), /disposed/);
  });
});

describe('page breaks and multi-page output', () => {
  it('starts a new page at each explicit break', () => {
    const pdf = render((d) => d.addText('page one').addPageBreak().addText('page two').addPageBreak().addText('page three'));
    assert.equal(pageCount(checked('breaks.pdf', pdf)), 3);
  });

  it('builds a mixed report over several pages', () => {
    const jpeg = grayJpeg(32, 32);
    const pdf = render((d) => {
      d.addText('Quarterly report', Font.HelveticaBold, 20).addText('Summary text.', Font.Helvetica, 11);
      const t = new PdfTable([140, 90, 90], 10).setHeader('Region', 'Units', 'Revenue');
      for (let i = 0; i < 60; i++) t.addRow(`Region ${i}`, String(i * 3), (i * 12.5).toFixed(2));
      d.addTable(t);
      t.dispose();
      d.addPageBreak()
        .addRawImage(16, 16, 3, gradient(16, 16, 3), 120)
        .addJpeg(jpeg, 80)
        .addText('const sample = 1;', Font.Courier, 9);
    });
    const path = checked('report.pdf', pdf);
    assert.ok(pageCount(path) >= 3);
    const text = qdf(path);
    assert.match(text, /\/BaseFont \/Helvetica-Bold/);
    assert.match(text, /\/Subtype \/Image/);
  });

  it('can render the same document twice with identical bytes', () => {
    const doc = new PdfDocument();
    try {
      doc.addText('twice');
      assert.deepEqual(doc.render(), doc.render());
    } finally {
      doc.dispose();
    }
  });
});

describe('lifecycle', () => {
  it('throws on a disposed object and tolerates double dispose', () => {
    const doc = new PdfDocument();
    doc.dispose();
    doc.dispose();
    assert.throws(() => doc.addText('x'), /disposed/);
    assert.throws(() => doc.render(), /disposed/);
    const t = new PdfTable([10]);
    t.dispose();
    assert.throws(() => t.addRow('x'), /disposed/);
  });

  it('disposes through `using`', () => {
    let kept;
    {
      using doc = new PdfDocument();
      kept = doc;
      doc.addText('scoped');
    }
    assert.throws(() => kept.render(), /disposed/);
  });

  it('rejects a non-table in addTable and a non-string text', () => {
    const doc = new PdfDocument();
    try {
      assert.throws(() => doc.addTable({}), TypeError);
      assert.throws(() => doc.addText(null), TypeError);
    } finally {
      doc.dispose();
    }
  });

  it('builds many independent documents', () => {
    for (let i = 0; i < 200; i++) {
      const pdf = render((d) => d.addText(`doc ${i}`, Font.Courier, 10));
      assert.equal(pdf.subarray(0, 5).toString('latin1'), '%PDF-');
    }
  });
});

describe('limits', () => {
  const ceilings = [
    ['Pages', Limit.Pages, 10000],
    ['ContentBytes', Limit.ContentBytes, 268435456],
    ['Columns', Limit.Columns, 256],
    ['Fonts', Limit.Fonts, 64],
    ['FontFileBytes', Limit.FontFileBytes, 16777216],
  ];

  it('defaults every limit to its ceiling', () => {
    const doc = new PdfDocument();
    try {
      for (const [name, id, ceiling] of ceilings) assert.equal(doc.getLimit(id), ceiling, name);
    } finally {
      doc.dispose();
    }
  });

  it('round-trips a lowered value for each limit', () => {
    const doc = new PdfDocument();
    try {
      for (const [name, id, ceiling] of ceilings) {
        assert.strictEqual(doc.setLimit(id, ceiling - 1), doc);
        assert.equal(doc.getLimit(id), ceiling - 1, name);
      }
    } finally {
      doc.dispose();
    }
  });

  it('rejects values above the ceiling and 0 for pages, keeping the old value', () => {
    const doc = new PdfDocument();
    try {
      doc.setLimit(Limit.Pages, 5);
      assert.throws(() => doc.setLimit(Limit.Pages, 10001), (e) => e instanceof PdfError && e.code === -3);
      assert.throws(() => doc.setLimit(Limit.Pages, 0), (e) => e instanceof PdfError && e.code === -3);
      assert.equal(doc.getLimit(Limit.Pages), 5);
      for (const [, id, ceiling] of ceilings) {
        assert.throws(() => doc.setLimit(id, ceiling + 1), (e) => e instanceof PdfError && e.code === -3);
      }
      assert.throws(() => doc.setLimit(Limit.Pages, 2 ** 53), RangeError);
    } finally {
      doc.dispose();
    }
  });

  it('sends a negative or unknown limit id to native, which rejects it with code -3', () => {
    const doc = new PdfDocument();
    try {
      assert.throws(() => doc.setLimit(99, 1), (e) => e instanceof PdfError && e.code === -3);
      assert.throws(() => doc.setLimit(-1, 1), (e) => e instanceof PdfError && e.code === -3);
      assert.throws(() => doc.getLimit(-1), (e) => e instanceof PdfError && e.code === -3);
      assert.throws(() => doc.getLimit(99), (e) => e instanceof PdfError && e.code === -3);
    } finally {
      doc.dispose();
    }
  });

  it('rejects negative and non-integer arguments before calling native', () => {
    const doc = new PdfDocument();
    try {
      for (const bad of [-1, 1.5, Number.NaN, Infinity, '1', null, 1n]) {
        assert.throws(() => doc.setLimit(Limit.Pages, bad), RangeError, `value ${String(bad)}`);
      }
      for (const bad of [1.5, Number.NaN, Infinity, '1', null, 1n, 2 ** 31]) {
        assert.throws(() => doc.setLimit(bad, 1), RangeError, `limit ${String(bad)}`);
        assert.throws(() => doc.getLimit(bad), RangeError, `limit ${String(bad)}`);
      }
      assert.equal(doc.getLimit(Limit.Pages), 10000);
    } finally {
      doc.dispose();
    }
  });

  it('fails render of a 2-page document under Pages=1 and renders a 1-page one', () => {
    const doc = new PdfDocument();
    try {
      doc.setLimit(Limit.Pages, 1);
      doc.addText('one');
      checked('limit_pages_one.pdf', doc.render());
      doc.addPageBreak().addText('two');
      assert.throws(() => doc.render(), (e) => e instanceof PdfError && e.code === -4);
    } finally {
      doc.dispose();
    }
  });

  it('fails render of a 3-column table under Columns=2 and renders it under Columns=3', () => {
    const doc = new PdfDocument();
    const t = new PdfTable([50, 50, 50], 10).setHeader('A', 'B', 'C').addRow('a', 'b', 'c');
    try {
      doc.setLimit(Limit.Columns, 2);
      doc.addTable(t);
      assert.throws(() => doc.render(), (e) => e instanceof PdfError && e.code === -4);
      doc.setLimit(Limit.Columns, 3);
      assert.equal(doc.render().subarray(0, 5).toString('latin1'), '%PDF-');
    } finally {
      t.dispose();
      doc.dispose();
    }
  });

  it('enforces FontFileBytes on addFont: fails one byte under the font size, succeeds at it', () => {
    const ttf = loadFixtureFont();
    const doc = new PdfDocument();
    try {
      doc.setLimit(Limit.FontFileBytes, ttf.length - 1);
      assert.throws(() => doc.addFont(ttf), (e) => e instanceof PdfError && e.code === -4);
      doc.setLimit(Limit.FontFileBytes, ttf.length);
      doc.addFont(ttf);
      assert.throws(() => doc.setLimit(Limit.FontFileBytes, ttf.length - 1), (e) => e instanceof PdfError && e.code === -3);
      assert.equal(doc.getLimit(Limit.FontFileBytes), ttf.length);
    } finally {
      doc.dispose();
    }
  });

  it('fails render of a text document under a tiny ContentBytes cap', () => {
    const doc = new PdfDocument();
    try {
      doc.addText('some text that needs more than one byte of page content');
      doc.setLimit(Limit.ContentBytes, 1);
      assert.throws(() => doc.render(), (e) => e instanceof PdfError && e.code === -4);
    } finally {
      doc.dispose();
    }
  });

  it('makes addFont fail under Fonts=0 and keeps the document usable', () => {
    const ttf = loadFixtureFont();
    const doc = new PdfDocument();
    try {
      doc.setLimit(Limit.Fonts, 0);
      assert.equal(doc.getLimit(Limit.Fonts), 0);
      assert.throws(() => doc.addFont(ttf), (e) => e instanceof PdfError && e.code === -4);
      doc.addText('still fine');
      assert.equal(doc.render().subarray(0, 5).toString('latin1'), '%PDF-');
    } finally {
      doc.dispose();
    }
  });

  it('rejects lowering Fonts below the fonts already added, keeping the old value', () => {
    const ttf = loadFixtureFont();
    const doc = new PdfDocument();
    try {
      doc.addFont(ttf);
      doc.addFont(ttf);
      assert.throws(() => doc.setLimit(Limit.Fonts, 1), (e) => e instanceof PdfError && e.code === -3);
      assert.equal(doc.getLimit(Limit.Fonts), 64);
      doc.setLimit(Limit.Fonts, 2);
      assert.equal(doc.getLimit(Limit.Fonts), 2);
    } finally {
      doc.dispose();
    }
  });

  it('behaves like any other call after the document is disposed', () => {
    const doc = new PdfDocument();
    doc.dispose();
    assert.throws(() => doc.setLimit(Limit.Pages, 1), /disposed/);
    assert.throws(() => doc.getLimit(Limit.Pages), /disposed/);
  });
});

describe('metadata', () => {
  const argError = (e) => e instanceof PdfError && e.code === -3;
  const withDoc = (fn) => {
    const doc = new PdfDocument();
    try {
      doc.addText('metadata');
      fn(doc);
    } finally {
      doc.dispose();
    }
  };
  const text = (pdf) => pdf.toString('utf8');

  it('freezes MetadataField with the nine ids', () => {
    assert.ok(Object.isFrozen(MetadataField));
    assert.deepEqual(Object.values(MetadataField), [0, 1, 2, 3, 4, 5, 6, 7, 8]);
    assert.deepEqual(Object.keys(MetadataField), [
      'Title', 'Author', 'Subject', 'Keywords', 'Creator', 'Producer', 'Language', 'Created', 'Modified',
    ]);
  });

  it('writes every field into the rendered bytes', () => {
    withDoc((doc) => {
      assert.strictEqual(doc.setMetadata(MetadataField.Title, 'The Title'), doc);
      doc.setMetadata(MetadataField.Author, 'An Author');
      doc.setMetadata(MetadataField.Subject, 'A Subject');
      doc.setMetadata(MetadataField.Keywords, 'one, two');
      doc.setMetadata(MetadataField.Creator, 'A Creator');
      doc.setMetadata(MetadataField.Producer, 'A Producer');
      doc.setMetadata(MetadataField.Language, 'en-GB');
      assert.strictEqual(doc.setCreated(new Date(Date.UTC(2026, 10, 29, 14, 45, 26, 987))), doc);
      assert.strictEqual(doc.setModified(new Date(Date.UTC(2027, 0, 2, 3, 4, 5))), doc);
      const pdf = doc.render();
      checked('metadata_all.pdf', pdf);
      const t = text(pdf);
      for (const s of ['The Title', 'An Author', 'A Subject', 'one, two', 'A Creator', 'A Producer', 'en-GB']) {
        assert.ok(t.includes(s), s);
      }
      assert.ok(t.includes('<dc:title>'));
      assert.ok(t.includes('/CreationDate (D:20261129144526Z)'));
      assert.ok(t.includes('/ModDate (D:20270102030405Z)'));
      assert.ok(t.includes('/Lang (en-GB)'));
      assert.ok(t.includes('2026-11-29T14:45:26Z'));
    });
  });

  it('writes a non-zero offset from an ISO string', () => {
    withDoc((doc) => {
      doc.setMetadata(MetadataField.Created, '2026-11-29T14:45:26+08:00');
      doc.setMetadata(MetadataField.Modified, '2026-11-29T14:45:26-05:30');
      const pdf = doc.render();
      checked('metadata_offset.pdf', pdf);
      const t = text(pdf);
      assert.ok(t.includes("/CreationDate (D:20261129144526+08'00)"));
      assert.ok(t.includes("/ModDate (D:20261129144526-05'30)"));
      assert.ok(t.includes('2026-11-29T14:45:26+08:00'));
    });
  });

  it('clears fields with null, undefined and the empty string', () => {
    for (const clear of [null, undefined, '']) {
      withDoc((doc) => {
        doc.setMetadata(MetadataField.Title, 'Gone Title');
        doc.setMetadata(MetadataField.Author, 'Kept Author');
        doc.setMetadata(MetadataField.Language, 'de');
        doc.setCreated(new Date(Date.UTC(2026, 0, 1)));
        doc.setMetadata(MetadataField.Title, clear);
        doc.setMetadata(MetadataField.Language, clear);
        doc.setMetadata(MetadataField.Created, clear);
        if (clear !== '') {
          doc.setCreated(new Date(Date.UTC(2026, 0, 1)));
          assert.strictEqual(doc.setCreated(clear), doc);
          doc.setModified(new Date(Date.UTC(2026, 0, 1)));
          doc.setModified(clear);
        }
        const t = text(checkedBuf('metadata_clear_one.pdf', doc.render()));
        assert.ok(!t.includes('Gone Title'));
        assert.ok(!t.includes('/Lang'));
        assert.ok(!t.includes('/CreationDate'));
        assert.ok(t.includes('Kept Author'));
        doc.setMetadata(MetadataField.Author, clear);
        const bare = text(checkedBuf('metadata_clear_all.pdf', doc.render()));
        assert.ok(!bare.includes('Kept Author'));
        assert.ok(!bare.includes('/Metadata'));
        assert.ok(!bare.includes('/Info'));
        assert.ok(!bare.includes('xpacket'));
      });
    }
  });

  it('rejects bad values with code -3 and keeps the old value', () => {
    withDoc((doc) => {
      doc.setMetadata(MetadataField.Title, 'Old Title');
      doc.setMetadata(MetadataField.Language, 'en-GB');
      doc.setMetadata(MetadataField.Created, '2026-11-29T14:45:26Z');
      assert.throws(() => doc.setMetadata(MetadataField.Title, 'bad\u0001title'), argError);
      assert.throws(() => doc.setMetadata(MetadataField.Title, 'x'.repeat(65537)), argError);
      assert.throws(() => doc.setMetadata(MetadataField.Language, 'en_GB'), argError);
      assert.throws(() => doc.setMetadata(MetadataField.Created, '2026-11-29'), argError);
      assert.throws(() => doc.setMetadata(MetadataField.Created, '2026-02-30T00:00:00Z'), argError);
      assert.throws(() => doc.setMetadata(MetadataField.Created, '2026-11-29T14:45:26.5Z'), argError);
      assert.throws(() => doc.setMetadata(99, 'x'), argError);
      assert.throws(() => doc.setMetadata(-1, 'x'), argError);
      assert.throws(() => doc.setCreated(new Date(Date.UTC(10000, 0, 1))), argError);
      const t = text(checkedBuf('metadata_rejected.pdf', doc.render()));
      assert.ok(t.includes('Old Title'));
      assert.ok(!t.includes('bad'));
      assert.ok(t.includes('/Lang (en-GB)'));
      assert.ok(t.includes('/CreationDate (D:20261129144526Z)'));
    });
  });

  it('checks argument types before calling native', () => {
    withDoc((doc) => {
      doc.setMetadata(MetadataField.Title, 'Still Here');
      for (const bad of [1.5, Number.NaN, '1', 2 ** 31, 1n]) {
        assert.throws(() => doc.setMetadata(bad, 'x'), RangeError, String(bad));
      }
      assert.throws(() => doc.setMetadata(MetadataField.Title, 5), TypeError);
      assert.throws(() => doc.setMetadata(MetadataField.Title, 'a\0b'), TypeError);
      assert.throws(() => doc.setCreated(new Date(Number.NaN)), RangeError);
      assert.throws(() => doc.setModified(new Date('nope')), RangeError);
      assert.throws(() => doc.setCreated('2026-01-01T00:00:00Z'), TypeError);
      assert.throws(() => doc.setCreated(0), TypeError);
      assert.ok(text(doc.render()).includes('Still Here'));
    });
  });

  it('truncates fractional seconds and writes UTC for a Date', () => {
    withDoc((doc) => {
      doc.setCreated(new Date('2026-11-29T23:59:59.999+02:00'));
      doc.setModified(new Date('2026-12-31T23:59:59.999Z'));
      const t = text(checkedBuf('metadata_dates.pdf', doc.render()));
      assert.ok(t.includes('/CreationDate (D:20261129215959Z)'));
      assert.ok(t.includes('/ModDate (D:20261231235959Z)'));
    });
  });

  it('renders a year below 1000 with four digits', () => {
    withDoc((doc) => {
      const d = new Date(0);
      d.setUTCFullYear(1, 0, 1);
      d.setUTCHours(0, 0, 0, 0);
      doc.setCreated(d);
      const t = text(checkedBuf('metadata_year1.pdf', doc.render()));
      assert.ok(t.includes('/CreationDate (D:00010101000000Z)'));
      assert.ok(t.includes('0001-01-01T00:00:00Z'));
    });
  });

  it('round-trips non-Latin and XML-special characters', () => {
    withDoc((doc) => {
      doc.setMetadata(MetadataField.Title, 'Тест 日本語 😀 A&B <c> "q"');
      const t = text(checkedBuf('metadata_unicode.pdf', doc.render()));
      assert.ok(t.includes('Тест 日本語 😀 A&amp;B &lt;c&gt; &quot;q&quot;'));
      assert.ok(t.includes('Тест 日本語 😀'));
      assert.ok(!t.includes('A&B'));
    });
  });

  it('behaves like any other call after the document is disposed', () => {
    const doc = new PdfDocument();
    doc.dispose();
    assert.throws(() => doc.setMetadata(MetadataField.Title, 'x'), /disposed/);
    assert.throws(() => doc.setCreated(new Date()), /disposed/);
    assert.throws(() => doc.setModified(null), /disposed/);
  });
});

describe('page headers and footers', () => {
  const argError = (e) => e instanceof PdfError && e.code === -3;
  const coreError = (e) => e instanceof PdfError && e.code === -4;
  const withDoc = (fn) => {
    const doc = new PdfDocument();
    try {
      doc.addText('page one').addPageBreak().addText('page two').addPageBreak().addText('page three');
      fn(doc);
    } finally {
      doc.dispose();
    }
  };

  it('freezes PageSlot and Band with the C ABI ids', () => {
    assert.ok(Object.isFrozen(PageSlot));
    assert.deepEqual(Object.values(PageSlot), [0, 1, 2, 3, 4, 5]);
    assert.deepEqual(Object.keys(PageSlot), [
      'HeaderLeft', 'HeaderCenter', 'HeaderRight', 'FooterLeft', 'FooterCenter', 'FooterRight',
    ]);
    assert.ok(Object.isFrozen(Band));
    assert.deepEqual(Band, { Header: 0, Footer: 1 });
  });

  it('draws texts with {page} and {pages} on every page', () => {
    withDoc((doc) => {
      assert.strictEqual(doc.setPageText(PageSlot.HeaderLeft, 'Annual {{report}}'), doc);
      doc.setPageText(PageSlot.FooterCenter, 'Page {page} of {pages}');
      doc.setPageText(PageSlot.FooterRight, 'Tëst ✓');
      const path = checked('page_text.pdf', doc.render());
      assert.equal(pageCount(path), 3);
      const t = qdf(path);
      for (const s of ['(Annual {report}) Tj', '(Page 1 of 3) Tj', '(Page 2 of 3) Tj', '(Page 3 of 3) Tj']) {
        assert.ok(t.includes(s), s);
      }
      assert.equal(t.split('(Annual {report}) Tj').length - 1, 3);
    });
  });

  it('applies a band style, numbering and skipping the first page', () => {
    withDoc((doc) => {
      doc.setPageText(PageSlot.HeaderRight, 'H {page}');
      doc.setPageText(PageSlot.FooterCenter, '{page} / {pages}');
      assert.strictEqual(doc.setPageBandStyle(Band.Footer, Font.Courier, 12), doc);
      assert.strictEqual(doc.setPageBandStyle(Band.Header, Font.HelveticaBold, 7.5), doc);
      assert.strictEqual(doc.setPageNumbering(5, true), doc);
      const path = checked('page_numbering.pdf', doc.render());
      assert.equal(pageCount(path), 3);
      const t = qdf(path);
      assert.ok(!t.includes('(5 / 7) Tj'));
      assert.ok(!t.includes('(H 5) Tj'));
      for (const s of ['(6 / 7) Tj', '(7 / 7) Tj', '(H 6) Tj', '(H 7) Tj']) assert.ok(t.includes(s), s);
      assert.ok(t.includes('/BaseFont /Courier'));
      assert.ok(t.includes('/BaseFont /Helvetica-Bold'));
    });
  });

  it('accepts a CustomFont for a band and rejects one from another document', () => {
    const ttf = loadFixtureFont();
    const other = new PdfDocument();
    try {
      const foreign = other.addFont(ttf);
      withDoc((doc) => {
        const own = doc.addFont(ttf);
        doc.setPageText(PageSlot.FooterLeft, 'Page {page}');
        assert.strictEqual(doc.setPageBandStyle(Band.Footer, own, 10), doc);
        assert.throws(() => doc.setPageBandStyle(Band.Footer, foreign, 10), TypeError);
        // Type0 PDFs stay out of test-output/: the Arlington check cannot validate them yet.
        assert.match(checkedTemp('page_custom_font', doc.render()), /\/Type0/);
      });
    } finally {
      other.dispose();
    }
  });

  it('clears a slot with null, undefined and the empty string', () => {
    for (const clear of [null, undefined, '']) {
      withDoc((doc) => {
        doc.setPageText(PageSlot.HeaderLeft, 'Gone Header');
        doc.setPageText(PageSlot.FooterLeft, 'Kept Footer');
        assert.strictEqual(doc.setPageText(PageSlot.HeaderLeft, clear), doc);
        const t = qdf(checked('page_clear_one.pdf', doc.render()));
        assert.ok(!t.includes('Gone Header'));
        assert.ok(t.includes('(Kept Footer) Tj'));
        doc.setPageText(PageSlot.FooterLeft, clear);
        const bare = qdf(checked('page_clear_all.pdf', doc.render()));
        assert.ok(!bare.includes('Kept Footer'));
      });
    }
  });

  it('rejects a bad slot, band, text, size or number with code -3 and keeps the old value', () => {
    withDoc((doc) => {
      doc.setPageText(PageSlot.FooterCenter, 'Old {page}');
      doc.setPageBandStyle(Band.Footer, Font.Courier, 10);
      doc.setPageNumbering(3, false);
      assert.throws(() => doc.setPageText(99, 'x'), argError);
      assert.throws(() => doc.setPageText(-1, 'x'), argError);
      assert.throws(() => doc.setPageText(PageSlot.FooterCenter, '{bad}'), argError);
      assert.throws(() => doc.setPageText(PageSlot.FooterCenter, 'a { b'), argError);
      assert.throws(() => doc.setPageText(PageSlot.FooterCenter, 'tab\u0001ctl'), argError);
      assert.throws(() => doc.setPageText(PageSlot.FooterCenter, 'x'.repeat(1025)), argError);
      assert.throws(() => doc.setPageBandStyle(7, Font.Courier, 10), argError);
      assert.throws(() => doc.setPageBandStyle(Band.Footer, 99, 10), argError);
      assert.throws(() => doc.setPageBandStyle(Band.Footer, Font.Courier, 0), argError);
      assert.throws(() => doc.setPageBandStyle(Band.Footer, Font.Courier, 0.9), argError);
      assert.throws(() => doc.setPageBandStyle(Band.Footer, Font.Courier, 20.5), argError);
      assert.throws(() => doc.setPageBandStyle(Band.Footer, Font.Courier, Number.NaN), argError);
      assert.throws(() => doc.setPageNumbering(1000001, false), argError);
      doc.setPageNumbering(1000000, false);
      doc.setPageNumbering(3, false);
      const t = qdf(checked('page_rejected.pdf', doc.render()));
      assert.ok(t.includes('(Old 3) Tj'));
      assert.ok(t.includes('(Old 5) Tj'));
      assert.ok(t.includes('/BaseFont /Courier'));
    });
  });

  it('fails render with code -4 when the slots of a band overlap', () => {
    withDoc((doc) => {
      doc.setPageText(PageSlot.HeaderLeft, 'x'.repeat(400));
      doc.setPageText(PageSlot.HeaderCenter, 'y'.repeat(400));
      assert.throws(() => doc.render(), coreError);
    });
  });

  it('checks argument types before calling native', () => {
    withDoc((doc) => {
      for (const bad of [1.5, Number.NaN, '1', 2 ** 31, 1n]) {
        assert.throws(() => doc.setPageText(bad, 'x'), RangeError, String(bad));
        assert.throws(() => doc.setPageBandStyle(bad, Font.Helvetica, 9), RangeError, String(bad));
      }
      assert.throws(() => doc.setPageText(PageSlot.HeaderLeft, 5), TypeError);
      assert.throws(() => doc.setPageText(PageSlot.HeaderLeft, 'a\0b'), TypeError);
      for (const bad of [-1, 1.5, Number.NaN, 2 ** 32, '1']) {
        assert.throws(() => doc.setPageNumbering(bad, false), RangeError, String(bad));
      }
      for (const bad of [0, 1, 'true', null, undefined]) {
        assert.throws(() => doc.setPageNumbering(1, bad), TypeError, String(bad));
      }
      checked('page_types.pdf', doc.render());
    });
  });

  it('behaves like any other call after the document is disposed', () => {
    const doc = new PdfDocument();
    doc.dispose();
    assert.throws(() => doc.setPageText(PageSlot.HeaderLeft, 'x'), /disposed/);
    assert.throws(() => doc.setPageBandStyle(Band.Header, Font.Helvetica, 9), /disposed/);
    assert.throws(() => doc.setPageNumbering(1, false), /disposed/);
  });
});

describe('page size and margins', () => {
  const argError = (e) => e instanceof PdfError && e.code === -3 && /bad dimension/.test(e.message);

  it('sets the media box and the text origin from the page and margins', () => {
    const doc = new PdfDocument();
    try {
      assert.strictEqual(doc.setPage(612, 792, 36, 50, 50, 72), doc);
      doc.addText('body', Font.Helvetica, 12);
      const path = checked('page_setup.pdf', doc.render());
      assert.ok(readFileSync(path, 'latin1').includes('/MediaBox [0 0 612 792]'));
      const t = qdf(path);
      assert.ok(t.includes('72.00 744.00 Td'));
    } finally {
      doc.dispose();
    }
  });

  it('places content by each of the four margins', () => {
    const doc = new PdfDocument();
    try {
      doc.setPage(612, 792, 36, 40, 60, 72).addRawImage(1, 1, 1, Buffer.from([0]), 10000);
      const t = qdf(checked('page_setup_margins.pdf', doc.render()));
      assert.ok(t.includes('500.00 0 0 500.00 72.00 256.00 cm'));
    } finally {
      doc.dispose();
    }
  });

  it('rejects bad values with code -3 and keeps the previous page', () => {
    const doc = new PdfDocument();
    try {
      doc.setPage(612, 792, 36, 50, 50, 72).addText('body', Font.Helvetica, 12);
      const before = doc.render();
      const bad = [
        [71, 792, 36, 50, 50, 72],
        [612, 14401, 36, 50, 50, 72],
        [Number.NaN, 792, 36, 50, 50, 72],
        [612, 792, -1, 50, 50, 72],
        [612, 792, 36, Number.POSITIVE_INFINITY, 50, 72],
        [612, 792, 400, 50, 400, 72],
        [612, 792, 36, 300, 50, 300],
      ];
      for (const args of bad) assert.throws(() => doc.setPage(...args), argError, args.join(','));
      assert.deepEqual(doc.render(), before);
    } finally {
      doc.dispose();
    }
  });

  it('renders the default page identically to a document that never sets one', () => {
    const plain = render((d) => d.addText('body', Font.Helvetica, 12));
    const explicit = render((d) => d.setPage(595, 842, 50, 50, 50, 50).addText('body', Font.Helvetica, 12));
    assert.deepEqual(explicit, plain);
  });

  it('behaves like any other call after the document is disposed', () => {
    const doc = new PdfDocument();
    doc.dispose();
    assert.throws(() => doc.setPage(612, 792, 36, 50, 50, 72), /disposed/);
  });
});

describe('links and bookmarks', () => {
  const argError = (e) => e instanceof PdfError && e.code === -3;
  const coreError = (e) => e instanceof PdfError && e.code === -4;
  const withDoc = (fn) => {
    const doc = new PdfDocument();
    try {
      fn(doc);
    } finally {
      doc.dispose();
    }
  };

  it('renders URI links, anchors, anchor links and bookmarks', () => {
    withDoc((doc) => {
      assert.strictEqual(doc.addBookmark('Chapter One', 1), doc);
      assert.strictEqual(doc.addText('Visit the site'), doc);
      assert.strictEqual(doc.linkLastToUri('https://example.com/a'), doc);
      assert.strictEqual(doc.addAnchor('target'), doc);
      doc.addBookmark('Section 1.1', 2).addPageBreak().addText('Jump back');
      assert.strictEqual(doc.linkLastToAnchor('target'), doc);
      const t = qdf(checked('links_bookmarks.pdf', doc.render()));
      for (const s of ['/Subtype /Link', 'https://example.com/a', '/Title (Chapter One', '/Title (Section 1.1', '/Outlines']) {
        assert.ok(t.includes(s), s);
      }
    });
  });

  it('rejects bad links and bookmark levels with code -3', () => {
    withDoc((doc) => {
      assert.throws(() => doc.linkLastToUri('https://example.com'), argError); // no block yet
      doc.addText('x');
      assert.throws(() => doc.linkLastToUri('javascript:alert(1)'), argError);
      doc.linkLastToUri('https://example.com');
      assert.throws(() => doc.linkLastToUri('https://example.org'), argError); // second link
      assert.throws(() => doc.linkLastToAnchor('a'), argError);
      assert.throws(() => doc.addBookmark('t', 0), argError);
      assert.throws(() => doc.addBookmark('t', 9), argError);
      checked('links_rejected.pdf', doc.render());
    });
  });

  it('fails render with code -4 for an unknown anchor or a first bookmark of level 2', () => {
    withDoc((doc) => {
      doc.addText('x').linkLastToAnchor('missing');
      assert.throws(() => doc.render(), coreError);
    });
    withDoc((doc) => {
      doc.addBookmark('Deep', 2).addText('x');
      assert.throws(() => doc.render(), coreError);
    });
  });

  it('checks argument types before calling native', () => {
    withDoc((doc) => {
      doc.addText('x');
      for (const bad of [null, undefined, 5]) {
        assert.throws(() => doc.addAnchor(bad), TypeError);
        assert.throws(() => doc.addBookmark(bad, 1), TypeError);
        assert.throws(() => doc.linkLastToUri(bad), TypeError);
        assert.throws(() => doc.linkLastToAnchor(bad), TypeError);
      }
      assert.throws(() => doc.addAnchor('a\0b'), TypeError);
      for (const bad of [1.5, Number.NaN, '1', 2 ** 31, 1n]) {
        assert.throws(() => doc.addBookmark('t', bad), RangeError, String(bad));
      }
      // The failed calls did not link the block: a valid link still works.
      doc.linkLastToUri('https://example.com');
      checked('links_types.pdf', doc.render());
    });
  });

  it('renders byte-identically after only rejected link and bookmark calls', () => {
    withDoc((doc) => {
      doc.addText('plain').addPageBreak().addText('text');
      const before = doc.render();
      assert.throws(() => doc.linkLastToUri('javascript:alert(1)'), argError);
      assert.throws(() => doc.addBookmark('t', 0), argError);
      assert.ok(before.equals(doc.render()));
    });
  });

  it('behaves like any other call after the document is disposed', () => {
    const doc = new PdfDocument();
    doc.dispose();
    assert.throws(() => doc.addAnchor('a'), /disposed/);
    assert.throws(() => doc.addBookmark('t', 1), /disposed/);
    assert.throws(() => doc.linkLastToUri('https://example.com'), /disposed/);
    assert.throws(() => doc.linkLastToAnchor('a'), /disposed/);
  });
});

function checkedBuf(name, pdf) {
  checked(name, pdf);
  return pdf;
}

// PDF/A files go to node/pdfa-output/, which CI validates with veraPDF. They stay out of test-output/: the Arlington
// check run over it has no model for an output intent or a CID font.
const pdfaOutDir = join(dirname(fileURLToPath(import.meta.url)), '..', 'pdfa-output');

describe('PDF/A', () => {
  before(() => {
    rmSync(pdfaOutDir, { recursive: true, force: true });
    mkdirSync(pdfaOutDir, { recursive: true });
  });

  /** A PDF/A-4 document with the fixture font; `build(doc, font)` adds the content. */
  function pdfa(build) {
    const doc = new PdfDocument();
    try {
      doc.setPdfa(PdfaLevel.A4).setMetadata(MetadataField.Language, 'en-GB').setMetadata(MetadataField.Title, 'PDF/A from Node');
      doc.setMetadata(MetadataField.Created, '2026-11-29T14:45:26+08:00');
      const font = doc.addFont(loadFixtureFont());
      build(doc, font);
      return doc.render();
    } finally {
      doc.dispose();
    }
  }

  it('renders a PDF/A-4 file with XMP, an output intent and no built-in fonts', () => {
    const pdf = pdfa((d, font) => {
      d.addText('ABC DEA BCD', font, 14);
      const t = new PdfTable([100, 100], 10);
      t.setHeader('AB', 'CD');
      t.addRow('A', 'B');
      assert.equal(d.addTable(t, font), d);
      t.dispose();
      d.addSvg('<svg viewBox="0 0 10 10"><rect width="5" height="5" fill-opacity="0.5"/></svg>', 50);
      d.setPageText(PageSlot.FooterCenter, 'ABC').setPageBandStyle(Band.Footer, font, 9);
    });
    const text = pdf.toString('latin1');
    assert.match(text, /<pdfaid:part>4<\/pdfaid:part>/);
    assert.match(text, /<pdfaid:rev>2020<\/pdfaid:rev>/);
    assert.match(text, /\/OutputIntents/);
    assert.match(text, /\/Lang \(en-GB\)/);
    assert.doesNotMatch(text, /\/BaseFont \/Helvetica/);
    assert.doesNotMatch(text, /\/CreationDate/);
    const path = join(pdfaOutDir, 'node_pdfa.pdf');
    writeFileSync(path, pdf);
    const r = qpdf('--check', path);
    assert.equal(r.status, 0, `qpdf --check exited ${r.status}:\n${r.output}`);
    assert.ok(pdfa((d, font) => d.addText('ABC DEA BCD', font, 14)).equals(pdfa((d, font) => d.addText('ABC DEA BCD', font, 14))), 'two renders are equal');
  });

  it('refuses a built-in face and names the block', () => {
    assert.throws(
      () => pdfa((d, font) => d.addText('ABC', font, 12).addText('built-in', Font.Courier, 12)),
      (e) => e instanceof PdfError && e.code === -4 && e.message.includes('block 1 (text)'),
    );
    assert.throws(
      () =>
        pdfa((d) => {
          const t = new PdfTable([100], 10);
          t.addRow('A');
          d.addTable(t);
          t.dispose();
        }),
      (e) => e instanceof PdfError && e.code === -4 && e.message.includes('block 0 (table)'),
    );
    // A character the font lacks is refused too: PDF/A forbids .notdef.
    assert.throws(
      () => pdfa((d, font) => d.addText('ABC z', font, 12)),
      (e) => e instanceof PdfError && e.code === -4 && e.message.includes('block 0 (text)') && e.message.includes('U+007A'),
    );
  });

  it('turns PDF/A off again and rejects other levels without changing the level', () => {
    const doc = new PdfDocument();
    try {
      const font = doc.addFont(loadFixtureFont());
      doc.addText('ABC', font, 12);
      assert.equal(doc.setPdfa(PdfaLevel.A4), doc);
      for (const bad of [2, -1, 3, 5]) {
        assert.throws(
          () => doc.setPdfa(bad),
          (e) => e instanceof PdfError && e.code === -3 && /PDF\/A level/.test(e.message),
        );
      }
      assert.match(doc.render().toString('latin1'), /pdfaid/);
      doc.setPdfa(PdfaLevel.Off);
      assert.doesNotMatch(doc.render().toString('latin1'), /pdfaid|OutputIntents/);
      assert.throws(() => doc.setPdfa(1.5), RangeError);
      assert.throws(() => doc.setPdfa('4'), RangeError);
    } finally {
      doc.dispose();
    }
    assert.throws(() => doc.setPdfa(PdfaLevel.A4), /disposed/);
  });

  it('sets a table in an added font and checks the font argument', () => {
    const one = new PdfDocument();
    const two = new PdfDocument();
    try {
      const font = one.addFont(loadFixtureFont());
      const t = new PdfTable([100], 10);
      t.setHeader('AB');
      t.addRow('A');
      assert.throws(() => two.addTable(t, font), TypeError);
      assert.throws(
        () => one.addTable(t, Font.Helvetica),
        (e) => e instanceof PdfError && e.code === -3 && /built-in/.test(e.message),
      );
      assert.throws(() => one.addTable(t, 1.5), RangeError);
      one.addTable(t, font);
      t.dispose();
      const out = checkedTemp('font-table', one.render());
      assert.match(out, /\/Type0/);
    } finally {
      one.dispose();
      two.dispose();
    }
  });
});

describe('PDF/UA', () => {
  const argError = (e) => e instanceof PdfError && e.code === -3;
  const coreError = (e) => e instanceof PdfError && e.code === -4;
  const pixels = Buffer.from([10, 20, 30, 40, 50, 60, 70, 80, 90, 100, 110, 120]);

  /** A PDF/UA-2 document with the fixture font, a title and a language; `build(doc, font)` adds the content. */
  function withUa(build) {
    const doc = new PdfDocument();
    try {
      doc.setPdfUa(PdfUaLevel.Ua2).setMetadata(MetadataField.Language, 'en-GB').setMetadata(MetadataField.Title, 'PDF/UA from Node');
      return build(doc, doc.addFont(loadFixtureFont()));
    } finally {
      doc.dispose();
    }
  }

  it('renders a tagged file that qpdf accepts, with headings, alternative text and artifacts', () => {
    const pdf = withUa((d, font) => {
      assert.equal(d.addText('ABC DEA', font, 18).headingLast(1), d);
      d.addText('BCD ECA', font, 12);
      assert.equal(d.addRawImage(2, 2, 3, pixels, 50).altLast('A grey gradient'), d);
      d.addRawImage(2, 2, 3, pixels, 50);
      assert.equal(d.artifactLast(), d);
      d.addText('ABC', font, 12).artifactLast();
      return d.render();
    });
    const text = checkedTemp('pdfua', pdf);
    assert.match(text, /\/StructTreeRoot/);
    assert.match(text, /\/MarkInfo/);
    assert.match(text, /<pdfuaid:part>2<\/pdfuaid:part>/);
    assert.match(text, /\/Alt \(A grey gradient\)/);
    assert.match(text, /\/Artifact/);
    assert.match(text, /\/Lang \(en-GB\)/);
  });

  it('ignores the roles when PDF/UA is off and can be turned off again', () => {
    withUa((d, font) => {
      d.addText('ABC', font, 12).headingLast(2); // would skip a level under PDF/UA
      d.addRawImage(2, 2, 3, pixels, 50); // no alternative text either
      d.setPdfUa(PdfUaLevel.Off);
      const plain = d.render().toString('latin1');
      assert.doesNotMatch(plain, /\/StructTreeRoot|pdfuaid/);
      d.setPdfUa(PdfUaLevel.Ua2);
      assert.throws(() => d.render(), coreError);
    });
  });

  it('rejects other levels without changing the level, and bad level types before native', () => {
    withUa((d, font) => {
      d.addText('ABC', font, 12);
      for (const bad of [1, -1, 3, 4]) {
        assert.throws(() => d.setPdfUa(bad), (e) => argError(e) && /PDF\/UA level/.test(e.message), String(bad));
      }
      for (const bad of [1.5, Number.NaN, '2', 2 ** 31, 1n, null, undefined]) {
        assert.throws(() => d.setPdfUa(bad), RangeError, String(bad));
      }
      assert.match(d.render().toString('latin1'), /pdfuaid/); // the level survived
    });
  });

  it('rejects roles with no block, the wrong block kind, a bad level or a second role', () => {
    const doc = new PdfDocument();
    try {
      assert.throws(() => doc.headingLast(1), (e) => argError(e) && /there is no block/.test(e.message));
      assert.throws(() => doc.altLast('a'), argError);
      assert.throws(() => doc.artifactLast(), argError);

      doc.addText('x');
      for (const bad of [-1, 0, 7, 256]) {
        assert.throws(() => doc.headingLast(bad), (e) => argError(e) && /1 to 6/.test(e.message), String(bad));
      }
      assert.throws(() => doc.altLast('text takes no alt'), argError);
      assert.strictEqual(doc.headingLast(1), doc);
      assert.throws(() => doc.headingLast(2), (e) => argError(e) && /already has a role/.test(e.message));
      assert.throws(() => doc.artifactLast(), argError);

      doc.addRawImage(2, 2, 3, pixels, 50);
      assert.throws(() => doc.headingLast(1), argError);
      for (const bad of ['', '   ', 'bell\u0007', 'a'.repeat(1025)]) {
        assert.throws(() => doc.altLast(bad), (e) => argError(e) && /alternative text/.test(e.message), JSON.stringify(bad.slice(0, 8)));
      }
      doc.altLast('A grey gradient');
      assert.throws(() => doc.altLast('again'), (e) => argError(e) && /already has a role/.test(e.message));
      assert.throws(() => doc.artifactLast(), argError);

      doc.addPageBreak();
      assert.throws(() => doc.artifactLast(), argError);
      assert.throws(() => doc.altLast('a'), argError);
    } finally {
      doc.dispose();
    }
  });

  it('checks argument types before calling native, leaving the last block untouched', () => {
    const doc = new PdfDocument();
    try {
      doc.addText('x');
      for (const bad of [1.5, Number.NaN, '1', 2 ** 31, 1n, null, undefined]) {
        assert.throws(() => doc.headingLast(bad), RangeError, String(bad));
      }
      doc.addRawImage(2, 2, 3, pixels, 50);
      for (const bad of [null, undefined, 5]) assert.throws(() => doc.altLast(bad), TypeError, String(bad));
      assert.throws(() => doc.altLast('a\0b'), TypeError);
      doc.altLast('still free'); // the failed calls gave the block no role
    } finally {
      doc.dispose();
    }
  });

  it('refuses a document that cannot conform and names the block', () => {
    const render = (build) => withUa((d, font) => (build(d, font), d.render()));
    assert.throws(
      () => render((d, font) => d.addText('ABC', font, 12).addText('built-in', Font.Courier, 12)),
      (e) => coreError(e) && e.message.includes('block 1 (text)'),
    );
    assert.throws(
      () => render((d) => d.addRawImage(2, 2, 3, pixels, 50)),
      (e) => coreError(e) && e.message.includes('block 0 (image)') && /alternative text/.test(e.message),
    );
    assert.throws(
      () => render((d, font) => d.addText('ABC', font, 12).headingLast(2)),
      (e) => coreError(e) && e.message.includes('block 0 (text)') && e.message.includes('H2'),
    );
    const doc = new PdfDocument();
    try {
      doc.setPdfUa(PdfUaLevel.Ua2).addText('ABC', doc.addFont(loadFixtureFont()));
      assert.throws(() => doc.render(), (e) => coreError(e) && /no title/.test(e.message));
    } finally {
      doc.dispose();
    }
  });

  it('behaves like any other call after the document is disposed', () => {
    const doc = new PdfDocument();
    doc.dispose();
    assert.throws(() => doc.setPdfUa(PdfUaLevel.Ua2), /disposed/);
    assert.throws(() => doc.headingLast(1), /disposed/);
    assert.throws(() => doc.altLast('a'), /disposed/);
    assert.throws(() => doc.artifactLast(), /disposed/);
  });
});

describe('encryption', () => {
  const argError = (e) => e instanceof PdfError && e.code === -3;
  const coreError = (e) => e instanceof PdfError && e.code === -4;
  const TEXT = 'Confidential quarterly figures';

  /** A one-page document of `TEXT` that `setup` then configures; returns the rendered bytes. */
  const secured = (setup) =>
    render((d) => {
      d.addText(TEXT, Font.Helvetica, 14);
      setup(d);
    });

  // Encrypted files stay out of test-output/: the Arlington check that runs over it cannot read them. They go to a
  // temp dir with a .pdf name (qpdf under AppArmor refuses other extensions) that is removed afterwards.
  function withFile(pdf, f) {
    const dir = mkdtempSync(join(tmpdir(), 'pdfgen-enc-'));
    try {
      const path = join(dir, 'file.pdf');
      writeFileSync(path, pdf);
      return f(path, dir);
    } finally {
      rmSync(dir, { recursive: true, force: true });
    }
  }
  const pwArgs = (password) => (password === undefined ? [] : [`--password=${password}`]);
  /** `qpdf --check` with `password` (none when undefined, which qpdf takes as the empty password). */
  const check = (pdf, password) => withFile(pdf, (path) => qpdf('--check', ...pwArgs(password), path));
  const show = (pdf, password) => withFile(pdf, (path) => qpdf('--show-encryption', ...pwArgs(password), path));
  const opens = (pdf, password) => {
    const r = check(pdf, password);
    assert.equal(r.status, 0, `the password ${JSON.stringify(password)} does not open the file:\n${r.output}`);
  };
  const refused = (pdf, password) => {
    const r = check(pdf, password);
    assert.equal(r.status, 2, `the password ${JSON.stringify(password)} opened the file:\n${r.output}`);
    assert.match(r.output, /invalid password/);
  };
  /** What `qpdf --show-encryption` says is allowed, by its own names. */
  const rights = (output) =>
    Object.fromEntries([...output.matchAll(/^(.+): (allowed|not allowed)$/gm)].map(([, k, v]) => [k, v === 'allowed']));
  // `extract for accessibility` is always allowed: PDF 2.0 deprecates that bit and requires writers to set it.
  const BASE_RIGHTS = {
    'extract for accessibility': true,
    'extract for any purpose': false,
    'print low resolution': false,
    'print high resolution': false,
    'modify document assembly': false,
    'modify forms': false,
    'modify annotations': false,
    'modify other': false,
    'modify anything': false,
  };
  const only = (...allowed) => ({ ...BASE_RIGHTS, ...Object.fromEntries(allowed.map((k) => [k, true])) });
  /** The QDF of `pdf` decrypted with `password` (read as it is when undefined), without the `/ID` and `/Encrypt` lines, which differ by design. */
  const qdfOf = (pdf, password) =>
    withFile(pdf, (path, dir) => {
      const out = join(dir, 'file.qdf');
      const decrypt = password === undefined ? [] : ['--decrypt', `--password=${password}`];
      const r = qpdf('--qdf', '--object-streams=disable', ...decrypt, path, out);
      assert.equal(r.status, 0, r.output);
      return readFileSync(out, 'latin1')
        .split('\n')
        .filter((line) => !/^\s*\/(ID|Encrypt) /.test(line))
        .join('\n');
    });

  /** How many times the library's set_encryption is called while `f` runs. */
  function nativeCalls(f) {
    const real = n.pdfgen_doc_set_encryption;
    let calls = 0;
    n.pdfgen_doc_set_encryption = (...args) => {
      calls++;
      return real(...args);
    };
    try {
      f();
    } finally {
      n.pdfgen_doc_set_encryption = real;
    }
    return calls;
  }

  it('opens with the user password as AES-256 revision 6, and the owner password is the owner', () => {
    const pdf = secured((d) => assert.equal(d.setEncryption('user pw', 'owner pw'), d));
    assert.equal(pdf.subarray(0, 8).toString('latin1'), '%PDF-2.0');
    const asUser = show(pdf, 'user pw');
    assert.equal(asUser.status, 0, asUser.output);
    assert.match(asUser.output, /^R = 6$/m);
    assert.match(asUser.output, /^Supplied password is user password$/m);
    for (const what of ['stream', 'string', 'file']) assert.match(asUser.output, new RegExp(`^${what} encryption method: AESv3$`, 'm'));
    assert.match(show(pdf, 'owner pw').output, /^Supplied password is owner password$/m);
    opens(pdf, 'user pw');
    opens(pdf, 'owner pw');
    // Nothing else opens it: no password, a prefix, another case, a trailing space, the other password's neighbour.
    for (const bad of [undefined, '', 'user', 'USER PW', 'user pw ', 'owner', 'owner pw!']) refused(pdf, bad);
    // The text is not in the clear: the title is in the XMP stream, which an unencrypted file holds as it is.
    const titled = secured((d) => d.setMetadata(MetadataField.Title, 'Quarterly figures').setEncryption('u', 'o'));
    assert.ok(!titled.includes('Quarterly figures'));
    assert.ok(render((d) => d.setMetadata(MetadataField.Title, 'Quarterly figures')).includes('Quarterly figures'));
  });

  it('allows every permission by default, and an absent password is the empty one', () => {
    for (const args of [['u', 'o'], ['u', 'o', undefined], ['u', 'o', Permission.All]]) {
      const pdf = secured((d) => d.setEncryption(...args));
      const r = show(pdf, 'u');
      assert.match(r.output, /^P = -4$/m);
      assert.deepEqual(rights(r.output), only(...Object.keys(BASE_RIGHTS)));
    }
    // No owner password is the user password; no user password lets anyone open the file.
    for (const owner of [null, undefined, '']) {
      const pdf = secured((d) => d.setEncryption('u', owner));
      opens(pdf, 'u');
      refused(pdf, undefined);
    }
    for (const user of [null, undefined, '']) {
      const pdf = secured((d) => d.setEncryption(user, 'o', Permission.Print));
      opens(pdf, undefined);
      opens(pdf, 'o');
      assert.deepEqual(rights(check(pdf).output), only('print low resolution'));
    }
    opens(secured((d) => d.setEncryption('u')), 'u');
    // With nothing restricted the owner may be the user password: whoever opens the file has every right anyway.
    const same = secured((d) => d.setEncryption('same', 'same'));
    opens(same, 'same');
    assert.deepEqual(rights(show(same, 'same').output), only(...Object.keys(BASE_RIGHTS)));
  });

  it('writes the permissions it is given: a subset shows as allowed and the rest as not allowed', () => {
    const pdf = secured((d) => d.setEncryption('u', 'o', Permission.Print | Permission.Copy));
    assert.deepEqual(rights(show(pdf, 'u').output), only('print low resolution', 'extract for any purpose'));
    // Each flag controls its own right and no other.
    const lines = [
      [Permission.Print, ['print low resolution']],
      [Permission.Print | Permission.PrintHq, ['print low resolution', 'print high resolution']],
      [Permission.Modify, ['modify other']],
      [Permission.Copy, ['extract for any purpose']],
      [Permission.Annotate, ['modify annotations']],
      [Permission.FillForms, ['modify forms']],
      [Permission.Assemble, ['modify document assembly']],
      [
        Permission.Modify | Permission.Annotate | Permission.FillForms | Permission.Assemble,
        ['modify other', 'modify annotations', 'modify forms', 'modify document assembly', 'modify anything'],
      ],
      [0, []],
    ];
    for (const [flags, allowed] of lines) {
      const out = show(secured((d) => d.setEncryption('u', 'o', flags)), 'u').output;
      assert.deepEqual(rights(out), only(...allowed), `permissions ${flags}`);
    }
  });

  it('ignores the accessibility flag: it is always granted', () => {
    const p = (flags) => show(secured((d) => d.setEncryption('u', 'o', flags)), 'u').output.match(/^P = (-?\d+)$/m)[1];
    for (const flags of [0, Permission.Print, Permission.Print | Permission.Copy, Permission.All & ~Permission.Accessibility]) {
      assert.equal(p(flags | Permission.Accessibility), p(flags), `permissions ${flags}`);
    }
    // Every other flag set is unrestricted, so no owner password is needed, and the flag decides nothing.
    opens(secured((d) => d.setEncryption('u', null, Permission.All & ~Permission.Accessibility)), 'u');
  });

  it('refuses a configuration the library refuses, as a PdfError', () => {
    const d = new PdfDocument();
    try {
      const refuses = (args, reason) =>
        assert.throws(() => d.setEncryption(...args), (e) => coreError(e) && reason.test(e.message), JSON.stringify(args));
      // No password at all, and an empty user password with nothing restricted: nothing is protected.
      for (const args of [['', ''], [null, undefined], [], [null, 'owner'], ['', 'owner'], [undefined, 'owner', Permission.All & ~Permission.Accessibility]]) {
        refuses(args, /password/);
      }
      // Restricted permissions need an owner password of their own: empty, null or the user password is none.
      for (const args of [['u', '', Permission.Print], ['u', null, 0], ['u', undefined, Permission.All & ~Permission.Copy], ['same', 'same', Permission.Print], ['same', 'same', 0]]) {
        refuses(args, /owner password/);
      }
      // A control character (the wrapper stops only the NUL): C0, DEL and C1, in either password.
      for (const bad of ['a\tb', 'a\nb', 'a\x7fb', 'a\u0085b', '\u009f']) {
        refuses([bad, 'owner'], /control/);
        refuses(['user', bad], /control/);
      }
      for (const bad of [256, -1, 0x7fffffff]) {
        assert.throws(() => d.setEncryption('u', 'o', bad), (e) => argError(e) && /0 to 255/.test(e.message), String(bad));
      }
      assert.throws(() => d.setEncryption('a'.repeat(128), 'o'), (e) => argError(e) && /user password is 128 bytes/.test(e.message));
      assert.throws(() => d.setEncryption('u', 'b'.repeat(128)), (e) => argError(e) && /owner password is 128 bytes/.test(e.message));
      // The limit is in bytes of UTF-8, not in characters: 64 two-byte characters are 128 bytes.
      assert.throws(() => d.setEncryption('\u00e9'.repeat(64), 'o'), (e) => argError(e) && /128 bytes/.test(e.message));
      assert.ok(!d.render().includes('/Encrypt'), 'a refused call left the document encrypted');
    } finally {
      d.dispose();
    }
  });

  it('accepts passwords of 127 bytes', () => {
    for (const password of ['a'.repeat(127), '\u00e9'.repeat(63) + 'a']) {
      const pdf = secured((d) => d.setEncryption(password, 'owner'));
      opens(pdf, password);
      refused(pdf, password.slice(0, -1));
      assert.equal(Buffer.byteLength(password), 127);
    }
  });

  it('checks the types before calling native, and a NUL cannot cut a password short', () => {
    const d = new PdfDocument();
    try {
      d.addText(TEXT);
      const calls = nativeCalls(() => {
        // `ab\0cd` read as a C string is `ab`: a weaker password than the one given.
        for (const args of [['ab\0cd', 'owner'], ['user', 'ab\0cd'], ['\0', 'owner'], ['user', '\0']]) {
          assert.throws(() => d.setEncryption(...args), (e) => e instanceof TypeError && /NUL/.test(e.message), JSON.stringify(args));
        }
        // A lone surrogate has no UTF-8 form: it would become U+FFFD, and `\ud800` and `\ud801` the same password.
        for (const args of [['\ud800', 'owner'], ['user', 'x\udc00y'], ['ab\ud83d', 'owner']]) {
          assert.throws(() => d.setEncryption(...args), (e) => e instanceof TypeError && /lone surrogate/.test(e.message), JSON.stringify(args));
        }
        for (const bad of [1, true, {}, ['a'], 1n]) {
          assert.throws(() => d.setEncryption(bad, 'owner'), TypeError, String(bad));
          assert.throws(() => d.setEncryption('user', bad), TypeError, String(bad));
        }
        for (const bad of [1.5, Number.NaN, '255', 2 ** 31, 1n, null, Infinity]) {
          assert.throws(() => d.setEncryption('user', 'owner', bad), RangeError, String(bad));
        }
      });
      assert.equal(calls, 0, 'the library was called with a rejected argument');
      assert.ok(!d.render().includes('/Encrypt'), 'a rejected call encrypted the document');
      // A surrogate pair is a character, and is no lone surrogate.
      const pdf = secured((x) => x.setEncryption('pw\ud83d\ude00', 'owner'));
      opens(pdf, 'pw\ud83d\ude00');
      refused(pdf, 'pw');
    } finally {
      d.dispose();
    }
  });

  it('keeps the earlier setting when a later call is refused', () => {
    const d = new PdfDocument();
    try {
      d.addText(TEXT).setEncryption('first', 'owner', Permission.Print | Permission.Copy);
      const later = [
        () => d.setEncryption('', ''),
        () => d.setEncryption(null, 'owner2'),
        () => d.setEncryption('second', '', Permission.All & ~Permission.Print),
        () => d.setEncryption('second', 'second', Permission.Print),
        () => d.setEncryption('sec\tond', 'owner2'),
        () => d.setEncryption('second', 'owner2', 256),
        () => d.setEncryption('a'.repeat(128), 'owner2'),
        () => d.setEncryption('sec\0ond', 'owner2'),
        () => d.setEncryption('\ud800', 'owner2'),
        () => d.setEncryption('second', 'owner2', 1.5),
      ];
      for (const call of later) assert.throws(call);
      const pdf = d.render();
      opens(pdf, 'first');
      opens(pdf, 'owner');
      refused(pdf, 'second');
      refused(pdf, 'owner2');
      assert.deepEqual(rights(show(pdf, 'first').output), only('print low resolution', 'extract for any purpose'));
    } finally {
      d.dispose();
    }
  });

  it('makes render fail for a PDF/A document, and succeed again once encryption is cleared', () => {
    const d = new PdfDocument();
    try {
      d.setPdfa(PdfaLevel.A4).setMetadata(MetadataField.Language, 'en-GB').setMetadata(MetadataField.Title, 'PDF/A, encrypted');
      d.addText('ABC', d.addFont(loadFixtureFont()), 12);
      d.setEncryption('u', 'o'); // accepted: the conflict shows at render
      assert.throws(() => d.render(), (e) => coreError(e) && /PDF\/A/.test(e.message) && /encrypt/.test(e.message));
      assert.equal(d.clearEncryption(), d);
      assert.match(d.render().toString('latin1'), /pdfaid/);
    } finally {
      d.dispose();
    }
  });

  it('encrypts a PDF/UA document, whatever the permissions', () => {
    const d = new PdfDocument();
    try {
      d.setPdfUa(PdfUaLevel.Ua2).setMetadata(MetadataField.Language, 'en-GB').setMetadata(MetadataField.Title, 'PDF/UA, encrypted');
      d.addText('ABC DEA', d.addFont(loadFixtureFont()), 12);
      d.setEncryption('u', 'o', Permission.Print | Permission.Copy);
      const pdf = d.render();
      opens(pdf, 'u');
      assert.deepEqual(rights(show(pdf, 'u').output), only('print low resolution', 'extract for any purpose'));
      const text = qdfOf(pdf, 'u');
      assert.match(text, /<pdfuaid:part>2<\/pdfuaid:part>/);
      assert.match(text, /\/StructTreeRoot/);
      d.setEncryption('u', 'o'); // all permissions
      opens(d.render(), 'o');
    } finally {
      d.dispose();
    }
  });

  it('switches encryption off again, to the bytes of a document that never set it', () => {
    const never = secured(() => {});
    const off = secured((d) => {
      d.setEncryption('u', 'o', Permission.Print);
      assert.equal(d.clearEncryption(), d);
    });
    assert.deepEqual(off, never);
    const r = show(off);
    assert.equal(r.status, 0, r.output);
    assert.match(r.output, /File is not encrypted/);
    assert.ok(!off.includes('/Encrypt'));
    opens(off);
    // Switching off when it was never on does nothing, and it can be switched on again.
    assert.deepEqual(secured((d) => d.clearEncryption()), never);
    const again = secured((d) => d.setEncryption('u', 'o').clearEncryption().setEncryption('second', 'o'));
    opens(again, 'second');
    refused(again, 'u');
  });

  it('takes a non-ASCII password as UTF-8', () => {
    const pdf = secured((d) => d.setEncryption('caf\u00e9', '\u00f6wner \u4e2d\u6587'));
    opens(pdf, 'caf\u00e9');
    opens(pdf, '\u00f6wner \u4e2d\u6587');
    refused(pdf, 'cafe');
    refused(pdf, 'caf\u00e9 ');
  });

  it('decrypts to the plain file: every string and stream is the document it was', () => {
    const build = (d) => {
      d.setMetadata(MetadataField.Title, 'Quarterly figures').setMetadata(MetadataField.Author, '\u00dcn\u00ef Author');
      d.setPageText(PageSlot.FooterCenter, 'Page {page} of {pages}');
      d.addText(TEXT, Font.Helvetica, 14).linkLastToUri('https://example.com/q').addBookmark('Figures (final)', 1);
      const t = new PdfTable([120, 80], 10);
      t.setHeader('Item', 'Qty').addRow('Widget', '4');
      d.addTable(t);
      t.dispose();
      d.addPageBreak().addText('Second page, with (parentheses) and a backslash \\ in it', Font.Courier, 10);
    };
    const plain = render(build);
    const want = qdfOf(plain);
    assert.ok(want.includes(`(${TEXT}) Tj`) && want.includes('>Quarterly figures<'), 'the plain file lacks its text');
    const encrypted = render((d) => {
      build(d);
      d.setEncryption('user pw', 'owner pw', Permission.Print | Permission.Accessibility);
    });
    assert.ok(!encrypted.includes('Quarterly figures'), 'a string was left in the clear');
    assert.ok(qdfOf(encrypted, 'user pw') === want, 'decrypted with the user password it differs from the plain file');
    assert.ok(qdfOf(encrypted, 'owner pw') === want, 'decrypted with the owner password it differs from the plain file');
  });

  it('behaves like any other call after the document is disposed', () => {
    const doc = new PdfDocument();
    doc.dispose();
    assert.throws(() => doc.setEncryption('u', 'o'), /disposed/);
    assert.throws(() => doc.clearEncryption(), /disposed/);
  });
});

describe('annotations and forms', () => {
  const argError = (e) => e instanceof PdfError && e.code === -3;
  const coreError = (e) => e instanceof PdfError && e.code === -4;
  const pixels = Buffer.from([10, 20, 30, 40, 50, 60, 70, 80, 90, 100, 110, 120]);
  const withDoc = (f) => {
    const doc = new PdfDocument();
    try {
      return f(doc);
    } finally {
      doc.dispose();
    }
  };

  it('renders annotated blocks and a form that qpdf accepts', () => {
    withDoc((doc) => {
      doc.addText('A marked paragraph.', Font.Helvetica, 12).linkLastToUri('https://example.com/a');
      for (const kind of [AnnotKind.Highlight, AnnotKind.Underline, AnnotKind.StrikeOut, AnnotKind.Note]) {
        assert.equal(doc.annotateLast(kind, 'comment'), doc);
      }
      doc.addRawImage(2, 2, 3, pixels, 40).annotateLast(AnnotKind.Note, 'an image note');
      doc.addTextField('full_name', { value: 'Ann', width: 200, height: 20, required: true, tooltip: 'Your name' });
      doc.addTextField('notes', { value: 'a\nb', width: 300, height: 60, multiline: true, readOnly: true });
      assert.equal(doc.addCheckbox('agree', { checked: true, size: 14 }), doc);
      doc.addRadio('size', 'small').addRadio('size', 'large', { selected: true });
      doc.addDropdown('colour', ['red', 'green', 'blue'], { selected: 1, width: 150 });
      const text = qdf(checked('annotations_form.pdf', doc.render()));
      for (const needle of ['/Subtype /Highlight', '/Subtype /Underline', '/Subtype /StrikeOut', '/Subtype /Text', '/AcroForm']) {
        assert.ok(text.includes(needle), needle);
      }
      for (const name of ['full_name', 'notes', 'agree', 'size', 'colour']) assert.ok(text.includes(`/T (${name})`), name);
      assert.ok(text.includes('/TU (Your name)'));
      assert.equal(text.split('/Subtype /Widget').length - 1, 6);
      assert.ok(text.includes('/V /large'));
    });
  });

  it('adds list boxes, push buttons and signature fields', () => {
    withDoc((doc) => {
      doc.addListBox('lb', ['a', 'b', 'c'], { selected: [0, 2], multiSelect: true, height: 60, tooltip: 'Pick' });
      doc.addListBox('lb_none', ['a', 'b']);
      doc.addPushButton('go', 'Send', ButtonAction.Submit, 'https://example.com/form');
      doc.addPushButton('reset', 'Clear', ButtonAction.Reset, null, { width: 80 });
      doc.addPushButton('plain', 'Nothing', ButtonAction.None);
      doc.addPushButton('link', 'Open', ButtonAction.Uri, 'https://example.com');
      assert.equal(doc.addSignatureField('sig', { width: 180, height: 40, required: true }), doc);
      const text = qdf(checked('new_fields.pdf', doc.render()));
      for (const name of ['lb', 'lb_none', 'go', 'reset', 'plain', 'link', 'sig']) assert.ok(text.includes(`/T (${name})`), name);
      assert.ok(text.includes('/TU (Pick)'));
      assert.equal(text.split('/Subtype /Widget').length - 1, 7);
    });
  });

  it('refuses bad list box, push button and signature field arguments', () => {
    withDoc((doc) => {
      // A missing target is a null argument of the C ABI: code -1, not -3.
      const nullArg = (e) => e instanceof PdfError && e.code === -1;
      assert.throws(() => doc.addPushButton('b', 'x', ButtonAction.Submit), nullArg);
      assert.throws(() => doc.addPushButton('b', 'x', ButtonAction.Uri), nullArg);
      assert.throws(() => doc.addPushButton('b', 'x', ButtonAction.None, 'https://example.com'), argError);
      assert.throws(() => doc.addPushButton('b', 'x', ButtonAction.Reset, 'https://example.com'), argError);
      assert.throws(() => doc.addListBox('l', ['a'], { selected: [-1] }), argError);
      assert.throws(() => doc.addDropdown('d', ['a'], { multiSelect: true }), argError);
      assert.throws(() => doc.addTextField('t', { multiSelect: true }), argError);
      assert.throws(() => doc.addSignatureField('s', { multiSelect: true }), argError);
      assert.throws(() => doc.addSignatureField('s', { multiline: true }), argError);
      assert.throws(() => doc.addListBox('l', ['a'], { selected: 0 }), TypeError);
      assert.throws(() => doc.addListBox('l', ['a'], { selected: [0.5] }), RangeError);
      assert.throws(() => doc.addListBox('l', ['a'], { multiSelect: 1 }), TypeError);
      assert.throws(() => doc.addPushButton('b', 5, ButtonAction.None), TypeError);
      assert.throws(() => doc.addPushButton('b', 'x', ButtonAction.None, 5), TypeError);
      assert.ok(!doc.render().includes('/AcroForm'));
    });
  });

  it('a refused call leaves the document as it was', () => {
    withDoc((doc) => {
      doc.addText('x', Font.Helvetica, 12);
      const before = doc.render();
      assert.throws(() => doc.annotateLast(AnnotKind.Highlight, ''), argError);
      assert.throws(() => doc.addTextField('t', { width: 0 }), argError);
      assert.deepEqual(doc.render(), before);
      assert.ok(!before.includes('/AcroForm'));
    });
  });

  it('refuses annotations with the arg code and says why', () => {
    withDoc((doc) => {
      assert.throws(() => doc.annotateLast(AnnotKind.Note, 'n'), (e) => argError(e) && /bad annotation/.test(e.message));
      doc.addRawImage(2, 2, 3, pixels, 40);
      assert.throws(() => doc.annotateLast(AnnotKind.Underline, 'n'), (e) => argError(e) && /bad annotation/.test(e.message));
      doc.annotateLast(AnnotKind.Note, 'n');
      assert.throws(() => doc.annotateLast(AnnotKind.Note, 'again'), (e) => argError(e) && /bad annotation/.test(e.message));
      doc.addText('t', Font.Helvetica, 12);
      for (const [kind, contents] of [[4, 'x'], [-1, 'x'], [AnnotKind.Note, ''], [AnnotKind.Note, 'x'.repeat(4097)]]) {
        assert.throws(() => doc.annotateLast(kind, contents), argError, `${kind} ${contents.length}`);
      }
      for (const bad of [1.5, Number.NaN, '1', 2 ** 31, null, undefined]) assert.throws(() => doc.annotateLast(bad, 'x'), RangeError, String(bad));
      for (const bad of [null, undefined, 5]) assert.throws(() => doc.annotateLast(AnnotKind.Note, bad), TypeError, String(bad));
      assert.throws(() => doc.annotateLast(AnnotKind.Note, 'a\0b'), TypeError);
      doc.annotateLast(AnnotKind.Note, 'still free');
    });
  });

  it('checks sizes, flags and types at once', () => {
    withDoc((doc) => {
      for (const bad of [0, -1, Number.NaN, Infinity]) {
        for (const call of [
          () => doc.addTextField('t', { width: bad }),
          () => doc.addTextField('t', { height: bad }),
          () => doc.addCheckbox('c', { size: bad }),
          () => doc.addRadio('g', 'a', { size: bad }),
          () => doc.addDropdown('d', ['a'], { width: bad }),
        ]) {
          assert.throws(call, argError, String(bad));
        }
      }
      for (const sel of [-2, -(2 ** 31)]) assert.throws(() => doc.addDropdown('d', ['a'], { selected: sel }), argError);
      assert.throws(() => doc.addCheckbox('c', { multiline: true }), argError);
      assert.throws(() => doc.addRadio('g', 'a', { multiline: true }), argError);
      assert.throws(() => doc.addDropdown('d', ['a'], { multiline: true }), argError);
      for (const call of [
        () => doc.addTextField(null),
        () => doc.addTextField('t', { value: 5 }),
        () => doc.addTextField('t', { tooltip: 5 }),
        () => doc.addTextField('t', { required: 1 }),
        () => doc.addTextField('t', null),
        () => doc.addCheckbox('c', { checked: 'yes' }),
        () => doc.addRadio('g', null),
        () => doc.addRadio('g', 'a', { selected: 1 }),
        () => doc.addDropdown('d', 'abc'),
        () => doc.addDropdown('d', [1]),
        () => doc.addTextField('a\0b'),
      ]) {
        assert.throws(call, TypeError);
      }
      for (const bad of [0.5, 2 ** 31, '1']) assert.throws(() => doc.addDropdown('d', ['a'], { selected: bad }), RangeError, String(bad));
      assert.ok(!doc.render().includes('/AcroForm'));
    });
  });

  it('render checks the field rules and names the block', () => {
    const fails = (build) =>
      withDoc((doc) => {
        build(doc);
        let caught;
        assert.throws(() => doc.render(), (e) => ((caught = e), coreError(e)));
        return caught.message;
      });
    const msg = fails((d) => d.addTextField('a').addCheckbox('a'));
    assert.match(msg, /bad field/);
    assert.match(msg, /block 1/);
    assert.match(msg, /"a"/);
    assert.match(fails((d) => d.addTextField('a.b')), /a\.b/);
    assert.match(fails((d) => d.addTextField('t', { value: 'a\nb' })), /single-line/);
    assert.match(fails((d) => d.addDropdown('d', ['a'], { selected: 1 })), /out of range/);
    assert.match(fails((d) => d.addDropdown('d', [])), /options/);
    assert.match(fails((d) => d.addTextField('t', { width: 500 })), /495/);
    assert.match(fails((d) => d.addRadio('g', 'a', { selected: true }).addRadio('g', 'b', { selected: true })), /selected/);
    assert.match(fails((d) => d.addRadio('g', 'a').addRadio('g', 'a')), /twice/);
  });

  it('PDF/A refuses a field', () => {
    withDoc((doc) => {
      doc.addCheckbox('c', { tooltip: 'box' }).setPdfa(PdfaLevel.A4);
      assert.throws(() => doc.render(), (e) => coreError(e) && /Helvetica/.test(e.message));
    });
  });

  it('behaves like any other call after the document is disposed', () => {
    const doc = new PdfDocument();
    doc.dispose();
    assert.throws(() => doc.annotateLast(AnnotKind.Note, 'n'), /disposed/);
    assert.throws(() => doc.addTextField('t'), /disposed/);
    assert.throws(() => doc.addCheckbox('c'), /disposed/);
    assert.throws(() => doc.addRadio('g', 'a'), /disposed/);
    assert.throws(() => doc.addDropdown('d', ['a']), /disposed/);
  });
});

describe('save', () => {
  it('writes the bytes render returns, to a path or a file URL, and returns nothing', () => {
    const doc = new PdfDocument();
    try {
      doc.addText('saved');
      const path = join(outDir, 'saved.pdf');
      assert.strictEqual(doc.save(path), undefined);
      assert.deepEqual(readFileSync(path), doc.render());
      checked('saved_check.pdf', readFileSync(path));
      const viaUrl = join(outDir, 'saved_url.pdf');
      doc.save(pathToFileURL(viaUrl));
      assert.deepEqual(readFileSync(viaUrl), doc.render());
    } finally {
      doc.dispose();
    }
  });

  it('keeps an existing file and creates none when the render fails', () => {
    const kept = join(outDir, 'kept.pdf');
    const fresh = join(outDir, 'never_created.pdf');
    rmSync(fresh, { force: true });
    const good = new PdfDocument();
    try {
      good.addText('kept').save(kept);
    } finally {
      good.dispose();
    }
    const before = readFileSync(kept);
    for (const path of [kept, fresh]) {
      const bad = new PdfDocument();
      const table = new PdfTable([50]);
      try {
        table.addRow('a', 'b'); // more cells than columns: fails when the document is laid out
        bad.addTable(table);
        assert.throws(() => bad.save(path), (e) => e instanceof PdfError && e.code === -4);
      } finally {
        bad.dispose();
        table.dispose();
      }
    }
    assert.deepEqual(readFileSync(kept), before);
    assert.equal(existsSync(fresh), false);
  });

  it('refuses a disposed document and a bad path, and reports a write that fails', () => {
    const path = join(outDir, 'never_written.pdf');
    rmSync(path, { force: true });
    const gone = new PdfDocument();
    gone.dispose();
    assert.throws(() => gone.save(path), /disposed/);
    assert.equal(existsSync(path), false);
    const doc = new PdfDocument();
    try {
      for (const bad of [undefined, null, 5, {}, 'a\0b']) assert.throws(() => doc.save(bad), TypeError, String(bad));
      assert.throws(() => doc.save(join(outDir, 'no-such-directory', 'x.pdf')), { code: 'ENOENT' });
    } finally {
      doc.dispose();
    }
  });
});

describe('reading back', () => {
  const argError = (e) => e instanceof PdfError && e.code === -3;
  const coreError = (e) => e instanceof PdfError && e.code === -4;
  const withDoc = (fn) => {
    const doc = new PdfDocument();
    try {
      return fn(doc);
    } finally {
      doc.dispose();
    }
  };
  // The library measures in 32-bit floats: 27.336 comes back as 27.33600044...
  const near = (got, want) => assert.ok(Math.abs(got - want) <= 0.001, `got ${got}, want ${want}`);

  it('gives the defaults of a new document', () => {
    withDoc((doc) => {
      assert.deepEqual(doc.getPage(), {
        width: 595, height: 842, marginTop: 50, marginRight: 50, marginBottom: 50, marginLeft: 50,
      });
      for (const [name, field] of Object.entries(MetadataField)) assert.strictEqual(doc.getMetadata(field), null, name);
      assert.strictEqual(doc.getCreated(), null);
      assert.strictEqual(doc.getModified(), null);
      for (const [name, slot] of Object.entries(PageSlot)) assert.strictEqual(doc.getPageText(slot), null, name);
      for (const band of Object.values(Band)) assert.deepEqual(doc.getPageBandStyle(band), { font: Font.Helvetica, size: 9 });
      assert.deepEqual(doc.getPageNumbering(), { firstPageNumber: 1, skipFirstPage: false });
      assert.strictEqual(doc.getPdfa(), PdfaLevel.Off);
      assert.strictEqual(doc.getPdfUa(), PdfUaLevel.Off);
      assert.deepEqual(doc.getEncryption(), { enabled: false, permissions: 0 });
    });
  });

  it('reads back each text field as stored, and null once it is unset or cleared', () => {
    withDoc((doc) => {
      const values = {
        Title: '\u{1F600} \u0422\u0435\u0441\u0442 \u65e5\u672c\u8a9e\nsecond line',
        Author: 'An Author',
        Subject: 'A Subject',
        Keywords: 'one, two',
        Creator: 'A Creator',
        Producer: 'A Producer',
        Language: 'en-GB',
      };
      for (const [name, value] of Object.entries(values)) doc.setMetadata(MetadataField[name], value);
      for (const [name, value] of Object.entries(values)) assert.strictEqual(doc.getMetadata(MetadataField[name]), value, name);
      assert.strictEqual(doc.getMetadata(MetadataField.Created), null);
      assert.throws(() => doc.setMetadata(MetadataField.Title, 'bad\u0001title'), argError);
      assert.strictEqual(doc.getMetadata(MetadataField.Title), values.Title, 'a rejected value keeps the old one');
      for (const clear of [null, undefined, '']) {
        doc.setMetadata(MetadataField.Title, 'x');
        doc.setMetadata(MetadataField.Title, clear);
        assert.strictEqual(doc.getMetadata(MetadataField.Title), null);
      }
      assert.strictEqual(doc.getMetadata(MetadataField.Author), 'An Author');
    });
  });

  it('reads a large text again and again', () => {
    withDoc((doc) => {
      const title = '\u00e9'.repeat(30000); // 60000 bytes of UTF-8, below the 64 KiB limit
      doc.setMetadata(MetadataField.Title, title);
      for (let i = 0; i < 100; i++) assert.ok(doc.getMetadata(MetadataField.Title) === title);
    });
  });

  it('reads a date back with the offset it was set with, and as the right instant', () => {
    withDoc((doc) => {
      doc.setMetadata(MetadataField.Created, '2026-11-29T14:45:26+08:00');
      doc.setMetadata(MetadataField.Modified, '2026-11-29T14:45:26-05:30');
      assert.strictEqual(doc.getMetadata(MetadataField.Created), '2026-11-29T14:45:26+08:00');
      assert.strictEqual(doc.getMetadata(MetadataField.Modified), '2026-11-29T14:45:26-05:30');
      // A Date is an instant: the offset is applied, so 14:45 at +08:00 is 06:45 UTC and 14:45 at -05:30 is 20:15 UTC.
      assert.strictEqual(doc.getCreated().getTime(), Date.UTC(2026, 10, 29, 6, 45, 26));
      assert.strictEqual(doc.getModified().getTime(), Date.UTC(2026, 10, 29, 20, 15, 26));
      // Hours past midnight and past the last day of the year roll over: 9999-12-31T23:59:59-05:00 is in year 10000.
      doc.setMetadata(MetadataField.Created, '9999-12-31T23:59:59-05:00');
      assert.strictEqual(doc.getCreated().getTime(), Date.UTC(9999, 11, 31, 28, 59, 59));
      const first = new Date(0);
      first.setUTCFullYear(1, 0, 1);
      first.setUTCHours(0, 0, 0, 0);
      doc.setMetadata(MetadataField.Created, '0001-01-01T00:00:00Z');
      assert.strictEqual(doc.getCreated().getTime(), first.getTime());
    });
  });

  it('reads a zero offset as Z, accepts what it read, and reads a Date back with its milliseconds cut', () => {
    withDoc((doc) => {
      doc.setMetadata(MetadataField.Created, '2026-11-29T14:45:26+00:00');
      assert.strictEqual(doc.getMetadata(MetadataField.Created), '2026-11-29T14:45:26Z');
      doc.setMetadata(MetadataField.Modified, '2026-11-29T14:45:26+08:00');
      doc.setMetadata(MetadataField.Modified, doc.getMetadata(MetadataField.Modified));
      assert.strictEqual(doc.getMetadata(MetadataField.Modified), '2026-11-29T14:45:26+08:00');
      const when = new Date(Date.UTC(2027, 0, 2, 3, 4, 5, 678));
      doc.setCreated(when);
      assert.strictEqual(doc.getMetadata(MetadataField.Created), '2027-01-02T03:04:05Z');
      assert.strictEqual(doc.getCreated().getTime(), when.getTime() - 678);
      doc.setCreated(null);
      doc.setModified(undefined);
      assert.strictEqual(doc.getCreated(), null);
      assert.strictEqual(doc.getModified(), null);
    });
  });

  it('reads back the text of each header and footer slot, placeholders as written', () => {
    withDoc((doc) => {
      const texts = {
        HeaderLeft: 'Left {page}',
        HeaderCenter: '\u{1F600} {{literal}}',
        HeaderRight: 'of {pages}',
        FooterLeft: 'F1',
        FooterCenter: 'Page {page} of {pages}',
        FooterRight: '\u65e5\u672c\u8a9e',
      };
      for (const [name, text] of Object.entries(texts)) doc.setPageText(PageSlot[name], text);
      for (const [name, text] of Object.entries(texts)) assert.strictEqual(doc.getPageText(PageSlot[name]), text, name);
      assert.throws(() => doc.setPageText(PageSlot.FooterLeft, '{bad}'), argError);
      assert.strictEqual(doc.getPageText(PageSlot.FooterLeft), 'F1', 'a rejected text keeps the old one');
      doc.setPageText(PageSlot.HeaderCenter, '');
      assert.strictEqual(doc.getPageText(PageSlot.HeaderCenter), null);
      assert.strictEqual(doc.getPageText(PageSlot.HeaderLeft), 'Left {page}');
    });
  });

  it('reads back the band style: a built-in face by its value, an added font as the very CustomFont', () => {
    withDoc((doc) => {
      const font = doc.addFont(loadFixtureFont());
      const other = doc.addFont(loadFixtureFont());
      doc.setPageBandStyle(Band.Header, Font.CourierBold, 12.5);
      doc.setPageBandStyle(Band.Footer, font, 7);
      assert.deepEqual(doc.getPageBandStyle(Band.Header), { font: Font.CourierBold, size: 12.5 });
      const footer = doc.getPageBandStyle(Band.Footer);
      assert.strictEqual(footer.font, font);
      assert.strictEqual(footer.size, 7);
      doc.setPageBandStyle(Band.Footer, other, 7);
      assert.strictEqual(doc.getPageBandStyle(Band.Footer).font, other, 'two added fonts are told apart');
      assert.throws(() => doc.setPageBandStyle(Band.Footer, Font.Courier, 99), argError);
      assert.strictEqual(doc.getPageBandStyle(Band.Footer).font, other, 'a rejected style keeps the old one');
    });
  });

  it('reads back the page size and margins, and keeps them after a rejected page', () => {
    withDoc((doc) => {
      doc.setPage(612, 792, 36, 40.5, 72, 20.25);
      const page = { width: 612, height: 792, marginTop: 36, marginRight: 40.5, marginBottom: 72, marginLeft: 20.25 };
      assert.deepEqual(doc.getPage(), page);
      assert.throws(() => doc.setPage(1, 1, 0, 0, 0, 0), argError);
      assert.deepEqual(doc.getPage(), page);
      doc.setPage(595, 842, 10.1, 50, 50, 50);
      assert.strictEqual(doc.getPage().marginTop, Math.fround(10.1), 'the library keeps 32-bit floats');
    });
  });

  it('reads back the page numbering', () => {
    withDoc((doc) => {
      doc.setPageNumbering(5, true);
      assert.deepEqual(doc.getPageNumbering(), { firstPageNumber: 5, skipFirstPage: true });
      doc.setPageNumbering(1000000, false);
      assert.deepEqual(doc.getPageNumbering(), { firstPageNumber: 1000000, skipFirstPage: false });
      assert.throws(() => doc.setPageNumbering(1000001, true), argError);
      assert.deepEqual(doc.getPageNumbering(), { firstPageNumber: 1000000, skipFirstPage: false });
    });
  });

  it('reads back the PDF/A and PDF/UA levels independently', () => {
    withDoc((doc) => {
      doc.setPdfa(PdfaLevel.A4);
      assert.strictEqual(doc.getPdfa(), PdfaLevel.A4);
      assert.strictEqual(doc.getPdfUa(), PdfUaLevel.Off);
      doc.setPdfUa(PdfUaLevel.Ua2);
      assert.strictEqual(doc.getPdfUa(), PdfUaLevel.Ua2);
      assert.throws(() => doc.setPdfa(7), argError);
      assert.throws(() => doc.setPdfUa(7), argError);
      assert.strictEqual(doc.getPdfa(), PdfaLevel.A4);
      assert.strictEqual(doc.getPdfUa(), PdfUaLevel.Ua2);
      doc.setPdfa(PdfaLevel.Off);
      doc.setPdfUa(PdfUaLevel.Off);
      assert.strictEqual(doc.getPdfa(), PdfaLevel.Off);
      assert.strictEqual(doc.getPdfUa(), PdfUaLevel.Off);
    });
  });

  it('reads back the encryption level and permissions as passed, and nothing else', () => {
    withDoc((doc) => {
      // The result is exactly these two members: the passwords are secrets the library does not give back.
      doc.setEncryption('user-secret', 'owner-secret', Permission.Print | Permission.Copy);
      assert.deepEqual(doc.getEncryption(), { enabled: true, permissions: Permission.Print | Permission.Copy });
      doc.setEncryption('user-secret', 'owner-secret');
      assert.deepEqual(doc.getEncryption(), { enabled: true, permissions: Permission.All });
      doc.setEncryption('user-secret', 'owner-secret', Permission.Print | Permission.Accessibility);
      assert.deepEqual(doc.getEncryption(), { enabled: true, permissions: Permission.Print | Permission.Accessibility });
      // Restricted permissions need an owner password of their own: refused, and the last values stay.
      assert.throws(() => doc.setEncryption('user-secret', '', Permission.Print), coreError);
      assert.deepEqual(doc.getEncryption(), { enabled: true, permissions: Permission.Print | Permission.Accessibility });
      doc.clearEncryption();
      assert.deepEqual(doc.getEncryption(), { enabled: false, permissions: 0 });
      assert.throws(() => doc.setEncryption('', '', Permission.Print), coreError);
      assert.deepEqual(doc.getEncryption(), { enabled: false, permissions: 0 });
    });
  });

  it('reads without changing the document', () => {
    withDoc((doc) => {
      const font = doc.addFont(loadFixtureFont());
      doc.addText('unchanged').setMetadata(MetadataField.Title, 'T').setPageText(PageSlot.FooterCenter, '{page}');
      doc.setPageBandStyle(Band.Footer, font, 8);
      const before = doc.render();
      doc.getPage();
      for (const field of Object.values(MetadataField)) doc.getMetadata(field);
      doc.getCreated();
      doc.getModified();
      for (const slot of Object.values(PageSlot)) doc.getPageText(slot);
      for (const band of Object.values(Band)) doc.getPageBandStyle(band);
      doc.getPageNumbering();
      doc.getPdfa();
      doc.getPdfUa();
      doc.getEncryption();
      doc.fontName(font);
      doc.textWidth('unchanged', font, 12);
      assert.deepEqual(doc.render(), before);
    });
  });

  it('refuses an unknown id with code -3 and a bad argument before any native call', () => {
    withDoc((doc) => {
      for (const bad of [9, -1]) {
        assert.throws(() => doc.getMetadata(bad), argError, `field ${bad}`);
        assert.throws(() => doc.getPageText(bad), argError, `slot ${bad}`);
        assert.throws(() => doc.getPageBandStyle(bad), argError, `band ${bad}`);
      }
      assert.throws(() => doc.getPageText(6), argError);
      assert.throws(() => doc.getPageBandStyle(2), argError);
      for (const bad of [1.5, Number.NaN, '1', 2 ** 31, 1n, null, undefined]) {
        assert.throws(() => doc.getMetadata(bad), RangeError, String(bad));
        assert.throws(() => doc.getPageText(bad), RangeError, String(bad));
        assert.throws(() => doc.getPageBandStyle(bad), RangeError, String(bad));
      }
    });
  });

  it('names the built-in faces and an added font', () => {
    withDoc((doc) => {
      const faces = [Font.Helvetica, Font.HelveticaBold, Font.Courier, Font.CourierBold];
      assert.deepEqual(faces.map((f) => doc.fontName(f)), ['Helvetica', 'Helvetica-Bold', 'Courier', 'Courier-Bold']);
      assert.strictEqual(doc.fontName(doc.addFont(loadFixtureFont())), 'PdfgenTest-Regular');
    });
  });

  it('refuses a font of another document, an unknown code and a value that is not a code', () => {
    const a = new PdfDocument();
    const b = new PdfDocument();
    try {
      const font = a.addFont(loadFixtureFont());
      const foreign = (e) => e instanceof TypeError && /different/.test(e.message);
      assert.throws(() => b.fontName(font), foreign);
      assert.throws(() => b.textWidth('A', font, 10), foreign);
      // Its bare code is not a font of b: the library says so.
      assert.throws(() => b.fontName(font.code), argError);
      assert.throws(() => b.textWidth('A', font.code, 10), argError);
      for (const bad of [99, -1, 2 ** 31 - 1]) {
        assert.throws(() => a.fontName(bad), argError, `fontName ${bad}`);
        assert.throws(() => a.textWidth('A', bad, 10), argError, `textWidth ${bad}`);
      }
      // A fraction is not cut to the font below it.
      for (const bad of [1.5, Number.NaN, 2 ** 31]) {
        assert.throws(() => a.fontName(bad), RangeError, `fontName ${bad}`);
        assert.throws(() => a.textWidth('A', bad, 10), RangeError, `textWidth ${bad}`);
      }
      for (const bad of ['1', null, undefined, {}, 1n]) assert.throws(() => a.fontName(bad), TypeError, `fontName ${String(bad)}`);
      for (const bad of ['1', null, {}, 1n]) assert.throws(() => a.textWidth('A', bad, 10), TypeError, `textWidth ${String(bad)}`);
    } finally {
      a.dispose();
      b.dispose();
    }
  });

  it('measures Hello in Helvetica at 12 pt as 27.336, and the other faces and sizes', () => {
    withDoc((doc) => {
      near(doc.textWidth('Hello', Font.Helvetica, 12), 27.336);
      near(doc.textWidth('Hello'), 27.336); // the defaults of addText
      near(doc.textWidth('Hello', Font.HelveticaBold, 10), 24.45);
      near(doc.textWidth('Hello', Font.Courier, 10), 30);
      near(doc.textWidth('Hello', Font.CourierBold, 20), 60);
      near(doc.textWidth('Hello', Font.Helvetica, 0.5), 1.139);
      assert.strictEqual(doc.textWidth(''), 0);
    });
  });

  it('measures a character outside WinAnsi as ?, once per character, and Latin-1 as itself', () => {
    withDoc((doc) => {
      const q = doc.textWidth('?', Font.Helvetica, 1000);
      near(q, 556);
      near(doc.textWidth('?', Font.HelveticaBold, 1000), 611);
      // The euro sign, a dash and curly quotes beyond ASCII, Cyrillic, CJK, an emoji (one character, two UTF-16 units),
      // and the controls, newline included: each is one `?`.
      for (const c of ['\u20ac', '\u2014', '\u201c', '\u0416', '\u4e2d', '\u{1F600}', '\n', '\t', '\u0085', '\u007f']) {
        near(doc.textWidth(c, Font.Helvetica, 1000), q);
        near(doc.textWidth(`${c}${c}`, Font.HelveticaBold, 1000), 2 * 611);
      }
      near(doc.textWidth('a\nb', Font.Courier, 1000), 3 * 600);
      // y with a diaeresis is in Latin-1: it has the width of y (500 in Helvetica), not of `?`.
      near(doc.textWidth('\u00ff', Font.Helvetica, 1000), doc.textWidth('y', Font.Helvetica, 1000));
      assert.ok(Math.abs(doc.textWidth('\u00ff', Font.Helvetica, 1000) - q) > 1);
    });
  });

  it('measures an added font by its own advances', () => {
    withDoc((doc) => {
      const font = doc.addFont(loadFixtureFont());
      // The fixture font: A 600, B 650, C 700, space 300, W 1000, i 100, Cyrillic zhe 800, CJK zhong 1000, glyph 0 500.
      near(doc.textWidth('ABC', font, 10), 19.5);
      near(doc.textWidth('A W i', font, 1000), 600 + 300 + 1000 + 300 + 100);
      near(doc.textWidth('\u0416\u4e2d', font, 1000), 1800);
      near(doc.textWidth('Z', font, 1000), 500); // no glyph: the advance of glyph 0, not the `?` of a built-in face
      assert.ok(Math.abs(doc.textWidth('ABC', Font.Helvetica, 10) - 19.5) > 0.1, 'the font argument selects the font');
    });
  });

  it('refuses a bad text or size when measuring, and never returns a width that is not finite', () => {
    withDoc((doc) => {
      for (const size of [0, -1, Number.NaN, Number.POSITIVE_INFINITY]) {
        assert.throws(() => doc.textWidth('Hello', Font.Helvetica, size), argError, `size ${size}`);
      }
      assert.throws(() => doc.textWidth('Hello', Font.Helvetica, 3e38), (e) => argError(e) && /finite/.test(e.message));
      for (const bad of [null, undefined, 5, 'a\0b']) assert.throws(() => doc.textWidth(bad), TypeError, String(bad));
    });
  });

  it('behaves like any other call after the document is disposed', () => {
    const doc = new PdfDocument();
    const font = doc.addFont(loadFixtureFont());
    doc.dispose();
    for (const call of [
      () => doc.getPage(),
      () => doc.getMetadata(MetadataField.Title),
      () => doc.getMetadata('not an id'),
      () => doc.getCreated(),
      () => doc.getModified(),
      () => doc.getPageText(PageSlot.HeaderLeft),
      () => doc.getPageBandStyle(Band.Header),
      () => doc.getPageNumbering(),
      () => doc.getPdfa(),
      () => doc.getPdfUa(),
      () => doc.getEncryption(),
      () => doc.fontName(Font.Helvetica),
      () => doc.fontName(font),
      () => doc.textWidth('x'),
      () => doc.textWidth(5, 'not a font', 'not a size'),
    ]) {
      assert.throws(call, /disposed/);
    }
  });
});

describe('native library lookup', () => {
  const nodeDir = join(dirname(fileURLToPath(import.meta.url)), '..');
  const libName = `${process.platform === 'win32' ? '' : 'lib'}pdfgen_ffi${{ win32: '.dll', darwin: '.dylib' }[process.platform] ?? '.so'}`;

  /**
   * Imports a copy of native.js placed at `<scratch>/<dir>/native.js`, in a scratch repo that has an ffi/Cargo.toml
   * and a file where the checkout layout would look for the library, with PDFGEN_LIB unset.
   */
  function importCopy(dir) {
    const root = realpathSync(mkdtempSync(join(tmpdir(), 'pdfgen-lookup-')));
    try {
      mkdirSync(join(root, dir), { recursive: true });
      cpSync(join(nodeDir, 'src', 'native.js'), join(root, dir, 'native.js'));
      symlinkSync(join(nodeDir, 'node_modules'), join(root, 'node_modules'), 'dir'); // so `koffi` resolves
      mkdirSync(join(root, 'ffi'));
      writeFileSync(join(root, 'ffi', 'Cargo.toml'), '[package]\nname = "unrelated"\n');
      mkdirSync(join(root, 'target', 'release'), { recursive: true });
      writeFileSync(join(root, 'target', 'release', libName), 'not a library');
      const env = { ...process.env };
      delete env.PDFGEN_LIB;
      const url = pathToFileURL(join(root, dir, 'native.js')).href;
      return spawnSync(process.execPath, ['--input-type=module', '-e', `await import(${JSON.stringify(url)})`], {
        encoding: 'utf8',
        env,
        cwd: root,
      });
    } finally {
      rmSync(root, { recursive: true, force: true });
    }
  }

  it('does not load a library next to an unrelated workspace for a copy two levels below it', () => {
    const r = importCopy('vendor/src');
    assert.notEqual(r.status, 0);
    assert.match(r.stderr, /not in a source checkout/);
    assert.doesNotMatch(r.stderr, /Failed to load shared library/); // the planted file never reached dlopen
  });

  it('still selects the default path for the real <repo>/node/src layout', () => {
    const r = importCopy('node/src');
    assert.notEqual(r.status, 0);
    // The layout matched, so koffi was handed the planted file and rejected it.
    assert.match(r.stderr, /Failed to load shared library/);
    assert.doesNotMatch(r.stderr, /not in a source checkout/);
  });
});

describe('concurrent stress', () => {
  it('renders 8 workers x 25 documents byte-identically to sequential rendering, with per-thread errors', async () => {
    const expected = [];
    for (let w = 0; w < WORKERS; w++) for (let it = 0; it < ITERATIONS; it++) (expected[w] ??= []).push(buildDocument(w, it));

    const ctl = new Int32Array(new SharedArrayBuffer(4));
    const workerFile = new URL('./stress-worker.js', import.meta.url);
    const workers = [];
    const results = await new Promise((resolve, reject) => {
      const done = [];
      let ready = 0;
      for (let id = 0; id < WORKERS; id++) {
        const worker = new Worker(workerFile, { workerData: { stress: true, id, ctl: ctl.buffer } });
        workers.push(worker);
        worker.on('error', reject);
        worker.on('message', (m) => {
          if (m.ready !== undefined) {
            if (++ready === WORKERS) {
              Atomics.store(ctl, 0, 1);
              Atomics.notify(ctl, 0);
            }
          } else {
            done[m.id] = m;
            if (done.filter(Boolean).length === WORKERS) resolve(done);
          }
        });
      }
    }).finally(() => workers.forEach((w) => w.terminate()));

    const dir = mkdtempSync(join(tmpdir(), 'pdfgen-stress-'));
    try {
      for (let w = 0; w < WORKERS; w++) {
        const r = results[w];
        assert.equal(r.failure, undefined, `worker ${w} failed:\n${r.failure}`);
        assert.equal(r.pdfs.length, ITERATIONS);
        for (let it = 0; it < ITERATIONS; it++) {
          const tag = `w${w}-i${it}`;
          assert.ok(Buffer.from(r.pdfs[it]).equals(expected[w][it]), `${tag} differs from the sequential render`);
          assert.equal(r.errors[it].render.code, -4, tag);
          assert.ok(r.errors[it].render.message.includes(`"missing-${tag}"`), `${tag} saw: ${r.errors[it].render.message}`);
          assert.equal(r.errors[it].bookmark.code, -3, tag);
          assert.ok(r.errors[it].bookmark.message.length > 0, tag);
          if (it % 12 === 0) {
            const path = join(dir, `${tag}.pdf`);
            writeFileSync(path, r.pdfs[it]);
            const q = qpdf('--check', path);
            assert.equal(q.status, 0, `qpdf --check failed for ${tag}:\n${q.output}`);
          }
        }
      }
      // Different workers and iterations really produced different documents.
      assert.equal(new Set(results.flatMap((r) => r.pdfs.map((p) => Buffer.from(p).toString('latin1')))).size, WORKERS * ITERATIONS);
    } finally {
      rmSync(dir, { recursive: true, force: true });
    }
  });
});

describe('html', () => {
  const PAGE = '<h1>Report</h1>\n<p>Hello world</p>\n<p><a href="https://example.com/x">Read more</a></p>';

  it('renders a page whose text and link read back', () => {
    const doc = new PdfDocument();
    try {
      assert.equal(doc.addHtml(PAGE), doc);
      const path = checked('html.pdf', doc.render());
      assert.equal(pageCount(path), 1);
      const text = qdf(path);
      assert.ok(text.includes('(Report) Tj') && text.includes('(Hello world) Tj') && text.includes('(Read more) Tj'));
      assert.ok(text.includes('/URI (https://example.com/x)'));
      assert.ok(!text.includes('/Outlines'));

      doc.addHtml('<p>Second</p>');
      const both = qdf(checked('html_two.pdf', doc.render()));
      assert.ok(both.indexOf('(Report) Tj') < both.indexOf('(Second) Tj'));
    } finally {
      doc.dispose();
    }
  });

  it('takes a Buffer or a Uint8Array and gives the same page', () => {
    const expected = render((d) => d.addHtml(PAGE));
    assert.ok(render((d) => d.addHtml(Buffer.from(PAGE))).equals(expected));
    assert.ok(render((d) => d.addHtml(new Uint8Array(Buffer.from(PAGE)))).equals(expected));
  });

  it('adds an outline for the headings only when bookmarks is set', () => {
    const marked = qdf(checked('html_bookmarks.pdf', render((d) => d.addHtml(PAGE, { bookmarks: true }))));
    assert.ok(marked.includes('/Outlines') && marked.includes('/Title (Report)'));
    const plain = render((d) => d.addHtml(PAGE));
    assert.ok(render((d) => d.addHtml(PAGE, { bookmarks: false })).equals(plain));
    assert.ok(render((d) => d.addHtml(PAGE, {})).equals(plain));
  });

  it('throws a PdfError with the line and the feature, and changes nothing', () => {
    const doc = new PdfDocument();
    try {
      doc.addText('Existing', Font.Helvetica, 12).addHtml('<p>kept</p>');
      const before = doc.render();
      const cases = [
        ['<html lang="fr"><head><title>New</title></head><body>\n<h1>T</h1>\n<p style="float: left">x</p></body></html>', /line 3/, /float/],
        ['<p>ok</p>\n<p>fine</p>\n<script>alert(1)</script>', /line 3/, /script/],
        ['<h1>T</h1>\n<p>x <b>y</b> z</p>', /line 2/, /split/],
        ['<p>ok</p>\n<p>unclosed', /line 2/, /p/],
      ];
      for (const [page, line, what] of cases) {
        assert.throws(
          () => doc.addHtml(page, { bookmarks: true }),
          (e) => e instanceof PdfError && e.code === -4 && /bad html/.test(e.message) && line.test(e.message) && what.test(e.message),
          page,
        );
        assert.ok(doc.render().equals(before), page);
      }
      assert.throws(
        () => doc.addHtml(Buffer.alloc(16 * 1024 * 1024 + 1, 0x20)),
        (e) => e instanceof PdfError && e.code === -4 && /limit/.test(e.message),
      );
      assert.throws(() => doc.addHtml(Buffer.from([0x3c, 0x70, 0x3e, 0xff])), (e) => e instanceof PdfError && e.code === -2);
      assert.ok(doc.render().equals(before));
    } finally {
      doc.dispose();
    }
  });

  it('checks the argument types', () => {
    const doc = new PdfDocument();
    try {
      for (const bad of [12, null, undefined, ['<p>x</p>']]) assert.throws(() => doc.addHtml(bad), TypeError);
      assert.throws(() => doc.addHtml('<p>\ud800</p>'), TypeError);
      assert.throws(() => doc.addHtml(PAGE, null), TypeError);
      assert.throws(() => doc.addHtml(PAGE, { bookmarks: 1 }), TypeError);
    } finally {
      doc.dispose();
    }
    assert.throws(() => doc.addHtml(PAGE), /disposed/);
  });

  it('names added fonts for font-family and refuses a duplicate name', () => {
    const ttf = loadFixtureFont();
    const doc = new PdfDocument();
    try {
      const regular = doc.addFont(ttf);
      const bold = doc.addFont(ttf);
      assert.equal(doc.nameFont('Test', regular), doc);
      assert.throws(() => doc.nameFont('test', bold), (e) => e instanceof PdfError && e.code === -3 && /bad font/.test(e.message));
      assert.throws(() => doc.nameFont('a,b', bold), (e) => e instanceof PdfError && e.code === -3);
      assert.throws(() => doc.nameFont('', bold), (e) => e instanceof PdfError && e.code === -3);
      doc.nameFont('Test Bold', bold);

      doc.addHtml('<p style="font-family: Test">ABC</p>\n<p style="font-family: Test Bold">ABC</p>');
      const pdf = doc.render();
      assert.match(checkedTemp('named', pdf), /\/Type0/);
      assert.throws(
        () => doc.addHtml('<p>ok</p>\n<p style="font-family: Nowhere">x</p>'),
        (e) => e instanceof PdfError && e.code === -4 && /line 2/.test(e.message) && /Nowhere/.test(e.message),
      );
      assert.ok(doc.render().equals(pdf));
    } finally {
      doc.dispose();
    }
  });

  it('checks the arguments of nameFont', () => {
    const ttf = loadFixtureFont();
    const one = new PdfDocument();
    const two = new PdfDocument();
    let f;
    try {
      f = one.addFont(ttf);
      assert.throws(() => two.nameFont('Test', f), (e) => e instanceof TypeError && /different/.test(e.message));
      assert.throws(() => one.nameFont('Test', Font.Helvetica), TypeError);
      assert.throws(() => one.nameFont(12, f), TypeError);
      assert.throws(() => one.nameFont('Te\0st', f), TypeError);
    } finally {
      one.dispose();
      two.dispose();
    }
    assert.throws(() => one.nameFont('Test', f), /disposed/);
  });
});

// Caller-made code that disposes the document while a method is in the middle of a call: an options getter, a
// forged `CustomFont` or `PdfTable`, a `Date` subclass, an array with an accessor. Each runs in a child process
// (`hostile-worker.js`), because reaching native code with a freed handle ends the process or writes into another
// document, and only the child can report that.
describe('caller code that disposes the document in the middle of a call', () => {
  const worker = join(dirname(fileURLToPath(import.meta.url)), 'hostile-worker.js');
  const hostile = (scenario) => {
    const r = spawnSync(process.execPath, [worker, scenario], { encoding: 'utf8' });
    assert.equal(
      r.status,
      0,
      `${scenario}: the child ${r.signal ? `was killed by ${r.signal}` : `exited ${r.status}`}:\n${r.stdout}${r.stderr}`,
    );
    return JSON.parse(r.stdout);
  };

  it('refuses a forged CustomFont without asking it anything', () => {
    const r = hostile('forgedFont');
    for (const [method, threw] of Object.entries(r.results)) {
      // Refused by the wrapper (a TypeError, or a RangeError for the integer `font` of addTable), never by native code.
      assert.ok(threw && ['TypeError', 'RangeError'].includes(threw.error), `${method}: ${JSON.stringify(threw)}`);
    }
    assert.equal(r.ran, false, 'a getter of the forged font ran');
    assert.equal(r.alive, true, 'the document was disposed');
  });

  it('refuses a forged PdfTable, and uses a real one from its private state, not from a getter', () => {
    const r = hostile('forgedTable');
    assert.equal(r.forged?.error, 'TypeError', JSON.stringify(r.forged));
    assert.match(r.forged.message, /must be a PdfTable/);
    assert.equal(r.loud, null, `a subclass of PdfTable was refused: ${JSON.stringify(r.loud)}`);
    // setHeader and addRow take the handle from the private state too: a subclass that overrides `handle`, or an
    // instance with an accessor of that name, is not asked, and the table is the same as a plain one.
    assert.deepEqual(r.methods, { setHeader: null, addRow: null, ownAccessor: null });
    assert.equal(r.same, true, 'the table of the subclass differs from a plain one');
    assert.equal(r.ran, false, 'a handle getter ran');
    assert.equal(r.alive, true, 'the document was disposed');
  });

  it('throws, rather than call native code, when an option getter disposes the document', () => {
    const { results } = hostile('fieldOptionGetters');
    assert.ok(results.length >= 16, `${results.length} cases`);
    for (const { method, prop, ran, threw, victimUntouched } of results) {
      const what = `${method} ${prop}`;
      assert.equal(ran, true, `${what}: the option was never read`);
      assert.match(threw?.message ?? '', /disposed/, `${what}: ${JSON.stringify(threw)}`);
      assert.equal(victimUntouched, true, `${what}: a call reached the document that took the freed memory`);
    }
  });

  it('reads each element of the choices of a drop-down once, and passes native code a copy', () => {
    const r = hostile('choicesAccessor');
    assert.equal(r.reads, 1);
    assert.equal(r.same, true, 'the drop-down differs from one made from a plain array');
  });

  it('reads the time of a Date with the engine, whatever a subclass or a Proxy does', () => {
    const r = hostile('dateSubclass');
    assert.equal(r.ran, false, 'a method of the subclass or a trap of the proxy ran');
    assert.equal(r.proxy?.error, 'TypeError', JSON.stringify(r.proxy));
    assert.match(r.proxy.message, /must be a Date/);
    assert.equal(r.same, true, 'the date was not the one the subclass holds');
  });
});
