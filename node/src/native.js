// Raw koffi declarations for the pdfgen_ffi C ABI. Use index.js instead.
import { existsSync } from 'node:fs';
import { basename, dirname, join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';
import koffi from 'koffi';

const ext = { win32: '.dll', darwin: '.dylib' }[process.platform] ?? '.so';
const prefix = process.platform === 'win32' ? '' : 'lib';

// PDFGEN_LIB overrides the default. Made absolute so the existence check and the load see the same file:
// a bare name would otherwise be handed to dlopen, which searches the loader path instead of the cwd.
// The default is the workspace's release build, valid only in a source checkout, which has the layout
// <repo>/node/src/native.js next to <repo>/ffi. Any other copy (installed, vendored) has some other directory
// two levels up, shared with other packages (node_modules) or workspaces; loading code from there would run
// whatever file sits at that path. The directory names are checked as well as ffi/Cargo.toml, so a copy that
// merely sits two levels below an unrelated Rust workspace does not match.
function libraryPath() {
  if (process.env.PDFGEN_LIB) return resolve(process.env.PDFGEN_LIB);
  const src = dirname(fileURLToPath(import.meta.url));
  const pkg = dirname(src);
  const repo = dirname(pkg);
  const inCheckout = basename(src) === 'src' && basename(pkg) === 'node' && existsSync(join(repo, 'ffi', 'Cargo.toml'));
  if (!inCheckout) {
    throw new Error(
      `pdfgen native library location is unknown: this copy of pdfgen is not in a source checkout; set PDFGEN_LIB to the path of ${prefix}pdfgen_ffi${ext}`,
    );
  }
  return join(repo, 'target', 'release', `${prefix}pdfgen_ffi${ext}`);
}

const libPath = libraryPath();

if (!existsSync(libPath)) {
  throw new Error(`pdfgen native library not found at ${libPath}; run \`cargo build --release -p ffi\` or set PDFGEN_LIB`);
}

const lib = koffi.load(libPath);

export const OK = 0;

export const n = {
  pdfgen_last_error: lib.func('const char *pdfgen_last_error(void)'),
  pdfgen_version: lib.func('const char *pdfgen_version(void)'),

  pdfgen_doc_new: lib.func('void *pdfgen_doc_new(void)'),
  pdfgen_doc_free: lib.func('void pdfgen_doc_free(void *doc)'),
  pdfgen_doc_add_text: lib.func('int pdfgen_doc_add_text(void *doc, const char *text, int font, float size)'),
  pdfgen_doc_add_font: lib.func(
    'int pdfgen_doc_add_font(void *doc, const uint8_t *data, size_t len, _Out_ int *out_font)',
  ),
  pdfgen_doc_set_limit: lib.func('int pdfgen_doc_set_limit(void *doc, int limit, size_t value)'),
  pdfgen_doc_set_metadata: lib.func('int pdfgen_doc_set_metadata(void *doc, int field, const char *value)'),
  pdfgen_doc_set_page_text: lib.func('int pdfgen_doc_set_page_text(void *doc, int slot, const char *text)'),
  pdfgen_doc_add_anchor: lib.func('int pdfgen_doc_add_anchor(void *doc, const char *name)'),
  pdfgen_doc_add_bookmark: lib.func('int pdfgen_doc_add_bookmark(void *doc, const char *title, int level)'),
  pdfgen_doc_link_last: lib.func('int pdfgen_doc_link_last(void *doc, int kind, const char *target)'),
  pdfgen_doc_set_page_band_style: lib.func('int pdfgen_doc_set_page_band_style(void *doc, int band, int font, float size)'),
  pdfgen_doc_set_page_numbering: lib.func(
    'int pdfgen_doc_set_page_numbering(void *doc, uint32_t first_page_number, int skip_first_page)',
  ),
  pdfgen_doc_set_page: lib.func(
    'int pdfgen_doc_set_page(void *doc, float width, float height, float margin_top, float margin_right, float margin_bottom, float margin_left)',
  ),
  pdfgen_doc_get_limit: lib.func('int pdfgen_doc_get_limit(const void *doc, int limit, _Out_ size_t *out_value)'),
  pdfgen_doc_add_page_break: lib.func('int pdfgen_doc_add_page_break(void *doc)'),
  pdfgen_doc_add_image_raw: lib.func(
    'int pdfgen_doc_add_image_raw(void *doc, uint32_t width, uint32_t height, uint32_t channels, const uint8_t *data, size_t len, float width_pt)',
  ),
  pdfgen_doc_add_image_jpeg: lib.func(
    'int pdfgen_doc_add_image_jpeg(void *doc, const uint8_t *data, size_t len, float width_pt)',
  ),
  pdfgen_doc_add_image_png: lib.func(
    'int pdfgen_doc_add_image_png(void *doc, const uint8_t *data, size_t len, float width_pt)',
  ),
  pdfgen_doc_add_svg: lib.func('int pdfgen_doc_add_svg(void *doc, const uint8_t *data, size_t len, float width_pt)'),
  pdfgen_doc_name_font: lib.func('int pdfgen_doc_name_font(void *doc, const char *name, int font)'),
  pdfgen_doc_add_html: lib.func('int pdfgen_doc_add_html(void *doc, const uint8_t *html, size_t len, int flags)'),

  pdfgen_table_new: lib.func('void *pdfgen_table_new(const float *widths, size_t ncols, float font_size)'),
  pdfgen_table_free: lib.func('void pdfgen_table_free(void *table)'),
  pdfgen_table_set_header: lib.func('int pdfgen_table_set_header(void *table, const char **cells, size_t n)'),
  pdfgen_table_add_row: lib.func('int pdfgen_table_add_row(void *table, const char **cells, size_t n)'),
  pdfgen_doc_add_table: lib.func('int pdfgen_doc_add_table(void *doc, const void *table)'),
  pdfgen_doc_add_table_with_font: lib.func('int pdfgen_doc_add_table_with_font(void *doc, const void *table, int font)'),
  pdfgen_doc_set_pdfa: lib.func('int pdfgen_doc_set_pdfa(void *doc, int level)'),
  pdfgen_doc_set_pdfua: lib.func('int pdfgen_doc_set_pdfua(void *doc, int level)'),
  pdfgen_doc_set_encryption: lib.func(
    'int pdfgen_doc_set_encryption(void *doc, int level, const char *user_password, const char *owner_password, int permissions)',
  ),
  pdfgen_doc_heading_last: lib.func('int pdfgen_doc_heading_last(void *doc, int level)'),
  pdfgen_doc_alt_last: lib.func('int pdfgen_doc_alt_last(void *doc, const char *text)'),
  pdfgen_doc_artifact_last: lib.func('int pdfgen_doc_artifact_last(void *doc)'),
  pdfgen_doc_annotate_last: lib.func('int pdfgen_doc_annotate_last(void *doc, int kind, const char *contents)'),
  pdfgen_doc_add_text_field: lib.func(
    'int pdfgen_doc_add_text_field(void *doc, const char *name, const char *value, float width_pt, float height_pt, int flags, const char *tooltip)',
  ),
  pdfgen_doc_add_checkbox: lib.func(
    'int pdfgen_doc_add_checkbox(void *doc, const char *name, int checked, float size_pt, int flags, const char *tooltip)',
  ),
  pdfgen_doc_add_radio: lib.func(
    'int pdfgen_doc_add_radio(void *doc, const char *group, const char *export_value, int selected, float size_pt, int flags, const char *tooltip)',
  ),
  pdfgen_doc_add_dropdown: lib.func(
    'int pdfgen_doc_add_dropdown(void *doc, const char *name, const char **options, size_t n, int selected, float width_pt, float height_pt, int flags, const char *tooltip)',
  ),

  pdfgen_doc_add_listbox: lib.func(
    'int pdfgen_doc_add_listbox(void *doc, const char *name, const char **options, size_t n, const int *selected, size_t n_selected, float width_pt, float height_pt, int flags, const char *tooltip)',
  ),
  pdfgen_doc_add_push_button: lib.func(
    'int pdfgen_doc_add_push_button(void *doc, const char *name, const char *caption, int action, const char *target, float width_pt, float height_pt, int flags, const char *tooltip)',
  ),
  pdfgen_doc_add_signature_field: lib.func(
    'int pdfgen_doc_add_signature_field(void *doc, const char *name, float width_pt, float height_pt, int flags, const char *tooltip)',
  ),

  pdfgen_doc_render: lib.func('int pdfgen_doc_render(const void *doc, _Out_ void **out_data, _Out_ size_t *out_len)'),
  pdfgen_buffer_free: lib.func('void pdfgen_buffer_free(void *data, size_t len)'),

  // Readers. An out value is written only on success, so none is read after an error.
  pdfgen_doc_get_page: lib.func(
    'int pdfgen_doc_get_page(const void *doc, _Out_ float *out_width, _Out_ float *out_height, _Out_ float *out_margin_top, _Out_ float *out_margin_right, _Out_ float *out_margin_bottom, _Out_ float *out_margin_left)',
  ),
  pdfgen_doc_get_metadata: lib.func(
    'int pdfgen_doc_get_metadata(const void *doc, int field, _Out_ void **out_data, _Out_ size_t *out_len)',
  ),
  pdfgen_doc_get_page_text: lib.func(
    'int pdfgen_doc_get_page_text(const void *doc, int slot, _Out_ void **out_data, _Out_ size_t *out_len)',
  ),
  pdfgen_doc_get_page_band_style: lib.func(
    'int pdfgen_doc_get_page_band_style(const void *doc, int band, _Out_ int *out_font, _Out_ float *out_size)',
  ),
  pdfgen_doc_get_page_numbering: lib.func(
    'int pdfgen_doc_get_page_numbering(const void *doc, _Out_ uint32_t *out_first_page_number, _Out_ int *out_skip_first_page)',
  ),
  pdfgen_doc_get_pdfa: lib.func('int pdfgen_doc_get_pdfa(const void *doc, _Out_ int *out_level)'),
  pdfgen_doc_get_pdfua: lib.func('int pdfgen_doc_get_pdfua(const void *doc, _Out_ int *out_level)'),
  pdfgen_doc_get_encryption: lib.func(
    'int pdfgen_doc_get_encryption(const void *doc, _Out_ int *out_level, _Out_ int *out_permissions)',
  ),
  pdfgen_doc_font_name: lib.func(
    'int pdfgen_doc_font_name(const void *doc, int font, _Out_ void **out_data, _Out_ size_t *out_len)',
  ),
  pdfgen_doc_text_width: lib.func(
    'int pdfgen_doc_text_width(const void *doc, const char *text, int font, float size, _Out_ float *out_width)',
  ),
};

/** Copies `len` bytes of native memory at `ptr` into a Buffer that JS owns. */
export function copyBytes(ptr, len) {
  return Buffer.from(new Uint8Array(koffi.view(ptr, len)));
}

/** Decodes `len` bytes of native memory at `ptr` as UTF-8 into a string, which is a copy: the memory can be freed after. */
export function copyText(ptr, len) {
  return Buffer.from(koffi.view(ptr, len)).toString('utf8');
}
