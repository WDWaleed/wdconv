"""Deterministic corpus generator for M00 differential test harness.

Generates the test corpora required by MASTER_ROADMAP.md M00:
  - text-1000: 1000 chapters across nested sections, text only.
  - images-500: 500 chapters with cross-folder image references.
  - nested-deep: 6+ levels of subdirectory nesting.
  - unicode-names: non-ASCII filenames and folder names (Cyrillic, CJK, Latin accents).
  - rtl: Arabic/Hebrew chapters with RTL reading direction.
  - hostile: security checks (path traversal, javascript: links, deep nesting, stripped tags).
"""

import os
import shutil
from pathlib import Path

# Deterministic tiny PNG (1x1 transparent)
TINY_PNG = bytes([
    0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A,
    0x00, 0x00, 0x00, 0x0D, 0x49, 0x48, 0x44, 0x52,
    0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01,
    0x08, 0x06, 0x00, 0x00, 0x00, 0x1F, 0x15, 0xC4,
    0x89, 0x00, 0x00, 0x00, 0x0A, 0x49, 0x44, 0x41,
    0x54, 0x78, 0x9C, 0x63, 0x00, 0x01, 0x00, 0x00,
    0x05, 0x00, 0x01, 0x0D, 0x0A, 0x2D, 0xB4, 0x00,
    0x00, 0x00, 0x00, 0x49, 0x45, 0x4E, 0x44, 0xAE,
    0x42, 0x60, 0x82,
])

SAMPLE_PARAGRAPH = """<p>Lorem ipsum dolor sit amet, consectetur adipiscing elit. Sed do eiusmod
tempor incididunt ut labore et dolore magna aliqua. Ut enim ad minim veniam, quis nostrud
exercitation ullamco laboris nisi ut aliquip ex ea commodo consequat.</p>"""

def clean_dir(path: Path):
    if path.exists():
        shutil.rmtree(path)
    path.mkdir(parents=True, exist_ok=True)

def generate_text_1000(base_dir: Path):
    target = base_dir / "text-1000"
    clean_dir(target)
    # 10 sections with 100 chapters each = 1,000 chapters
    for s in range(1, 11):
        sec_dir = target / f"section_{s:02d}"
        sec_dir.mkdir(parents=True, exist_ok=True)
        for c in range(1, 101):
            ch_num = (s - 1) * 100 + c
            content = f"""<!DOCTYPE html>
<html>
<head><meta charset="utf-8"><title>Chapter {ch_num}</title></head>
<body>
  <h1>Chapter {ch_num}</h1>
  <p>This is chapter {ch_num} in section {s}.</p>
  {SAMPLE_PARAGRAPH}
</body>
</html>"""
            (sec_dir / f"chapter_{c:03d}.html").write_text(content, encoding="utf-8")

def generate_images_500(base_dir: Path):
    target = base_dir / "images-500"
    clean_dir(target)
    # Write 20 shared images at the root
    for img_idx in range(1, 21):
        (target / f"img_{img_idx:02d}.png").write_bytes(TINY_PNG)

    # 5 sections with 100 chapters each = 500 chapters
    for s in range(1, 6):
        sec_dir = target / f"volume_{s:02d}"
        sec_dir.mkdir(parents=True, exist_ok=True)
        for c in range(1, 101):
            ch_num = (s - 1) * 100 + c
            img_ref = f"../img_{(ch_num % 20) + 1:02d}.png"
            content = f"""<!DOCTYPE html>
<html>
<head><meta charset="utf-8"><title>Illustration Chapter {ch_num}</title></head>
<body>
  <h1>Illustration Chapter {ch_num}</h1>
  <p>Illustration chapter {ch_num} referencing root asset:</p>
  <img src="{img_ref}" alt="Figure {ch_num}" />
  {SAMPLE_PARAGRAPH}
</body>
</html>"""
            (sec_dir / f"chapter_{c:03d}.html").write_text(content, encoding="utf-8")

def generate_nested_deep(base_dir: Path):
    target = base_dir / "nested-deep"
    clean_dir(target)
    # Deep hierarchy: Part -> Volume -> Book -> Act -> Scene -> Chapter (6 levels)
    curr = target
    levels = ["01_part", "01_volume", "01_book", "01_act", "01_scene"]
    for i, lvl in enumerate(levels, start=1):
        curr = curr / lvl
        curr.mkdir(parents=True, exist_ok=True)
        content = f"""<!DOCTYPE html>
<html>
<head><meta charset="utf-8"><title>Intro at Level {i}</title></head>
<body>
  <h1>Introduction Level {i}</h1>
  <p>Overview for {lvl}.</p>
</body>
</html>"""
        (curr / "01_intro.html").write_text(content, encoding="utf-8")

    # Leaf chapters
    for c in range(2, 6):
        content = f"""<!DOCTYPE html>
<html>
<head><meta charset="utf-8"><title>Deep Chapter {c}</title></head>
<body>
  <h1>Deep Chapter {c}</h1>
  <p>Deeply nested chapter content at level 6.</p>
  <p><a href="../01_intro.html">Back to intro</a></p>
</body>
</html>"""
        (curr / f"{c:02d}_leaf.html").write_text(content, encoding="utf-8")

