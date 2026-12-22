# D156 UI fixture matrix

The sixty cases listed in `crates/blaze-borrow/tests/ui-cases.md` (rows 1-60) are materialized here as
self-contained Rust sources (`NN-slug.rs`).  The pinned rustc reference checkout named by
`ui-cases.md` (`/Volumes/Projects/ref-rust-1115/tests/ui`) is not present on this host, so each file
is a minimal reconstruction from the row's description and expected verdict; the mechanism and
verdict are preserved, not verbatim upstream text.  `EXPECTED.tsv` is the table-driven expected
matrix: filename, rustc verdict (15 accept / 45 reject), case number, and the row's focus.  The
runner is `crates/blaze-ladder/tests/d156_ui_matrix.rs`.

Required fixes before D156 completion: rows 2, 16, 34, 35, 36 (closure binders kept as binders) and
20, 21 (instantiated-signature well-formedness).  Rows 57 and 59 (higher-ranked placeholders) may
remain refused only through the named allowlist in the matrix runner until placeholder checks land,
per `ui-cases.md` notes.
