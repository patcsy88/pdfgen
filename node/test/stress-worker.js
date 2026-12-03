// Shared by the concurrent stress test in pdfgen.test.js: `buildDocument` is run on the main thread (the
// sequential reference) and inside each worker thread. Not a test file itself (the glob is test/*.test.js).
import { isMainThread, parentPort, workerData } from 'node:worker_threads';
import { Band, Font, MetadataField, PageSlot, PdfDocument, PdfError, PdfTable } from '../src/index.js';

export const WORKERS = 8;
export const ITERATIONS = 25;

/** Builds and renders the document for one worker and iteration; its content differs for every pair. */
export function buildDocument(w, it) {
  const tag = `w${w}-i${it}`;
  const doc = new PdfDocument();
  const table = new PdfTable([120, 80, 80], 10).setHeader('Item', 'Qty', 'Price');
  try {
    doc
      .setMetadata(MetadataField.Title, `Stress ${tag}`)
      .setMetadata(MetadataField.Author, `Worker ${w}`)
      .setMetadata(MetadataField.Created, '2026-01-02T03:04:05Z')
      .setPageBandStyle(Band.Header, Font.HelveticaBold, 9)
      .setPageText(PageSlot.HeaderLeft, `Header ${tag}`)
      .setPageText(PageSlot.FooterCenter, 'Page {page} of {pages}')
      .addBookmark(`Chapter ${tag}`, 1)
      .addText(`Document ${tag}`, Font.HelveticaBold, 18)
      .addText(`Body text for ${tag}. `.repeat(1 + ((w * 7 + it) % 40)), Font.Courier, 10 + (it % 5))
      .linkLastToUri(`https://example.com/${tag}`);
    for (let r = 0; r <= (w + it) % 12; r++) table.addRow(`${tag} row ${r}`, String(r * it), (r + w / 4).toFixed(2));
    doc.addTable(table).addPageBreak().addAnchor(`anchor-${tag}`);
    const wpx = 8 + ((w + it) % 9);
    const hpx = 8 + ((w * 3 + it) % 7);
    const px = Buffer.alloc(wpx * hpx * 3);
    for (let i = 0; i < px.length; i++) px[i] = (i * (w + 3) + it * 11) & 0xff;
    doc.addRawImage(wpx, hpx, 3, px, 100 + w).addText(`End of ${tag}`, Font.CourierBold, 12);
    return doc.render();
  } finally {
    table.dispose();
    doc.dispose();
  }
}

/** Triggers two deliberate errors and returns what this thread saw. */
function provokeErrors(w, it) {
  const tag = `w${w}-i${it}`;
  const seen = {};
  const doc = new PdfDocument();
  try {
    doc.addText('x').linkLastToAnchor(`missing-${tag}`); // render echoes the anchor name
    try {
      doc.render();
    } catch (e) {
      if (!(e instanceof PdfError)) throw e;
      seen.render = { code: e.code, message: e.message };
    }
    try {
      doc.addBookmark(`bad-${tag}`, 9);
    } catch (e) {
      if (!(e instanceof PdfError)) throw e;
      seen.bookmark = { code: e.code, message: e.message };
    }
  } finally {
    doc.dispose();
  }
  return seen;
}

if (!isMainThread && workerData?.stress) {
  const { id, ctl } = workerData;
  try {
    const ctl32 = new Int32Array(ctl);
    parentPort.postMessage({ ready: id });
    Atomics.wait(ctl32, 0, 0); // barrier: the main thread stores 1 once every worker is ready
    const pdfs = [];
    const errors = [];
    for (let it = 0; it < ITERATIONS; it++) {
      pdfs.push(buildDocument(id, it));
      errors.push(provokeErrors(id, it));
      new PdfDocument().addText(`discarded ${id}-${it}`).dispose(); // dispose without rendering, while others render
    }
    parentPort.postMessage({ id, pdfs, errors });
  } catch (e) {
    parentPort.postMessage({ id, failure: String(e?.stack ?? e) });
  }
}
