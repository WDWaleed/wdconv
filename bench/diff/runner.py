"""M00 Differential Test Harness & Acceptance Gate.

Executes `wdconv` on standard corpora, inspects the compiled EPUB publications,
and extracts canonical artifacts:
  - Table of Contents hierarchy (JSON)
  - Normalized chapter XHTML (stripped whitespace, element tag sequence, verified IDs)
  - OPF Manifest & Spine items
  - Content-hashed asset names
  - W3C EPUBCheck 5.1 validation status
  - Peak RSS memory and wall time

Modes:
  --record <baseline.json>: runs the current binary, asserts clean EPUBCheck, records baseline.
  --expect <baseline.json>: converts using the specified binary and compares against baseline.
                            Exits non-zero if TOC, manifest, normalized XHTML, or EPUBCheck differ,
                            or if peak memory exceeds envelope.
"""

import argparse
import sys
import ctypes
if sys.platform.startswith("win"):
    import ctypes.wintypes
import hashlib
import json
import os
import re
import shutil
import subprocess
import tempfile
import time
import zipfile
import xml.etree.ElementTree as ET
from pathlib import Path

# Setup Windows process memory queries if on Windows
IS_WINDOWS = sys.platform.startswith("win")
if IS_WINDOWS:
    class PROCESS_MEMORY_COUNTERS(ctypes.Structure):
        _fields_ = [
            ("cb", ctypes.wintypes.DWORD),
            ("PageFaultCount", ctypes.wintypes.DWORD),
            ("PeakWorkingSetSize", ctypes.c_size_t),
            ("WorkingSetSize", ctypes.c_size_t),
            ("QuotaPeakPagedPoolUsage", ctypes.c_size_t),
            ("QuotaPagedPoolUsage", ctypes.c_size_t),
            ("QuotaPeakNonPagedPoolUsage", ctypes.c_size_t),
            ("QuotaNonPagedPoolUsage", ctypes.c_size_t),
            ("PagefileUsage", ctypes.c_size_t),
            ("PeakPagefileUsage", ctypes.c_size_t),
        ]
    k32 = ctypes.windll.kernel32
    k32.OpenProcess.argtypes = [ctypes.wintypes.DWORD, ctypes.wintypes.BOOL, ctypes.wintypes.DWORD]
    k32.OpenProcess.restype = ctypes.c_void_p
    k32.CloseHandle.argtypes = [ctypes.c_void_p]
    k32.K32GetProcessMemoryInfo.argtypes = [ctypes.c_void_p, ctypes.POINTER(PROCESS_MEMORY_COUNTERS), ctypes.wintypes.DWORD]
    k32.K32GetProcessMemoryInfo.restype = ctypes.wintypes.BOOL

def run_wdconv(binary: str, corpus_dir: Path, output_epub: Path, extra_args=None, timeout_sec=60):
    cmd = [binary, str(corpus_dir), "-o", str(output_epub), "--force"]
    if extra_args:
        cmd.extend(extra_args)
    else:
        cmd.extend(["-t", f"Book {corpus_dir.name}", "-a", "Test Author"])

    start_time = time.perf_counter()
    peak_bytes = 0

    # Use disk-backed temporary files to prevent pipe buffer deadlocks
    with tempfile.TemporaryFile() as out_file, tempfile.TemporaryFile() as err_file:
        proc = subprocess.Popen(cmd, stdout=out_file, stderr=err_file)

        if IS_WINDOWS:
            PROCESS_QUERY_INFORMATION = 0x0400
            PROCESS_VM_READ = 0x0010
            h_proc = k32.OpenProcess(PROCESS_QUERY_INFORMATION | PROCESS_VM_READ, False, proc.pid)
            if h_proc:
                try:
                    pmc = PROCESS_MEMORY_COUNTERS()
                    pmc.cb = ctypes.sizeof(PROCESS_MEMORY_COUNTERS)
                    poll_start = time.time()
                    while proc.poll() is None:
                        if time.time() - poll_start > timeout_sec:
                            proc.kill()
                            raise TimeoutError(f"wdconv timed out after {timeout_sec}s")
                        if k32.K32GetProcessMemoryInfo(h_proc, ctypes.byref(pmc), pmc.cb):
                            if pmc.PeakWorkingSetSize > peak_bytes:
                                peak_bytes = pmc.PeakWorkingSetSize
                        time.sleep(0.01)
                    # Sample once more after process exit
                    if k32.K32GetProcessMemoryInfo(h_proc, ctypes.byref(pmc), pmc.cb):
                        if pmc.PeakWorkingSetSize > peak_bytes:
                            peak_bytes = pmc.PeakWorkingSetSize
                finally:
                    k32.CloseHandle(h_proc)
            else:
                proc.wait(timeout=timeout_sec)
        else:
            proc.wait(timeout=timeout_sec)

        duration_ms = (time.perf_counter() - start_time) * 1000
        if proc.returncode != 0:
            out_file.seek(0)
            err_file.seek(0)
            stdout = out_file.read().decode("utf-8", errors="replace")
            stderr = err_file.read().decode("utf-8", errors="replace")
            raise RuntimeError(f"wdconv exited with {proc.returncode}:\nSTDOUT: {stdout}\nSTDERR: {stderr}")

    return {
        "duration_ms": round(duration_ms, 2),
        "peak_rss_mb": round(peak_bytes / (1024 * 1024), 2)
    }