def generate_unicode_names(base_dir: Path):
    target = base_dir / "unicode-names"
    clean_dir(target)
    # Cyrillic section
    cyr_dir = target / "01_Часть_Первая"
    cyr_dir.mkdir(parents=True, exist_ok=True)
    (cyr_dir / "01_Введение.html").write_text(
        "<!DOCTYPE html><html><head><meta charset='utf-8'><title>Введение</title></head>"
        "<body><h1>Введение</h1><p>Русский текст и заголовок главы.</p></body></html>",
        encoding="utf-8"
    )
    (cyr_dir / "02_Глава_Вторая.html").write_text(
        "<!DOCTYPE html><html><head><meta charset='utf-8'><title>Глава Вторая</title></head>"
        "<body><h1>Глава Вторая</h1><p>Продолжение повествования.</p></body></html>",
        encoding="utf-8"
    )

    # Japanese section
    jp_dir = target / "02_第二部"
    jp_dir.mkdir(parents=True, exist_ok=True)
    (jp_dir / "01_序章.html").write_text(
        "<!DOCTYPE html><html><head><meta charset='utf-8'><title>序章</title></head>"
        "<body><h1>序章</h1><p>日本語の文章です。</p></body></html>",
        encoding="utf-8"
    )
    (jp_dir / "02_物語.html").write_text(
        "<!DOCTYPE html><html><head><meta charset='utf-8'><title>物語</title></head>"
        "<body><h1>第一章 物語</h1><p>サンプルのテキスト。</p></body></html>",
        encoding="utf-8"
    )

    # French section with accents
    fr_dir = target / "03_Première_Partie"
    fr_dir.mkdir(parents=True, exist_ok=True)
    (fr_dir / "01_Épilogue.html").write_text(
        "<!DOCTYPE html><html><head><meta charset='utf-8'><title>Épilogue et Dénoûment</title></head>"
        "<body><h1>Épilogue et Dénoûment</h1><p>Texte français avec des accents aigus et graves.</p></body></html>",
        encoding="utf-8"
    )

def generate_rtl(base_dir: Path):
    target = base_dir / "rtl"
    clean_dir(target)
    part_dir = target / "01_الباب_الأول"
    part_dir.mkdir(parents=True, exist_ok=True)
    (part_dir / "01_مقدمة.html").write_text(
        "<!DOCTYPE html><html dir='rtl' lang='ar'><head><meta charset='utf-8'><title>مقدمة الكتاب</title></head>"
        "<body><h1>مقدمة الكتاب</h1><p>هذا نص عربي تجريبي للتحقق من اتجاه القراءة من اليمين إلى اليسار.</p></body></html>",
        encoding="utf-8"
    )
    (part_dir / "02_الفصل_الأول.html").write_text(
        "<!DOCTYPE html><html dir='rtl' lang='ar'><head><meta charset='utf-8'><title>الفصل الأول</title></head>"
        "<body><h1>الفصل الأول</h1><p>محتوى الفصل الأول باللغة العربية مع علامات ترقيم سليمة.</p></body></html>",
        encoding="utf-8"
    )

def generate_hostile(base_dir: Path):
    target = base_dir / "hostile"
    clean_dir(target)
    # Dangerous schemes, paths, and stripped elements
    content = """<!DOCTYPE html>
<html>
<head>
  <meta charset="utf-8">
  <title>Hostile Input Test</title>
  <script>alert('malicious-script');</script>
  <style>body { background: red; }</style>
</head>
<body>
  <h1>Hostile Chapter</h1>
  <p>Testing script/iframe stripping and links:</p>
  <script>console.log('strip me');</script>
  <iframe src="https://evil.com"></iframe>
  <form action="/steal"><input type="text" name="pw"/></form>
  <a href="javascript:alert('xss')">Unsafe JS Link</a>
  <a href="file:///etc/passwd">Unsafe File Link</a>
  <a href="https://example.com/safe">Safe HTTPS Link</a>
  <img src="../../../../etc/shadow" alt="Path Traversal Image" />
  <img src="missing_image_404.png" alt="Missing Local Asset" />
  <div id="nested">
    <div><div><div><div><p>Deeply nested safe block.</p></div></div></div></div>
  </div>
</body>
</html>"""
    (target / "01_hostile.html").write_text(content, encoding="utf-8")

def generate_all(base_dir: Path):
    print("Generating M00 test corpora...")
    generate_text_1000(base_dir)
    print("  [x] text-1000 generated (1,000 chapters)")
    generate_images_500(base_dir)
    print("  [x] images-500 generated (500 chapters with assets)")
    generate_nested_deep(base_dir)
    print("  [x] nested-deep generated (6 levels deep)")
    generate_unicode_names(base_dir)
    print("  [x] unicode-names generated (Cyrillic, CJK, accents)")
    generate_rtl(base_dir)
    print("  [x] rtl generated (Arabic RTL)")
    generate_hostile(base_dir)
    print("  [x] hostile generated (traversal, JS links, dangerous tags)")
    print("All M00 corpora generated successfully.")

if __name__ == "__main__":
    import sys
    out = Path(sys.argv[1]) if len(sys.argv) > 1 else Path("bench/corpora")
    generate_all(out)
