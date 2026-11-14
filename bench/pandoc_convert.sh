#!/usr/bin/env bash
# bench/pandoc_convert.sh
#
# Converts a directory of HTML files to EPUB 3 using Pandoc.
# Usage: bash bench/pandoc_convert.sh <corpus_dir> <output.epub> <title>
#
# Files are discovered recursively and sorted with version-sort (natural order).
# This matches wdconv's natural-numeric file ordering.

set -euo pipefail

CORPUS="${1:?Usage: pandoc_convert.sh <corpus_dir> <output.epub> <title>}"
OUTPUT="${2:?missing output path}"
TITLE="${3:?missing title}"

# Collect .html files in natural sort order
mapfile -t HTML_FILES < <(find "$CORPUS" -name '*.html' | sort --version-sort)

if [[ ${#HTML_FILES[@]} -eq 0 ]]; then
    echo "Error: no .html files found in $CORPUS" >&2
    exit 1
fi

echo "Converting ${#HTML_FILES[@]} files from $CORPUS -> $OUTPUT"

pandoc \
    --to epub3 \
    --output "$OUTPUT" \
    --metadata title="$TITLE" \
    --metadata author="Bench Author" \
    --metadata lang=en \
    "${HTML_FILES[@]}"
