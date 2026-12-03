package io.github.patcsy88.pdfgen;

import static io.github.patcsy88.pdfgen.Support.checked;
import static io.github.patcsy88.pdfgen.Support.gradient;
import static org.testng.Assert.assertEquals;
import static org.testng.Assert.assertFalse;
import static org.testng.Assert.assertNotNull;
import static org.testng.Assert.assertTrue;
import static org.testng.Assert.expectThrows;

import java.time.OffsetDateTime;
import java.time.ZoneOffset;
import java.util.ArrayList;
import java.util.Arrays;
import java.util.List;
import java.util.concurrent.CountDownLatch;
import java.util.concurrent.ExecutionException;
import java.util.concurrent.ExecutorService;
import java.util.concurrent.Executors;
import java.util.concurrent.Future;
import org.testng.annotations.Test;

public class ConcurrentStressTest {
    private static final int WORKERS = 8;
    private static final int ITERATIONS = 25;

    /** Builds the document of worker {@code w}, iteration {@code i}: every one differs in content and size. */
    private static void build(PdfDocument doc, int w, int i) {
        String id = "w" + w + "-i" + i;
        doc.setMetadata(MetadataField.TITLE, "Stress " + id)
                .setMetadata(MetadataField.AUTHOR, "Worker " + w)
                .setMetadata(MetadataField.KEYWORDS, "stress, " + id)
                .setCreated(OffsetDateTime.of(2024, 1 + w, 1 + i, 12, 0, i, 0, ZoneOffset.UTC))
                .setModified(OffsetDateTime.of(2025, 1 + w, 1 + i, 12, 30, i, 0, ZoneOffset.ofHours(w - 4)))
                .setPageText(PageSlot.HEADER_LEFT, "Header " + id)
                .setPageText(PageSlot.FOOTER_CENTER, "Page {page} of {pages} - " + id)
                .setPageBandStyle(PageBand.FOOTER, Font.COURIER, 8f);
        doc.addAnchor("top-" + id).addBookmark("Section " + id, 1);
        doc.addText("Heading " + id, Font.HELVETICA_BOLD, 18f).linkLastToUri("https://example.com/" + w + "/" + i);
        for (int p = 0; p < 3 + (w + i) % 4; p++) {
            doc.addText("Paragraph " + p + " of " + id + " " + "lorem ipsum ".repeat(5 + w * 3 + i), Font.COURIER, 10f);
        }
        doc.addText("Back to the top of " + id).linkLastToAnchor("top-" + id);
        PdfTable table = new PdfTable(new float[] {80f, 120f, 100f}, 9f);
        try {
            table.setHeader("Row", "Worker", "Iteration");
            for (int r = 0; r < 2 + (w * 7 + i) % 30; r++) {
                table.addRow(Integer.toString(r), "worker " + w, "iteration " + i + " row " + r);
            }
            doc.addTable(table);
        } finally {
            table.close();
        }
        doc.addPageBreak().addBookmark("Image " + id, 2);
        int side = 8 + (w * 3 + i) % 17;
        doc.addRawImage(side, side + 1, 3, gradient(side, side + 1, 3), 40f + w + i);
        doc.addText("End of " + id, Font.HELVETICA, 12f);
    }

    private static byte[] render(int w, int i) {
        try (PdfDocument doc = new PdfDocument()) {
            build(doc, w, i);
            return doc.render();
        }
    }

