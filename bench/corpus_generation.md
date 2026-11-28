# M22 Corpus Generation Record

## Overview

Large-scale corpora for M22 corpus validation are generated using `bench/gen`
and stored locally in `bench/corpora/` (gitignored). Re-generate with the
commands below.

## Workload Classes

### epub-plain — text-only EPUB compilation (no images)

```bash
cargo run --manifest-path bench/gen/Cargo.toml --release -- \
    --chapters 1000 --words-per-chapter 1000 \
    --output bench/corpora/epub-plain-1k

cargo run --manifest-path bench/gen/Cargo.toml --release -- \
    --chapters 2000 --words-per-chapter 1000 \
    --output bench/corpora/epub-plain-2k
```

### epub-assets — EPUB with embedded images

```bash
cargo run --manifest-path bench/gen/Cargo.toml --release -- \
    --chapters 1000 --words-per-chapter 1000 --images 50 \
    --output bench/corpora/epub-assets-1k

cargo run --manifest-path bench/gen/Cargo.toml --release -- \
    --chapters 2000 --words-per-chapter 1000 --images 100 \
    --output bench/corpora/epub-assets-2k
```

### docx — same HTML corpora compiled to DOCX output format

Use `epub-plain-1k` / `epub-plain-2k` with `-f docx` flag when measuring DOCX
writer performance (see M22.2 measurement commands in `bench/budgets.toml`).

## Notes

- All corpora are generated with `--seed 42` (default) for reproducibility.
- Corpus data is gitignored; only this record and `bench/budgets.toml`
  (with measured results) are committed.
- Generated at: 2026-11-28 (M22.1)
