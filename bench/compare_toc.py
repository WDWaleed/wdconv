#!/usr/bin/env python3
"""
Compare TOC structure between two or more EPUB files.

Usage:
    python3 bench/compare_toc.py /tmp/wdconv_check.epub /tmp/pandoc_check.epub
"""
import sys
import zipfile
import xml.etree.ElementTree as ET

NS = {
    'xhtml': 'http://www.w3.org/1999/xhtml',
    'epub':  'http://www.idpf.org/2007/ops',
}


def find_nav_xhtml(zf: zipfile.ZipFile) -> str | None:
    """Return the zip entry name of the EPUB navigation document, or None."""
    for name in zf.namelist():
        if name.endswith('nav.xhtml') or name.endswith('nav.html'):
            return name
    return None


def count_toc(ol_node) -> tuple[int, int]:
    """
    Recursively count TOC entries and max depth from an <ol> element.
    Returns (total_entries, max_depth).
    """
    entries = 0
    max_depth = 0
    for li in ol_node.findall('xhtml:li', NS):
        entries += 1
        inner_ol = li.find('xhtml:ol', NS)
        if inner_ol is not None:
            sub_entries, sub_depth = count_toc(inner_ol)
            entries += sub_entries
            max_depth = max(max_depth, sub_depth + 1)
    return entries, max_depth


def analyze(epub_path: str) -> dict:
    try:
        with zipfile.ZipFile(epub_path) as zf:
            nav_name = find_nav_xhtml(zf)
            if nav_name is None:
                return {'error': 'nav.xhtml not found', 'path': epub_path}

            root = ET.fromstring(zf.read(nav_name))
    except Exception as exc:
        return {'error': str(exc), 'path': epub_path}

    # Find <nav epub:type="toc">
    toc_nav = None
    for nav in root.iter('{http://www.w3.org/1999/xhtml}nav'):
        if nav.get('{http://www.idpf.org/2007/ops}type') == 'toc':
            toc_nav = nav
            break

    if toc_nav is None:
        return {'error': 'no <nav epub:type="toc"> found', 'path': epub_path}

    ol = toc_nav.find('xhtml:ol', NS)
    entries, depth = count_toc(ol) if ol is not None else (0, 0)
    return {
        'path':       epub_path,
        'toc_entries': entries,
        'max_depth':   depth,
        'error':       None,
    }


def main():
    if len(sys.argv) < 2:
        print("Usage: compare_toc.py <epub1> [epub2 ...]")
        sys.exit(1)

    results = [analyze(p) for p in sys.argv[1:]]

    for r in results:
        print(f"\n{r['path']}")
        if r['error']:
            print(f"  ERROR: {r['error']}")
        else:
            print(f"  TOC entries : {r['toc_entries']}")
            print(f"  Max depth   : {r['max_depth']}")

    if len(results) == 2 and not any(r['error'] for r in results):
        a, b = results
        print("\n--- Diff ---")
        a_name = a['path'].replace('\\', '/').split('/')[-1]
        b_name = b['path'].replace('\\', '/').split('/')[-1]
        print(f"  Entry delta : {a['toc_entries'] - b['toc_entries']:+d} "
              f"({a_name} vs {b_name})")
        print(f"  Depth delta : {a['max_depth'] - b['max_depth']:+d}")


if __name__ == '__main__':
    main()
