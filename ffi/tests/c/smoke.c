/* Built twice by ffi/tests/c_header.rs: as C99 (this file, via cc) and as C++17 (smoke.cpp includes it).
 * Usage: smoke OUT.pdf. Exits 0 on success; prints the failing check and exits 1 otherwise. */
#include <stdio.h>
#include <string.h>

#include "pdfgen.h"

#define CHECK(cond)                                                              \
    do {                                                                         \
        if (!(cond)) {                                                           \
            fprintf(stderr, "%s:%d: check failed: %s\n  last error: %s\n", __FILE__, __LINE__, #cond, \
                    pdfgen_last_error());                                        \
            return 1;                                                            \
        }                                                                        \
    } while (0)

/* The header's constants must match the values the library returns. */
typedef char codes_match[(PDFGEN_OK == 0 && PDFGEN_ERR_NULL == -1 && PDFGEN_ERR_UTF8 == -2 &&
                          PDFGEN_ERR_ARG == -3 && PDFGEN_ERR_CORE == -4 && PDFGEN_ERR_PANIC == -5)
                             ? 1
                             : -1];

int smoke_main(int argc, char **argv) {
    CHECK(argc == 2);
    CHECK(strchr(pdfgen_version(), '.') != NULL);
    CHECK(pdfgen_last_error()[0] == '\0');

    PdfgenDoc *doc = pdfgen_doc_new();
    CHECK(doc != NULL);
    CHECK(pdfgen_doc_add_text(doc, "Title", PDFGEN_FONT_HELVETICA_BOLD, 20.0f) == PDFGEN_OK);
    CHECK(pdfgen_doc_add_text(doc, "caf\xc3\xa9 mono", PDFGEN_FONT_COURIER, 10.0f) == PDFGEN_OK);

    const float widths[2] = {120.0f, 80.0f};
    PdfgenTable *t = pdfgen_table_new(widths, 2, 10.0f);
    CHECK(t != NULL);
    const char *header[2] = {"Name", "Qty"};
    const char *row[2] = {"Widget", "42"};
    CHECK(pdfgen_table_set_header(t, header, 2) == PDFGEN_OK);
    CHECK(pdfgen_table_add_row(t, row, 2) == PDFGEN_OK);
    CHECK(pdfgen_doc_add_table(doc, t) == PDFGEN_OK);
    pdfgen_table_free(t);

    const uint8_t px[2 * 2 * 3] = {255, 0, 0, 0, 255, 0, 0, 0, 255, 255, 255, 255};
    CHECK(pdfgen_doc_add_image_raw(doc, 2, 2, 3, px, sizeof px, 40.0f) == PDFGEN_OK);
    /* An SVG: UTF-8 text with a length, not NUL-terminated. */
    static const char svg[] =
        "<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 20 10\">"
        "<rect width=\"10\" height=\"10\" fill=\"red\" fill-opacity=\"0.5\"/><path d=\"M10 0 L20 10\" stroke=\"blue\"/></svg>";
    CHECK(pdfgen_doc_add_svg(doc, (const uint8_t *)svg, sizeof svg - 1, 80.0f) == PDFGEN_OK);
    CHECK(pdfgen_doc_add_page_break(doc) == PDFGEN_OK);
    CHECK(pdfgen_doc_add_text(doc, "second page", PDFGEN_FONT_HELVETICA, 12.0f) == PDFGEN_OK);

    uint8_t *data = NULL;
    size_t len = 0;
    CHECK(pdfgen_doc_render(doc, &data, &len) == PDFGEN_OK);
    CHECK(data != NULL && len > 8 && memcmp(data, "%PDF-", 5) == 0);

    FILE *f = fopen(argv[1], "wb");
    CHECK(f != NULL);
    CHECK(fwrite(data, 1, len, f) == len);
    CHECK(fclose(f) == 0);

    /* The document survives rendering: add more and render again; the second buffer is larger. */
    CHECK(pdfgen_doc_add_text(doc, "added after render", PDFGEN_FONT_COURIER_BOLD, 12.0f) == PDFGEN_OK);
    uint8_t *data2 = NULL;
    size_t len2 = 0;
    CHECK(pdfgen_doc_render(doc, &data2, &len2) == PDFGEN_OK);
    CHECK(len2 > len);
    pdfgen_buffer_free(data, len);
    pdfgen_buffer_free(data2, len2);

    /* Errors are codes plus a message. */
    CHECK(pdfgen_doc_add_text(NULL, "x", 0, 12.0f) == PDFGEN_ERR_NULL);
    CHECK(strcmp(pdfgen_last_error(), "null doc") == 0);
    CHECK(pdfgen_doc_add_text(doc, "x", 99, 12.0f) == PDFGEN_ERR_ARG);
    CHECK(pdfgen_doc_add_text(doc, "\xff", 0, 12.0f) == PDFGEN_ERR_UTF8);
    CHECK(pdfgen_doc_add_image_raw(doc, 2, 2, 3, px, 5, 40.0f) == PDFGEN_ERR_CORE);
    CHECK(pdfgen_doc_add_svg(NULL, (const uint8_t *)svg, sizeof svg - 1, 80.0f) == PDFGEN_ERR_NULL);
    CHECK(pdfgen_doc_add_svg(doc, NULL, 5, 80.0f) == PDFGEN_ERR_NULL);
    CHECK(pdfgen_doc_add_svg(doc, (const uint8_t *)svg, sizeof svg - 1, 0.0f) == PDFGEN_ERR_ARG);
    CHECK(pdfgen_doc_add_svg(doc, (const uint8_t *)"<svg/>", 6, 80.0f) == PDFGEN_ERR_CORE);
    CHECK(strstr(pdfgen_last_error(), "line 1") != NULL);
    CHECK(pdfgen_table_new(NULL, 0, 10.0f) == NULL);
    CHECK(pdfgen_last_error()[0] != '\0');

    /* A row with too many cells is accepted by the table and rejected at render; no buffer is returned. */
    const float one[1] = {100.0f};
    PdfgenTable *narrow = pdfgen_table_new(one, 1, 10.0f);
    CHECK(narrow != NULL);
    CHECK(pdfgen_table_add_row(narrow, row, 2) == PDFGEN_OK);
    PdfgenDoc *bad = pdfgen_doc_new();
    CHECK(bad != NULL);
    CHECK(pdfgen_doc_add_table(bad, narrow) == PDFGEN_OK);
    uint8_t *none = (uint8_t *)1;
    size_t none_len = 7;
    CHECK(pdfgen_doc_render(bad, &none, &none_len) == PDFGEN_ERR_CORE);
    CHECK(none == NULL && none_len == 0);
    pdfgen_table_free(narrow);
    pdfgen_doc_free(bad);

    /* PDF/A: levels 0 and 4 are accepted and anything else is PDFGEN_ERR_ARG. A document with built-in text cannot
     * be PDF/A, so rendering fails; a table in a built-in face code is refused by the font table call. */
    CHECK(PDFGEN_PDFA_OFF == 0 && PDFGEN_PDFA_4 == 4);
    CHECK(pdfgen_doc_set_pdfa(NULL, PDFGEN_PDFA_4) == PDFGEN_ERR_NULL);
    PdfgenDoc *pdfa = pdfgen_doc_new();
    CHECK(pdfa != NULL);
    CHECK(pdfgen_doc_set_pdfa(pdfa, 2) == PDFGEN_ERR_ARG);
    CHECK(pdfgen_doc_set_pdfa(pdfa, -1) == PDFGEN_ERR_ARG);
    CHECK(pdfgen_doc_set_pdfa(pdfa, PDFGEN_PDFA_4) == PDFGEN_OK);
    CHECK(pdfgen_doc_add_text(pdfa, "built-in", PDFGEN_FONT_HELVETICA, 12.0f) == PDFGEN_OK);
    uint8_t *no_pdf = NULL;
    size_t no_pdf_len = 0;
    CHECK(pdfgen_doc_render(pdfa, &no_pdf, &no_pdf_len) == PDFGEN_ERR_CORE);
    CHECK(strstr(pdfgen_last_error(), "block 0 (text)") != NULL);
    CHECK(pdfgen_doc_set_pdfa(pdfa, PDFGEN_PDFA_OFF) == PDFGEN_OK);
    CHECK(pdfgen_doc_render(pdfa, &no_pdf, &no_pdf_len) == PDFGEN_OK);
    pdfgen_buffer_free(no_pdf, no_pdf_len);
    PdfgenTable *pt = pdfgen_table_new(one, 1, 10.0f);
    CHECK(pt != NULL);
    CHECK(pdfgen_doc_add_table_with_font(NULL, pt, 4) == PDFGEN_ERR_NULL);
    CHECK(pdfgen_doc_add_table_with_font(pdfa, NULL, 4) == PDFGEN_ERR_NULL);
    CHECK(pdfgen_doc_add_table_with_font(pdfa, pt, PDFGEN_FONT_HELVETICA) == PDFGEN_ERR_ARG);
    CHECK(pdfgen_doc_add_table_with_font(pdfa, pt, 4000000) == PDFGEN_ERR_ARG);
    pdfgen_table_free(pt);
    pdfgen_doc_free(pdfa);

    /* PDF/UA: levels 0 and 2 are accepted and anything else is PDFGEN_ERR_ARG; a role with no block is refused;
     * built-in text makes rendering fail. */
    CHECK(PDFGEN_PDFUA_OFF == 0 && PDFGEN_PDFUA_2 == 2);
    CHECK(pdfgen_doc_set_pdfua(NULL, PDFGEN_PDFUA_2) == PDFGEN_ERR_NULL);
    CHECK(pdfgen_doc_heading_last(NULL, 1) == PDFGEN_ERR_NULL);
    CHECK(pdfgen_doc_alt_last(NULL, "a") == PDFGEN_ERR_NULL);
    CHECK(pdfgen_doc_artifact_last(NULL) == PDFGEN_ERR_NULL);
    PdfgenDoc *ua = pdfgen_doc_new();
    CHECK(ua != NULL);
    CHECK(pdfgen_doc_set_pdfua(ua, 1) == PDFGEN_ERR_ARG);
    CHECK(pdfgen_doc_set_pdfua(ua, -1) == PDFGEN_ERR_ARG);
    CHECK(pdfgen_doc_set_pdfua(ua, PDFGEN_PDFUA_2) == PDFGEN_OK);
    CHECK(pdfgen_doc_heading_last(ua, 1) == PDFGEN_ERR_ARG);
    CHECK(pdfgen_doc_alt_last(ua, NULL) == PDFGEN_ERR_NULL);
    CHECK(pdfgen_doc_alt_last(ua, "a") == PDFGEN_ERR_ARG);
    CHECK(pdfgen_doc_artifact_last(ua) == PDFGEN_ERR_ARG);
    CHECK(pdfgen_doc_add_text(ua, "built-in", PDFGEN_FONT_HELVETICA, 12.0f) == PDFGEN_OK);
    CHECK(pdfgen_doc_heading_last(ua, 0) == PDFGEN_ERR_ARG);
    CHECK(pdfgen_doc_heading_last(ua, 7) == PDFGEN_ERR_ARG);
    CHECK(pdfgen_doc_heading_last(ua, 1) == PDFGEN_OK);
    CHECK(pdfgen_doc_render(ua, &no_pdf, &no_pdf_len) == PDFGEN_ERR_CORE);
    CHECK(strstr(pdfgen_last_error(), "block 0 (text)") != NULL);
    pdfgen_doc_free(ua);

    /* Annotations and form fields: error codes, then a rendered form. */
    CHECK(pdfgen_doc_annotate_last(NULL, PDFGEN_ANNOT_NOTE, "n") == PDFGEN_ERR_NULL);
    CHECK(pdfgen_doc_add_text_field(NULL, "t", NULL, 100.0f, 20.0f, 0, NULL) == PDFGEN_ERR_NULL);
    CHECK(pdfgen_doc_add_checkbox(NULL, "c", 0, 12.0f, 0, NULL) == PDFGEN_ERR_NULL);
    CHECK(pdfgen_doc_add_radio(NULL, "g", "a", 0, 12.0f, 0, NULL) == PDFGEN_ERR_NULL);
    CHECK(pdfgen_doc_add_dropdown(NULL, "d", NULL, 0, -1, 100.0f, 20.0f, 0, NULL) == PDFGEN_ERR_NULL);
    PdfgenDoc *form = pdfgen_doc_new();
    CHECK(form != NULL);
    CHECK(pdfgen_doc_annotate_last(form, PDFGEN_ANNOT_NOTE, "n") == PDFGEN_ERR_ARG); /* no block */
    CHECK(pdfgen_doc_add_text(form, "Name:", PDFGEN_FONT_HELVETICA, 12.0f) == PDFGEN_OK);
    CHECK(pdfgen_doc_annotate_last(form, 9, "n") == PDFGEN_ERR_ARG);
    CHECK(pdfgen_doc_annotate_last(form, PDFGEN_ANNOT_NOTE, NULL) == PDFGEN_ERR_NULL);
    CHECK(pdfgen_doc_annotate_last(form, PDFGEN_ANNOT_HIGHLIGHT, "marked") == PDFGEN_OK);
    CHECK(pdfgen_doc_add_text_field(form, "t", NULL, 0.0f, 20.0f, 0, NULL) == PDFGEN_ERR_ARG);
    CHECK(pdfgen_doc_add_text_field(form, "t", NULL, 100.0f, 20.0f, PDFGEN_FIELD_FLAG_MULTILINE << 1, NULL) == PDFGEN_ERR_ARG);
    CHECK(pdfgen_doc_add_checkbox(form, "c", 0, 12.0f, PDFGEN_FIELD_FLAG_MULTILINE, NULL) == PDFGEN_ERR_ARG);
    CHECK(pdfgen_doc_add_dropdown(form, "d", NULL, 0, -2, 100.0f, 20.0f, 0, NULL) == PDFGEN_ERR_ARG);
    CHECK(pdfgen_doc_add_text_field(form, "t", "hello", 150.0f, 20.0f, PDFGEN_FIELD_FLAG_REQUIRED, "Name") == PDFGEN_OK);
    CHECK(pdfgen_doc_add_checkbox(form, "c", 1, 12.0f, PDFGEN_FIELD_FLAG_READONLY, NULL) == PDFGEN_OK);
    CHECK(pdfgen_doc_add_radio(form, "g", "a", 1, 12.0f, 0, NULL) == PDFGEN_OK);
    CHECK(pdfgen_doc_add_radio(form, "g", "b", 0, 12.0f, 0, NULL) == PDFGEN_OK);
    const char *const opts[2] = {"one", "two"};
    CHECK(pdfgen_doc_add_dropdown(form, "d", opts, 2, 0, 100.0f, 20.0f, 0, NULL) == PDFGEN_OK);
    uint8_t *form_pdf = NULL;
    size_t form_len = 0;
    CHECK(pdfgen_doc_render(form, &form_pdf, &form_len) == PDFGEN_OK);
    CHECK(form_len > 5 && memcmp(form_pdf, "%PDF-", 5) == 0);
    pdfgen_buffer_free(form_pdf, form_len);
    CHECK(pdfgen_doc_add_text_field(form, "t", NULL, 100.0f, 20.0f, 0, NULL) == PDFGEN_OK); /* duplicate name */
    CHECK(pdfgen_doc_render(form, &form_pdf, &form_len) == PDFGEN_ERR_CORE);
    CHECK(form_pdf == NULL && form_len == 0);
    pdfgen_doc_free(form);

    /* HTML: argument errors, a rejected page (with its line), then a page with a heading and a link. */
    {
        const char *page = "<h1>Report</h1>\n<p><a href=\"https://example.com/x\">Read more</a></p>";
        const char *bad = "<p>ok</p>\n<p style=\"float: left\">x</p>";
        PdfgenDoc *html = pdfgen_doc_new();
        CHECK(PDFGEN_HTML_BOOKMARKS == 1);
        CHECK(html != NULL);
        CHECK(pdfgen_doc_add_html(NULL, (const uint8_t *)page, strlen(page), 0) == PDFGEN_ERR_NULL);
        CHECK(pdfgen_doc_add_html(html, NULL, 5, 0) == PDFGEN_ERR_NULL);
        CHECK(pdfgen_doc_add_html(html, (const uint8_t *)page, strlen(page), 2) == PDFGEN_ERR_ARG);
        CHECK(pdfgen_doc_add_html(html, (const uint8_t *)bad, strlen(bad), 0) == PDFGEN_ERR_CORE);
        CHECK(strstr(pdfgen_last_error(), "line 2") != NULL);
        CHECK(pdfgen_doc_name_font(NULL, "Test", 4) == PDFGEN_ERR_NULL);
        CHECK(pdfgen_doc_name_font(html, NULL, 4) == PDFGEN_ERR_NULL);
        CHECK(pdfgen_doc_name_font(html, "Test", PDFGEN_FONT_HELVETICA) == PDFGEN_ERR_ARG);
        CHECK(pdfgen_doc_add_html(html, (const uint8_t *)page, strlen(page), PDFGEN_HTML_BOOKMARKS) == PDFGEN_OK);
        uint8_t *html_pdf = NULL;
        size_t html_len = 0;
        CHECK(pdfgen_doc_render(html, &html_pdf, &html_len) == PDFGEN_OK);
        CHECK(html_len > 5 && memcmp(html_pdf, "%PDF-", 5) == 0);
        pdfgen_buffer_free(html_pdf, html_len);
        pdfgen_doc_free(html);
    }

    pdfgen_doc_free(doc);
    pdfgen_doc_free(NULL);
    pdfgen_table_free(NULL);
    pdfgen_buffer_free(NULL, 0);
    return 0;
}

#ifndef SMOKE_NO_MAIN
int main(int argc, char **argv) { return smoke_main(argc, argv); }
#endif
