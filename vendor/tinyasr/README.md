# tinyasr (vendored)

A copy of the library source of [tinyasr](https://github.com/dkaraush/tinyasr),
the engine behind voicr's `tinyasr-*` models.

- **Commit:** `c2e03f26442ab2e4b9e14c3919a85eede2f86d84` (2026-12-29)
- **Licence:** Apache-2.0, see [LICENSE](LICENSE)

It is vendored because the upstream repository holds about 2 GB of model files,
which a git dependency would download, and because the only release on
crates.io (0.1.0) is older code under GPL-3.0.

## Local changes

- `src/model.rs`: upstream pull request
  [#169](https://github.com/dkaraush/tinyasr/pull/169), without its unit test.
  It starts the decoder with the context used in training. Without it, short
  phrases often come back empty.
- `src/lib.rs`: `#![allow(warnings, clippy::all)]`.
- `Cargo.toml`, `rustfmt.toml` and this file are written for voicr.

Only `src/` and `LICENSE` are copied. Do not reformat or refactor the source.

## Updating

1. Check that `LICENSE` at the new commit is still Apache-2.0.
2. Replace `src/` and `LICENSE`, and reapply the changes above. Drop the
   `src/model.rs` change once #169 is merged.
3. Update the commit in this file.
4. Transcribe a short and a long recording with an existing model. If the model
   format changed, update `TINYASR_URL` and the checksums in
   `src/managers/model_files.rs`.
