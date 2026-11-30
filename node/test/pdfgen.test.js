// Tests for the koffi wrapper. Every PDF is written to node/test-output/ and must pass
// `qpdf --check`; the Arlington and content-stream checks then run over the whole
// directory via `PDFGEN_CHECK_DIR=node/test-output cargo test -p pdfgen-core --test external_pdfs`.
// qpdf is not a PDF 2.0 conformance validator; see README.md for what the checks cover.
import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import { cpSync, mkdirSync, mkdtempSync, readFileSync, realpathSync, rmSync, symlinkSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { dirname, join } from 'node:path';
import { before, describe, it } from 'node:test';
import { fileURLToPath, pathToFileURL } from 'node:url';
import { Band, Font, Limit, MetadataField, PageSlot, PdfDocument, PdfError, PdfTable } from '../src/index.js';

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
      assert.throws(() => doc.addText('x', 9, 12), (e) => e instanceof PdfError && e.code === -3 && /font/.test(e.message));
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
      assert.ok(f.code >= 4);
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
      assert.throws(() => doc.addRawImage(-1, 4, 1, new Uint8Array(16), 40), RangeError);
      assert.throws(() => doc.addRawImage(4, 4, 1, 'pixels', 40), TypeError);
    } finally {
      doc.dispose();
    }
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
