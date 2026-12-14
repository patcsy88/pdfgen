# Open items

State as of `b4cd32c` on `main`.

## Install on the build host

- [ ] `qpdf`, `g++`, Go 1.24+, JDK 25 with Maven 3.8.7, .NET 10 SDK, Node 24+, `cargo-deny`.
- [ ] `gh`, or a `GH_TOKEN` with `actions: write`, `actions: read` and `security_events`. Without a token the API limit is 60 requests an hour.

## CI

- [ ] Read the result of the CI run on `b4cd32c`. It has not been looked at.
- [ ] Fix windows-arm64. `b4cd32c` put Temurin back, and Temurin has no JDK 25 for Windows aarch64, so `actions/setup-java` fails there. Zulu passed on `2bd0f98`. Either revert `b4cd32c`, or use Microsoft's OpenJDK 25 for that matrix entry only.
- [ ] The Java wrapper job failed once on `8c0b598` and passed on `2bd0f98` with no Java change, so it was probably a flake. If it fails again, read the log for the test name.
- [ ] A new push may cancel an earlier CI run (macos-x64 was cancelled on `2bd0f98`). The workflow's concurrency settings have not been read.

## Wrapper tests never run locally

- [ ] `cargo build --release --locked -p ffi`
- [ ] Go: `cd go && LD_LIBRARY_PATH=../target/release go test -race -count=1 ./...`
- [ ] Java: `cd java && mvn -B test`
- [ ] .NET: `cd dotnet && dotnet test`

CI passed all three on `2bd0f98`; this is the local confirmation.

## Remaining checks

- [ ] `cargo deny check`
- [ ] `cd java && python3 dependency-lock.py`
- [ ] `cd java && python3 advisory-check.py` (needs the network)
- [ ] `cd node && npm audit`, and `dotnet list dotnet package --vulnerable --include-transitive`
- [ ] `python3 -m unittest discover -s tools`

## Timing

- [ ] `page_content_is_capped` took about 40 s in the debug build on the old host against its 20 s limit. It passes in CI, and in release at about 10 s. Rerun it on the new host.
- [ ] `a_256_column_table_is_linear_in_cells` took 24.8 s against its 15 s ceiling on the old host and passed in CI. If it fails again, the ceiling is probably too tight.

## GitHub security

- [ ] List the code-scanning and Dependabot alerts. They could not be read without a token.
- [ ] "Hard-coded cryptographic value" is probably `wrap_key`, `core/src/crypt.rs:512`. ISO 32000-2 Algorithm 8 requires the zero IV, and the wrapped key is random and used once, so it is a false positive. Dismiss it, and consider a comment on `wrap_key` citing the spec. Not yet checked against the real alert.
- [ ] A security scan with `security_scan` or the `security-reviewer` agent on `ffi/src/lib.rs`. `security_scan` needs a stored OAuth account for `k2so-msg`.

## Decisions

- [ ] `Sheet::computed` at `core/src/html/css.rs:237` has no non-test caller, which gives a dead-code warning. Choose `#[cfg(test)]`, removal, or using it.
- [ ] The untracked `WATCHDOG.yml` sets one advisor, `litellm/qwen4:latest`. Commit it, delete it, or ignore it.
- [ ] Nothing has been tagged or released. `vX.Y.Z` and `go/vX.Y.Z` go on the same commit, and neither is ever moved.
