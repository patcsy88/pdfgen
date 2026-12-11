# Security Policy

## Supported versions

Only the latest release gets security fixes. There are no maintenance branches: a fix lands on `main` and ships in the
next release, and older versions are not patched. Nothing is published to a package registry; releases are the
`vX.Y.Z` tags of this repository and the GitHub releases made from them.

## Reporting a vulnerability

Report privately through GitHub: <https://github.com/patcsy88/pdfgen/security/advisories/new>. Do not open a public
issue or pull request for a vulnerability.

Include the version, the wrapper (or the C ABI) you call it through, and the smallest input that shows it: the PNG,
JPEG, SVG, HTML or font bytes, or the call sequence. Say what happens: a crash, memory use beyond the documented
limits, or PDF output that carries something it should not.

## What to expect

There is one maintainer, so these are targets, not guarantees:

- an acknowledgement within 5 working days;
- an assessment (a vulnerability, not one, or a question back to you) within 14 days;
- for a confirmed vulnerability, a fix or a date for it within 30 days, sooner for memory-unsafe behaviour in the C ABI.

A fix ships in a new release together with a GitHub security advisory that names the affected versions and credits you
(say so if you would rather not be named). Please keep the report private until that advisory is published. If you have
heard nothing after 14 days, add a comment to your advisory.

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

## Release provenance

A push of a `vX.Y.Z` tag starts `.github/workflows/release.yml`, which builds the native library for Linux (x86_64 and
arm64), macOS (arm64) and Windows (x64) from that commit and attaches it to a draft GitHub release together with
`SHA256SUMS` and a CycloneDX SBOM of `Cargo.lock`. GitHub's artifact attestations sign a build-provenance statement for
every one of those files and an SBOM statement for every archive; only the workflow's attesting job can mint them, and
only its last job can write to the release. `gh attestation verify <file> --repo patcsy88/pdfgen` shows that a download
was built by that workflow from this repository, and `sha256sum -c SHA256SUMS` that it is the file the workflow
produced (README, "Releasing"). That ties a binary to its source commit and build run; it is not a statement that the
code is free of vulnerabilities. Releases up to v0.8.3 were made by hand and carry no attestation.

## Dependencies

CI checks every dependency against its ecosystem's advisory database on each push: `cargo deny` for the Rust crates
(advisories, unmaintained and unsound crates, licences, sources), `npm audit`, `dotnet list package --vulnerable`, and
OSV for the jars in `java/maven.lock`. A known advisory fails the build unless it is accepted in writing with a reason
and a `review-by` date (`deny.toml`, `java/advisories-accepted.txt`); a date that has passed fails the build too. The
accepted ones are build tools or test-only crates that no built library or wrapper contains.