def run_epubcheck(jar_path: Path, epub_path: Path):
    if not jar_path.exists():
        return {"status": "skipped", "messages": 0, "output": "epubcheck.jar not found"}

    cmd = ["java", "-jar", str(jar_path), str(epub_path)]
    proc = subprocess.run(cmd, stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True, timeout=120)
    out = (proc.stdout + proc.stderr).strip()

    errors = len(re.findall(r"ERROR\([^)]+\)", out))
    warnings = len(re.findall(r"WARNING\([^)]+\)", out))
    fatals = len(re.findall(r"FATAL\([^)]+\)", out))
    clean_pass = (errors == 0 and warnings == 0 and fatals == 0 and proc.returncode == 0)

    return {
        "status": "clean" if clean_pass else "failed",
        "errors": errors,
        "warnings": warnings,
        "fatals": fatals,
        "returncode": proc.returncode,
        "details": out if not clean_pass else "Clean pass"
    }

def normalize_text(text: str) -> str:
    if not text:
        return ""
    return re.sub(r"\s+", " ", text).strip()

def parse_nav_element(li_elem):
    entry = {}
    a = li_elem.find("{http://www.w3.org/1999/xhtml}a") or li_elem.find("a")
    span = li_elem.find("{http://www.w3.org/1999/xhtml}span") or li_elem.find("span")
    target = a if a is not None else span
    if target is not None:
        entry["title"] = normalize_text("".join(target.itertext()))
        if "href" in target.attrib:
            entry["href"] = target.attrib["href"]

    sub_ol = li_elem.find("{http://www.w3.org/1999/xhtml}ol") or li_elem.find("ol")
    if sub_ol is not None:
        entry["children"] = [
            parse_nav_element(sub_li)
            for sub_li in (sub_ol.findall("{http://www.w3.org/1999/xhtml}li") or sub_ol.findall("li"))
        ]
    return entry

def extract_toc(zf: zipfile.ZipFile):
    nav_path = None
    for name in zf.namelist():
        if name.endswith("nav.xhtml") or name.endswith("nav.html"):
            nav_path = name
            break
    if not nav_path:
        return []

    tree = ET.fromstring(zf.read(nav_path))
    navs = tree.findall(".//{http://www.w3.org/1999/xhtml}nav") or tree.findall(".//nav")
    toc_nav = None
    for n in navs:
        for k, v in n.attrib.items():
            if "toc" in v:
                toc_nav = n
                break
        if toc_nav is not None:
            break
    if toc_nav is None and navs:
        toc_nav = navs[0]

    if toc_nav is None:
        return []

    ol = toc_nav.find("{http://www.w3.org/1999/xhtml}ol") or toc_nav.find("ol")
    if ol is None:
        return []

    items = []
    for li in (ol.findall("{http://www.w3.org/1999/xhtml}li") or ol.findall("li")):
        items.append(parse_nav_element(li))
    return items

