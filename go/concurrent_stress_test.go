package pdfgen_test

import (
	"bytes"
	"fmt"
	"strings"
	"sync"
	"testing"
	"time"

	pdfgen "github.com/patcsy88/pdfgen/go"
)

const (
	stressWorkers = 8
	stressIters   = 25
)

// stressBuild fills d with a document whose content depends on worker w and iteration i: built-in-font text,
// a table, a page break, an RGB image, header/footer, metadata, a link and a bookmark. Dates are fixed so the
// output is reproducible.
func stressBuild(d *pdfgen.Document, w, i int) error {
	tag := fmt.Sprintf("w%d-i%d", w, i)
	fonts := []pdfgen.Font{pdfgen.Helvetica, pdfgen.HelveticaBold, pdfgen.Courier, pdfgen.CourierBold}
	tb, err := pdfgen.NewTable([]float32{120, 120, 120}, float32(9+(w+i)%4))
	if err != nil {
		return err
	}
	defer tb.Close()
	pix := make([]byte, 16*16*3)
	for k := range pix {
		pix[k] = byte(k*(w+1) + i*7)
	}
	steps := []error{
		d.SetMetadata(pdfgen.MetadataTitle, "Stress "+tag),
		d.SetMetadata(pdfgen.MetadataAuthor, fmt.Sprintf("author %d", w)),
		d.SetCreated(time.Date(2026, 1, 2, 3, 4, 5, 0, time.UTC)),
		d.SetModified(time.Date(2026, 2, 3, 4, 5, 6, 0, time.UTC)),
		d.SetPageText(pdfgen.PageSlotHeaderLeft, "header "+tag),
		d.SetPageText(pdfgen.PageSlotFooterCenter, "footer "+tag),
		d.AddBookmark("Chapter "+tag, 1),
		d.AddText(strings.Repeat("Body text "+tag+". ", 5+i), fonts[(w+i)%4], float32(10+i%5)),
		d.LinkLastToURI("https://example.com/" + tag),
		tb.SetHeader("Name", "Worker", "Iteration"),
	}
	for r := 0; r <= i%4; r++ {
		steps = append(steps, tb.AddRow(fmt.Sprintf("row %d", r), fmt.Sprint(w), fmt.Sprint(i)))
	}
	steps = append(steps,
		d.AddTable(tb),
		d.AddPageBreak(),
		d.AddRawImage(16, 16, 3, pix, float32(60+w*5)),
		d.AddText("Second page "+tag, pdfgen.Courier, 11),
	)
	for _, err := range steps {
		if err != nil {
			return err
		}
	}
	return nil
}

func stressRender(w, i int) ([]byte, error) {
	d, err := pdfgen.NewDocument()
	if err != nil {
		return nil, err
	}
	defer d.Close()
	if err := stressBuild(d, w, i); err != nil {
		return nil, err
	}
	return d.Render()
}

// stressFail triggers this worker's deliberate error: even workers a bookmark level out of range (rejected
// immediately), odd workers a table row with too many cells (rejected at render time). It returns the error
// seen and the message text the worker expects.
func stressFail(w int) (error, string, int) {
	d, err := pdfgen.NewDocument()
	if err != nil {
		return err, "", 0
	}
	defer d.Close()
	if w%2 == 0 {
		return d.AddBookmark(fmt.Sprintf("bad-%d", w), 9), "", -3
	}
	tb, err := pdfgen.NewTable([]float32{50, 50}, 10)
	if err != nil {
		return err, "", 0
	}
	defer tb.Close()
	if err := tb.AddRow("a", "b", fmt.Sprint(w)); err != nil {
		return err, "", 0
	}
	if err := d.AddTable(tb); err != nil {
		return err, "", 0
	}
	_, err = d.Render()
	return err, "more cells than columns", -4
}

func TestConcurrentStressDeterministicIsolatedAndCloseSafe(t *testing.T) {
	// Sequential baseline on this goroutine.
	want := make([][][]byte, stressWorkers)
	for w := range want {
		want[w] = make([][]byte, stressIters)
		for i := range want[w] {
			pdf, err := stressRender(w, i)
			if err != nil {
				t.Fatalf("baseline w%d i%d: %v", w, i, err)
			}
			want[w][i] = pdf
		}
	}

	got := make([][][]byte, stressWorkers)
	var mu sync.Mutex
	failf := func(format string, args ...any) {
		mu.Lock()
		defer mu.Unlock()
		t.Errorf(format, args...)
	}

	// Documents handed to closer goroutines are closed while other workers are still rendering.
	toClose := make(chan *pdfgen.Document, stressWorkers*stressIters)
	var closers sync.WaitGroup
	for range 3 {
		closers.Add(1)
		go func() {
			defer closers.Done()
			for d := range toClose {
				d.Close()
			}
		}()
	}

	start := make(chan struct{})
	var wg sync.WaitGroup
	for w := range stressWorkers {
		got[w] = make([][]byte, stressIters)
		wg.Add(1)
		go func() {
			defer wg.Done()
			<-start
			for i := range stressIters {
				d, err := pdfgen.NewDocument()
				if err != nil {
					failf("w%d i%d new: %v", w, i, err)
					return
				}
				if err := stressBuild(d, w, i); err != nil {
					failf("w%d i%d build: %v", w, i, err)
					d.Close()
					continue
				}
				pdf, err := d.Render()
				if err != nil {
					failf("w%d i%d render: %v", w, i, err)
				}
				got[w][i] = pdf
				toClose <- d // closed concurrently by another goroutine

				ferr, msg, code := stressFail(w)
				pe, ok := ferr.(*pdfgen.Error)
				switch {
				case !ok:
					failf("w%d i%d: want *pdfgen.Error, got %T %v", w, i, ferr, ferr)
				case pe.Code != code || pe.Message == "":
					failf("w%d i%d: code %d msg %q, want code %d", w, i, pe.Code, pe.Message, code)
				case msg != "" && !strings.Contains(pe.Message, msg):
					failf("w%d i%d: message %q lacks %q", w, i, pe.Message, msg)
				case msg == "" && strings.Contains(pe.Message, "more cells than columns"):
					failf("w%d i%d: saw another worker's message %q", w, i, pe.Message)
				}
			}
		}()
	}
	close(start)
	wg.Wait()
	close(toClose)
	closers.Wait()

	for w := range got {
		for i := range got[w] {
			if !bytes.Equal(got[w][i], want[w][i]) {
				t.Errorf("w%d i%d: concurrent render (%d bytes) differs from sequential (%d bytes)",
					w, i, len(got[w][i]), len(want[w][i]))
			}
		}
	}
	// qpdf --check on a sample of the concurrent results.
	for w := range got {
		if i := (w * 3) % stressIters; len(got[w][i]) > 0 {
			checkedTemp(t, got[w][i])
		}
	}
}