    /** Deliberate failures; each message must be this worker's own. */
    private static void checkOwnErrors(int w, int i) {
        String token = "w" + w + "-i" + i;
        try (PdfDocument doc = new PdfDocument()) {
            doc.addText("x").linkLastToAnchor("missing-" + token);
            PdfException e = expectThrows(PdfException.class, doc::render);
            assertEquals(e.code(), Native.ERR_CORE);
            assertTrue(e.getMessage().contains("no anchor named \"missing-" + token + "\""), token + ": " + e.getMessage());
        }
        try (PdfDocument doc = new PdfDocument()) {
            PdfException e = expectThrows(PdfException.class, () -> doc.addBookmark("t-" + token, 9));
            assertEquals(e.code(), Native.ERR_ARG);
            assertFalse(e.getMessage().isEmpty());
            assertFalse(e.getMessage().contains("no anchor named"), e.getMessage());
        }
        try (PdfTable table = new PdfTable(new float[] {50f, 50f}); PdfDocument doc = new PdfDocument()) {
            table.addRow("a", "b", token);
            doc.addTable(table);
            PdfException e = expectThrows(PdfException.class, doc::render);
            assertEquals(e.code(), Native.ERR_CORE);
            assertTrue(e.getMessage().contains("more cells than columns"), e.getMessage());
            assertFalse(e.getMessage().contains("no anchor named"), e.getMessage());
        }
    }

    /** Builds and renders the documents of worker {@code w}; every few documents another thread closes it mid-render. */
    private static byte[][] work(int w, byte[][] expected, ExecutorService closers) throws Exception {
        byte[][] results = new byte[ITERATIONS][];
        for (int i = 0; i < ITERATIONS; i++) {
            boolean raceClose = i % 5 == 0;
            PdfDocument doc = new PdfDocument();
            try {
                build(doc, w, i);
                Future<?> closer = raceClose ? closers.submit(doc::close) : null;
                try {
                    byte[] pdf = doc.render();
                    assertTrue(Arrays.equals(pdf, expected[i]), "w" + w + " i" + i + " differs from the sequential render");
                    results[i] = pdf;
                } catch (IllegalStateException e) {
                    // The closer won the race: the render never started.
                    assertTrue(raceClose, e.getMessage());
                    assertTrue(e.getMessage().contains("closed"), e.getMessage());
                }
                if (closer != null) {
                    closer.get();
                }
            } finally {
                doc.close();
            }
            if (raceClose) {
                expectThrows(IllegalStateException.class, doc::render);
                doc.close();
                assertNotNull(render(w, i));
            }
            checkOwnErrors(w, i);
        }
        return results;
    }

    @Test
    public void concurrentWorkersRenderIdenticallyToSequentialAndKeepTheirOwnErrors() throws Exception {
        byte[][][] expected = new byte[WORKERS][ITERATIONS][];
        for (int w = 0; w < WORKERS; w++) {
            for (int i = 0; i < ITERATIONS; i++) {
                expected[w][i] = render(w, i);
                assertTrue(expected[w][i].length > 0);
            }
        }
        assertFalse(Arrays.equals(expected[0][0], expected[1][0]));
        assertFalse(Arrays.equals(expected[0][0], expected[0][1]));

        ExecutorService workers = Executors.newFixedThreadPool(WORKERS);
        ExecutorService closers = Executors.newCachedThreadPool();
        try {
            CountDownLatch start = new CountDownLatch(1);
            List<Future<byte[][]>> futures = new ArrayList<>();
            for (int w = 0; w < WORKERS; w++) {
                int worker = w;
                futures.add(workers.submit(() -> {
                    start.await();
                    return work(worker, expected[worker], closers);
                }));
            }
            start.countDown();
            byte[][][] results = new byte[WORKERS][][];
            for (int w = 0; w < WORKERS; w++) {
                try {
                    results[w] = futures.get(w).get();
                } catch (ExecutionException e) {
                    throw new AssertionError("worker " + w + " failed: " + e.getCause(), e.getCause());
                }
            }
            for (int w = 0; w < WORKERS; w++) {
                int i = (w * 5 + 2) % ITERATIONS; // never a close-race iteration, so the result exists
                assertNotNull(results[w][i]);
                checked("stress-w" + w + "-i" + i + ".pdf", results[w][i]);
            }
        } finally {
            workers.shutdownNow();
            closers.shutdownNow();
        }
    }
}