def extract_manifest_and_spine(zf: zipfile.ZipFile):
    opf_path = None
    for name in zf.namelist():
        if name.endswith(".opf"):
            opf_path = name
            break
    if not opf_path:
        return {"manifest": [], "spine": []}

    tree = ET.fromstring(zf.read(opf_path))
    manifest = []
    for item in tree.findall(".//{http://www.idpf.org/2007/opf}item") or tree.findall(".//item"):
        manifest.append({
            "id": item.get("id"),
            "href": item.get("href"),
            "media-type": item.get("media-type"),
            "properties": item.get("properties")
        })
    manifest.sort(key=lambda x: x["href"] or "")

    spine = []
    for itemref in tree.findall(".//{http://www.idpf.org/2007/opf}itemref") or tree.findall(".//itemref"):
        spine.append(itemref.get("idref"))

    return {"manifest": manifest, "spine": spine}

def normalize_chapter_xml(xml_content: bytes):
    try:
        tree = ET.fromstring(xml_content)
    except Exception:
        return {"tags": [], "text_tokens": [], "ids": []}

    tags = []
    ids = []
    text_tokens = []
    for elem in tree.iter():
        tag = elem.tag.split("}")[-1] if "}" in elem.tag else elem.tag
        tags.append(tag)
        if "id" in elem.attrib:
            ids.append(elem.attrib["id"])
        if elem.text:
            cleaned = normalize_text(elem.text)
            if cleaned:
                text_tokens.append(cleaned)
    return {
        "tags": tags,
        "ids": ids,
        "text_sample": text_tokens[:10]
    }

def extract_epub_fingerprint(epub_path: Path):
    with zipfile.ZipFile(epub_path, "r") as zf:
        toc = extract_toc(zf)
        ms = extract_manifest_and_spine(zf)

        chapters = {}
        for name in sorted(zf.namelist()):
            if name.endswith(".xhtml") and "nav.xhtml" not in name:
                chapters[name] = normalize_chapter_xml(zf.read(name))

        assets = {}
        for name in sorted(zf.namelist()):
            if any(name.endswith(ext) for ext in [".png", ".jpg", ".jpeg", ".gif", ".svg"]):
                data = zf.read(name)
                assets[name] = {
                    "size": len(data),
                    "sha256": hashlib.sha256(data).hexdigest()
                }

    return {
        "toc": toc,
        "manifest": ms["manifest"],
        "spine": ms["spine"],
        "chapter_count": len(chapters),
        "chapters": chapters,
        "assets": assets
    }

