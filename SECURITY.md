# Security Policy

## Supported versions

Only the latest release gets security fixes. There are no maintenance branches: a fix lands on `main` and ships in the
next release, and older versions are not patched. Nothing is published to a package registry; releases are the
`vX.Y.Z` tags of this repository.

## Reporting a vulnerability

Report privately through GitHub: <https://github.com/patcsy88/pdfgen/security/advisories/new>. Do not open a public
issue or pull request for a vulnerability.

Include the version, the wrapper (or the C ABI) you call it through, and the smallest input that shows it: the PNG,
JPEG, SVG, HTML or font bytes, or the call sequence. Say what happens: a crash, memory use beyond the documented
limits, or PDF output that carries something it should not.

No response time is promised.

## What counts

- Memory-unsafe behaviour in the C ABI, or a panic that crosses it.
- Input that gets past a documented limit (see Limits in the README) or makes `render` or an `add_*` call use
  unbounded memory or time.
- Input that injects syntax, actions or objects into the PDF: link URIs, annotation and field text, metadata, HTML, SVG.
- A wrapper that loads the native library from somewhere other than the documented place.

## What does not

- Which library file gets loaded when the caller controls `PDFGEN_LIB`, the loader path (`LD_LIBRARY_PATH`, `PATH`)
  or the Go linker flags: that belongs to the host process and its environment.
- Which untrusted input a host passes to pdfgen in the first place.
