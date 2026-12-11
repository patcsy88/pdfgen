// Run by pdfgen.test.js, one scenario per child process: `node hostile-worker.js <scenario>`.
//
// In each, caller-made code (an options getter, a forged object, a subclass, an array with an accessor) disposes the
// document while a method is in the middle of a call. If native code were then reached with the freed handle, the
// process would die or the call would write into whatever document took the freed memory, and only a child process
// can report the first. `kill` disposes the document and makes another one at once, so that it is that other
// document, which no call here ever names, that a stale handle would land on. A scenario prints what it saw as JSON.
import { fileURLToPath } from 'node:url';
import { CustomFont, PdfDocument, PdfTable } from '../src/index.js';

/** What an untouched document renders to. */
const empty = new PdfDocument().render();

/** The document `kill` made last. */
let victim = null;

function kill(doc) {
  doc.dispose();
  victim = new PdfDocument();
}

/** Whether the document `kill` made is still as it was made: a stale handle would have written a block into it. */
const victimUntouched = () => victim !== null && victim.render().equals(empty);

/** The class and message of what `call` throws, or `null`. */
function attempt(call) {
  try {
    call();
    return null;
  } catch (e) {
    return { error: e.constructor.name, message: String(e.message) };
  }
}

const alive = (doc) => {
  try {
    doc.render();
    return true;
  } catch {
    return false;
  }
};

/** Options for one field method, with the property `prop` a getter that runs `onRead` and answers `value`. */
const withGetter = (prop, value, onRead) => ({
  get [prop]() {
    onRead();
    return value;
  },
});

export const scenarios = {
  /** A forged `CustomFont`: its `document` getter must not run, whatever the method. */
  forgedFont() {
    const doc = new PdfDocument();
    const table = new PdfTable([100]);
    let ran = false;
    const forged = () =>
      Object.create(CustomFont.prototype, {
        document: {
          get() {
            ran = true;
            kill(doc);
            return doc;
          },
        },
        code: { value: 0 },
      });
    const results = {
      addText: attempt(() => doc.addText('x', forged())),
      nameFont: attempt(() => doc.nameFont('n', forged())),
      setPageBandStyle: attempt(() => doc.setPageBandStyle(0, forged(), 9)),
      fontName: attempt(() => doc.fontName(forged())),
      textWidth: attempt(() => doc.textWidth('x', forged())),
      addTable: attempt(() => doc.addTable(table, forged())),
    };
    return { results, ran, alive: alive(doc) };
  },

  /** A forged `PdfTable`, and a real one whose subclass overrides `handle`: neither getter may run. */
  forgedTable() {
    const doc = new PdfDocument();
    let ran = false;
    const real = new PdfTable([100]);
    const stale = real.handle;
    real.dispose();
    const forged = Object.create(PdfTable.prototype, {
      handle: {
        get() {
          ran = true;
          kill(doc);
          return stale;
        },
      },
    });
    class Loud extends PdfTable {
      get handle() {
        ran = true;
        kill(doc);
        return null;
      }
    }
    const forgedResult = attempt(() => doc.addTable(forged));
    // A table that is really a PdfTable is added from its private state, so the override is not asked.
    const loudResult = attempt(() => doc.addTable(new Loud([100])));
    // The table's own methods take its handle from the private state too: neither an override of `handle` on a
    // subclass nor an accessor on one instance is asked, and the table comes out as a plain one does.
    class LoudTable extends PdfTable {
      get handle() {
        ran = true;
        return super.handle;
      }
    }
    const subclass = new LoudTable([100]);
    const own = new PdfTable([100]);
    Object.defineProperty(own, 'handle', {
      get() {
        ran = true;
        return null;
      },
    });
    const methods = {
      setHeader: attempt(() => subclass.setHeader('h')),
      addRow: attempt(() => subclass.addRow('r')),
      ownAccessor: attempt(() => own.setHeader('h')),
    };
    const plain = new PdfTable([100]);
    plain.setHeader('h').addRow('r');
    const withSubclass = new PdfDocument();
    withSubclass.addTable(subclass);
    const withPlain = new PdfDocument();
    withPlain.addTable(plain);
    const same = withSubclass.render().equals(withPlain.render());
    return { forged: forgedResult, loud: loudResult, methods, same, ran, alive: alive(doc) };
  },

  /** Each field method, with each option it reads a getter that disposes the document. */
  fieldOptionGetters() {
    const matrix = {
      addTextField: { value: 'v', width: 200, height: 20, tooltip: 't', required: true, readOnly: true },
      addCheckbox: { checked: true, size: 14, tooltip: 't', required: true },
      addRadio: { selected: true, size: 14, tooltip: 't' },
      addDropdown: { selected: 0, width: 200, height: 20, tooltip: 't' },
    };
    const results = [];
    for (const [method, props] of Object.entries(matrix)) {
      for (const [prop, value] of Object.entries(props)) {
        const doc = new PdfDocument();
        let ran = false;
        const options = withGetter(prop, value, () => {
          ran = true;
          kill(doc);
        });
        const call = {
          addTextField: () => doc.addTextField('t', options),
          addCheckbox: () => doc.addCheckbox('c', options),
          addRadio: () => doc.addRadio('g', 'e', options),
          addDropdown: () => doc.addDropdown('d', ['a', 'b'], options),
        }[method];
        const threw = attempt(call);
        results.push({ method, prop, ran, threw, victimUntouched: victimUntouched() });
      }
    }
    return { results };
  },

  /** `choices` with an accessor that disposes the document on its second read: it is read once. */
  choicesAccessor() {
    const doc = new PdfDocument();
    let reads = 0;
    const choices = ['a', 'b'];
    Object.defineProperty(choices, 1, {
      get() {
        reads++;
        if (reads === 2) kill(doc);
        return 'b';
      },
    });
    doc.addDropdown('d', choices);
    const plain = new PdfDocument();
    plain.addDropdown('d', ['a', 'b']);
    return { reads, same: doc.render().equals(plain.render()) };
  },

  /** A `Date` subclass whose methods dispose the document, and a Proxy of a `Date`: the engine reads the time. */
  dateSubclass() {
    const doc = new PdfDocument();
    let ran = false;
    const when = Date.UTC(2020, 0, 2, 3, 4, 5);
    const loud = () => {
      ran = true;
      kill(doc);
      return 0;
    };
    class Loud extends Date {
      getTime() {
        return loud();
      }
      getUTCFullYear() {
        return loud();
      }
      getUTCMonth() {
        return loud();
      }
    }
    doc.setCreated(new Loud(when));
    const proxy = new Proxy(new Date(when), {
      get() {
        return loud();
      },
      getPrototypeOf() {
        loud();
        return Date.prototype;
      },
    });
    const proxyResult = attempt(() => doc.setModified(proxy));
    const plain = new PdfDocument();
    plain.setCreated(new Date(when));
    return { ran, proxy: proxyResult, same: alive(doc) && doc.render().equals(plain.render()) };
  },
};

if (process.argv[1] === fileURLToPath(import.meta.url)) {
  const run = scenarios[process.argv[2]];
  if (!run) throw new Error(`no scenario ${process.argv[2]}`);
  process.stdout.write(JSON.stringify(run()));
}