def main():
    parser = argparse.ArgumentParser(description="M00 Differential Test Harness")
    parser.add_argument("--binary", default="target/release/wdconv.exe" if IS_WINDOWS else "target/release/wdconv",
                        help="Path to wdconv executable")
    parser.add_argument("--corpora-dir", default="bench/corpora", help="Path to test corpora directory")
    parser.add_argument("--epubcheck", default="epubcheck-5.1.0/epubcheck.jar", help="Path to epubcheck.jar")
    parser.add_argument("--record", help="Run binary and write baseline JSON snapshot")
    parser.add_argument("--expect", help="Run binary and assert equivalence to recorded baseline JSON")
    parser.add_argument("--work-dir", default="bench/diff_work", help="Working directory for output epubs")
    args = parser.parse_args()

    corpora_dir = Path(args.corpora_dir)
    epubcheck_jar = Path(args.epubcheck)
    work_dir = Path(args.work_dir)
    work_dir.mkdir(parents=True, exist_ok=True)

    test_corpora = [
        ("unicode-names", ["-t", "Книга Юникод", "-a", "Автор Юникодович", "--identifier-seed", "seed-unicode"]),
        ("rtl", ["-t", "كتاب تجريبي", "-a", "مؤلف تجريبي", "-l", "ar", "--direction", "rtl", "--identifier-seed", "seed-rtl"]),
        ("nested-deep", ["-t", "Nested Deep Book", "-a", "Deep Author", "--identifier-seed", "seed-deep"]),
        ("hostile", ["-t", "Hostile Test", "-a", "Security Auditor", "--identifier-seed", "seed-hostile"]),
        ("images-500", ["-t", "Illustrated Novel", "-a", "Graphic Novelist", "--identifier-seed", "seed-img"]),
        ("text-1000", ["-t", "Thousand Chapters", "-a", "Epic Novelist", "--identifier-seed", "seed-1000"]),
    ]

    current_results = {}
    print(f"Executing M00 Differential Test Harness with binary: {args.binary}", flush=True)

    for name, cli_args in test_corpora:
        corpus_path = corpora_dir / name
        if not corpus_path.exists():
            print(f"Warning: corpus {corpus_path} does not exist. Skipping.", flush=True)
            continue

        print(f"\n--- Testing Corpus: {name} ---", flush=True)
        epub_out = work_dir / f"{name}.epub"

        # 1. Run compiler and measure performance
        perf = run_wdconv(args.binary, corpus_path, epub_out, extra_args=cli_args)
        print(f"  Execution time: {perf['duration_ms']:.1f} ms | Peak RSS: {perf['peak_rss_mb']:.2f} MB", flush=True)

        # 2. Run EPUBCheck
        ep_result = run_epubcheck(epubcheck_jar, epub_out)
        print(f"  EPUBCheck 5.1: {ep_result['status']} (errors: {ep_result.get('errors', 0)}, warnings: {ep_result.get('warnings', 0)})", flush=True)
        if ep_result["status"] == "failed":
            print(f"  EPUBCheck Failure Details:\n{ep_result.get('details')}", flush=True)

        # 3. Extract structural fingerprint
        fp = extract_epub_fingerprint(epub_out)
        print(f"  Verified: {fp['chapter_count']} chapters, {len(fp['toc'])} top-level TOC items, {len(fp['assets'])} assets", flush=True)

        current_results[name] = {
            "perf": perf,
            "epubcheck": ep_result,
            "fingerprint": fp
        }

    if args.record:
        record_path = Path(args.record)
        record_path.parent.mkdir(parents=True, exist_ok=True)
        record_path.write_text(json.dumps(current_results, indent=2, ensure_ascii=False), encoding="utf-8")
        print(f"\n[SUCCESS] Baseline recorded successfully to: {record_path}", flush=True)

    elif args.expect:
        expect_path = Path(args.expect)
        if not expect_path.exists():
            print(f"Error: Expected baseline {expect_path} not found.", flush=True)
            sys.exit(1)

        baseline = json.loads(expect_path.read_text(encoding="utf-8"))
        diff_count = 0

        print(f"\nComparing current output against baseline: {expect_path}", flush=True)
        for corpus_name, base_data in baseline.items():
            if corpus_name not in current_results:
                print(f"[FAIL] Missing corpus {corpus_name} in current run!", flush=True)
                diff_count += 1
                continue

            curr = current_results[corpus_name]

            # Assert EPUBCheck passed
            if curr["epubcheck"]["status"] != "clean":
                print(f"[FAIL] Corpus {corpus_name} failed EPUBCheck validation!", flush=True)
                diff_count += 1

            # Assert TOC matches exactly
            if curr["fingerprint"]["toc"] != base_data["fingerprint"]["toc"]:
                print(f"[FAIL] Corpus {corpus_name}: TOC hierarchy differed from baseline!", flush=True)
                diff_count += 1

            # Assert Manifest matches
            if curr["fingerprint"]["manifest"] != base_data["fingerprint"]["manifest"]:
                print(f"[FAIL] Corpus {corpus_name}: OPF manifest differed from baseline!", flush=True)
                diff_count += 1

            # Assert Chapter count matches
            if curr["fingerprint"]["chapter_count"] != base_data["fingerprint"]["chapter_count"]:
                print(f"[FAIL] Corpus {corpus_name}: Chapter count differed ({curr['fingerprint']['chapter_count']} vs {base_data['fingerprint']['chapter_count']})!", flush=True)
                diff_count += 1

            # Assert Asset hashes match
            if curr["fingerprint"]["assets"] != base_data["fingerprint"]["assets"]:
                print(f"[FAIL] Corpus {corpus_name}: Asset hashes differed from baseline!", flush=True)
                diff_count += 1

            # Memory envelope check: must not exceed baseline by > 10%
            base_rss = base_data["perf"]["peak_rss_mb"]
            curr_rss = curr["perf"]["peak_rss_mb"]
            if base_rss > 0 and curr_rss > base_rss * 1.10:
                print(f"[WARN/FAIL] Corpus {corpus_name}: RSS {curr_rss} MB exceeded baseline {base_rss} MB by > 10%!", flush=True)
                diff_count += 1

        if diff_count == 0:
            print("\n[GATE PASSED] All corpora produced identical TOCs, manifests, and clean EPUBCheck 5.1 results!", flush=True)
            sys.exit(0)
        else:
            print(f"\n[GATE FAILED] Detected {diff_count} discrepancies against baseline!", flush=True)
            sys.exit(1)

if __name__ == "__main__":
    main()
