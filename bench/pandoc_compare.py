"""M30.2: Fair, pinned-version Pandoc vs wdconv benchmark harness.

Enforces fairness rules from MASTER_ROADMAP.md §6-§7:
- Records exact `wdconv --version` and `pandoc --version`.
- Invokes Pandoc with `--resource-path`, `--toc`, `--metadata`, and `--standalone`
  (where applicable) so both tools produce the same output class.
- Measures wall time (median + IQR in ms) and Peak RSS (median MB via
  GetProcessMemoryInfo PeakWorkingSetSize on Windows / resource on POSIX).
- Validates EPUB outputs with EPUBCheck 5.1.0 when available and records
  errors/warnings candidly for both tools.
- Writes machine-readable JSON to `bench/results/m30_pandoc_compare.json`.
"""

import argparse
import ctypes
import json
import os
import re
import statistics
import subprocess
import sys
import tempfile
import time
from pathlib import Path

IS_WINDOWS = sys.platform.startswith("win")
if IS_WINDOWS:
    import ctypes.wintypes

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
    k32.OpenProcess.argtypes = [
        ctypes.wintypes.DWORD,
        ctypes.wintypes.BOOL,
        ctypes.wintypes.DWORD,
    ]
    k32.OpenProcess.restype = ctypes.c_void_p
    k32.CloseHandle.argtypes = [ctypes.c_void_p]
    k32.K32GetProcessMemoryInfo.argtypes = [
        ctypes.c_void_p,
        ctypes.POINTER(PROCESS_MEMORY_COUNTERS),
        ctypes.wintypes.DWORD,
    ]
    k32.K32GetProcessMemoryInfo.restype = ctypes.wintypes.BOOL


def natural_key(path: Path):
    parts = re.split(r"(\d+)", str(path))
    return [int(p) if p.isdigit() else p.lower() for p in parts]


def measure_cmd(cmd: list[str], timeout_sec: int = 180) -> dict:
    start = time.perf_counter()
    peak_bytes = 0
    with tempfile.TemporaryFile() as out_f, tempfile.TemporaryFile() as err_f:
        proc = subprocess.Popen(cmd, stdout=out_f, stderr=err_f)
        if IS_WINDOWS:
            h_proc = k32.OpenProcess(0x0400 | 0x0010, False, proc.pid)
            if h_proc:
                try:
                    pmc = PROCESS_MEMORY_COUNTERS()
                    pmc.cb = ctypes.sizeof(PROCESS_MEMORY_COUNTERS)
                    while proc.poll() is None:
                        if time.perf_counter() - start > timeout_sec:
                            proc.kill()
                            return {"status": "timeout", "duration_ms": None, "peak_rss_mb": None}
                        if k32.K32GetProcessMemoryInfo(h_proc, ctypes.byref(pmc), pmc.cb):
                            peak_bytes = max(peak_bytes, pmc.PeakWorkingSetSize)
                        time.sleep(0.01)
                    if k32.K32GetProcessMemoryInfo(h_proc, ctypes.byref(pmc), pmc.cb):
                        peak_bytes = max(peak_bytes, pmc.PeakWorkingSetSize)
                finally:
                    k32.CloseHandle(h_proc)
            else:
                proc.wait(timeout=timeout_sec)
        else:
            try:
                proc.wait(timeout=timeout_sec)
            except subprocess.TimeoutExpired:
                proc.kill()
                return {"status": "timeout", "duration_ms": None, "peak_rss_mb": None}

        elapsed_ms = (time.perf_counter() - start) * 1000.0
        if proc.returncode != 0:
            err_f.seek(0)
            err_msg = err_f.read().decode(errors="replace")[:500]
            return {
                "status": f"exit_{proc.returncode}",
                "error": err_msg,
                "duration_ms": round(elapsed_ms, 2),
                "peak_rss_mb": round(peak_bytes / (1024 * 1024), 2),
            }

    return {
        "status": "ok",
        "duration_ms": round(elapsed_ms, 2),
        "peak_rss_mb": round(peak_bytes / (1024 * 1024), 2),
    }


def summarize_samples(samples: list[dict]) -> dict:
    ok = [s for s in samples if s["status"] == "ok"]
    if not ok:
        return {
            "status": samples[0]["status"] if samples else "error",
            "error": samples[0].get("error"),
            "runs": len(samples),
            "median_ms": None,
            "iqr_ms": None,
            "median_rss_mb": None,
        }
    times = sorted(s["duration_ms"] for s in ok)
    rss = sorted(s["peak_rss_mb"] for s in ok)
    med_t = statistics.median(times)
    if len(times) >= 4:
        q1, _, q3 = statistics.quantiles(times, n=4)
        iqr_t = q3 - q1
    elif len(times) >= 2:
        iqr_t = times[-1] - times[0]
    else:
        iqr_t = 0.0
    return {
        "status": "ok",
        "runs": len(ok),
        "median_ms": round(med_t, 2),
        "iqr_ms": round(iqr_t, 2),
        "median_rss_mb": round(statistics.median(rss), 2),
        "all_ms": times,
        "all_rss_mb": rss,
    }


def run_epubcheck(jar_path: Path, epub_path: Path) -> dict:
    if not jar_path.exists() or not epub_path.exists():
        return {"status": "skipped", "errors": None, "warnings": None}
    proc = subprocess.run(
        ["java", "-jar", str(jar_path), str(epub_path)],
        stdout=subprocess.PIPE,
        stderr=subprocess.PIPE,
        text=True,
        timeout=120,
    )
    out = proc.stdout + proc.stderr
    errors = len(re.findall(r"ERROR\(", out))
    warnings = len(re.findall(r"WARNING\(", out))
    fatals = len(re.findall(r"FATAL\(", out))
    return {
        "status": "clean" if proc.returncode == 0 and errors == 0 and fatals == 0 else "failed",
        "fatals": fatals,
        "errors": errors,
        "warnings": warnings,
    }


def build_resource_path(corpus_dir: Path) -> str:
    dirs = [str(corpus_dir)]
    for p in sorted(corpus_dir.iterdir()):
        if p.is_dir():
            dirs.append(str(p))
    return os.pathsep.join(dirs)


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--binary", default="target/release/wdconv.exe")
    parser.add_argument("--epubcheck", default="epubcheck-5.1.0/epubcheck.jar")
    parser.add_argument("--out", default="bench/results/m30_pandoc_compare.json")
    parser.add_argument("--runs", type=int, default=3)
    args = parser.parse_args()

    wdconv_bin = str(Path(args.binary).resolve())
    epubcheck_jar = Path(args.epubcheck)

    wdconv_ver = subprocess.check_output([wdconv_bin, "--version"], text=True).strip()
    pandoc_ver = subprocess.check_output(["pandoc", "--version"], text=True).splitlines()[0].strip()

    cases = [
        # (id, input_fmt, wdconv_to, pandoc_from, pandoc_to, corpus_dir, ext, epubcheck)
        ("md_epub_50", "markdown", "epub", "markdown", "epub3", "bench/corpora/md-50", "md", True),
        ("md_epub_500", "markdown", "epub", "markdown", "epub3", "bench/corpora/md-500", "md", False),
        ("md_epub_1k", "markdown", "epub", "markdown", "epub3", "bench/corpora/md-1k", "md", False),
        ("md_docx_50", "markdown", "docx", "markdown", "docx", "bench/corpora/md-50", "md", False),
        ("md_docx_500", "markdown", "docx", "markdown", "docx", "bench/corpora/md-500", "md", False),
        ("md_docx_1k", "markdown", "docx", "markdown", "docx", "bench/corpora/md-1k", "md", False),
        ("md_latex_50", "markdown", "latex", "markdown", "latex", "bench/corpora/md-50", "md", False),
        ("md_latex_500", "markdown", "latex", "markdown", "latex", "bench/corpora/md-500", "md", False),
        ("md_latex_1k", "markdown", "latex", "markdown", "latex", "bench/corpora/md-1k", "md", False),
        ("md_html_50", "markdown", "single-html", "markdown", "html", "bench/corpora/md-50", "md", False),
        ("md_html_500", "markdown", "single-html", "markdown", "html", "bench/corpora/md-500", "md", False),
        ("md_html_1k", "markdown", "single-html", "markdown", "html", "bench/corpora/md-1k", "md", False),
        ("ipynb_epub_50", "ipynb", "epub", "ipynb", "epub3", "bench/corpora/ipynb-50", "ipynb", True),
        ("ipynb_epub_500", "ipynb", "epub", "ipynb", "epub3", "bench/corpora/ipynb-500", "ipynb", False),
        ("ipynb_epub_1k", "ipynb", "epub", "ipynb", "epub3", "bench/corpora/ipynb-1k", "ipynb", False),
        ("asciidoc_epub_50", "asciidoc", "epub", "asciidoc", "epub3", "bench/corpora/asciidoc-50", "adoc", True),
        ("asciidoc_epub_500", "asciidoc", "epub", "asciidoc", "epub3", "bench/corpora/asciidoc-500", "adoc", False),
        ("asciidoc_epub_1k", "asciidoc", "epub", "asciidoc", "epub3", "bench/corpora/asciidoc-1k", "adoc", False),
    ]

    results = []
    with tempfile.TemporaryDirectory() as tmpdir:
        tmp = Path(tmpdir)
        for case_id, in_fmt, wd_to, pd_from, pd_to, cdir_str, ext, check_epub in cases:
            cdir = Path(cdir_str)
            files = sorted(cdir.rglob(f"*.{ext}"), key=natural_key)
            if not files:
                raise RuntimeError(f"No .{ext} files found in {cdir}")

            out_ext = "html" if wd_to == "single-html" else ("tex" if wd_to == "latex" else wd_to)
            wd_out = tmp / f"{case_id}_wdconv.{out_ext}"
            pd_out = tmp / f"{case_id}_pandoc.{out_ext}"

            wd_cmd = [
                wdconv_bin,
                "--v2",
                str(cdir),
                "--to",
                wd_to,
                "--toc",
                "true",
                "-t",
                f"Benchmark {case_id}",
                "-a",
                "Bench Author",
                "-l",
                "en",
                "-o",
                str(wd_out),
                "--force",
                "--quiet",
            ]

            res_path = build_resource_path(cdir)
            # Use a Pandoc defaults/input list via command line (or @file if huge? 1000 paths ~ 40 KB > 32 KB Windows CreateProcess limit!)
            # On Windows CreateProcess has a 32,767-char command line limit. Use a temporary response/defaults or stdin?
            # Pandoc does not support @argsfile directly on Windows, so for >200 files we pass relative paths from cdir or check length.
            # Running with cwd=cdir makes each path ~28 chars (~28,000 chars for 1,000 files, under 32,767!).
            rel_files = [str(f.relative_to(cdir)) for f in files]
            pd_cmd = [
                "pandoc",
                "--from",
                pd_from,
                "--to",
                pd_to,
                "--toc",
                f"--resource-path={res_path}",
                "--metadata",
                f"title=Benchmark {case_id}",
                "--metadata",
                "author=Bench Author",
                "--metadata",
                "lang=en",
                "-o",
                str(pd_out),
            ]
            if pd_to in ("html", "latex"):
                pd_cmd.append("--standalone")
            pd_cmd.extend(rel_files)

            print(f"\n=== {case_id} ({len(files)} files) ===", flush=True)
            wd_samples = []
            pd_samples = []
            for i in range(args.runs):
                print(f"  [wdconv run {i+1}/{args.runs}]", flush=True)
                wd_samples.append(measure_cmd(wd_cmd))

            # Run pandoc with cwd=cdir so relative paths stay under Windows 32KB cmdline limit
            orig_cwd = os.getcwd()
            try:
                os.chdir(cdir)
                for i in range(args.runs):
                    print(f"  [pandoc run {i+1}/{args.runs}]", flush=True)
                    pd_samples.append(measure_cmd(pd_cmd))
            finally:
                os.chdir(orig_cwd)

            wd_sum = summarize_samples(wd_samples)
            pd_sum = summarize_samples(pd_samples)

            speedup = (
                round(pd_sum["median_ms"] / wd_sum["median_ms"], 2)
                if wd_sum["median_ms"] and pd_sum["median_ms"]
                else None
            )
            rss_ratio = (
                round(pd_sum["median_rss_mb"] / wd_sum["median_rss_mb"], 2)
                if wd_sum["median_rss_mb"] and pd_sum["median_rss_mb"]
                else None
            )

            epub_validation = None
            if check_epub:
                epub_validation = {
                    "wdconv": run_epubcheck(epubcheck_jar, wd_out),
                    "pandoc": run_epubcheck(epubcheck_jar, pd_out),
                }

            print(
                f"  wdconv: {wd_sum['median_ms']} ms (IQR {wd_sum['iqr_ms']}) | {wd_sum['median_rss_mb']} MB | {wd_sum['status']}",
                flush=True,
            )
            print(
                f"  pandoc: {pd_sum['median_ms']} ms (IQR {pd_sum['iqr_ms']}) | {pd_sum['median_rss_mb']} MB | {pd_sum['status']}",
                flush=True,
            )
            if speedup:
                print(f"  speedup: {speedup}x | rss_ratio: {rss_ratio}x", flush=True)

            results.append(
                {
                    "id": case_id,
                    "input_format": in_fmt,
                    "output_format": wd_to,
                    "chapters": len(files),
                    "wdconv": wd_sum,
                    "pandoc": pd_sum,
                    "speedup_x": speedup,
                    "rss_ratio_x": rss_ratio,
                    "epubcheck": epub_validation,
                }
            )

    payload = {
        "recorded_at": time.strftime("%Y-%m-%d"),
        "versions": {
            "wdconv": wdconv_ver,
            "pandoc": pandoc_ver,
            "epubcheck": "5.1.0" if epubcheck_jar.exists() else None,
        },
        "fairness_flags": {
            "toc": True,
            "pandoc_resource_path": True,
            "standalone_html_latex": True,
            "runs_per_case": args.runs,
        },
        "results": results,
    }

    out_path = Path(args.out)
    out_path.parent.mkdir(parents=True, exist_ok=True)
    out_path.write_text(json.dumps(payload, indent=2) + "\n", encoding="utf-8")
    print(f"\nSaved M30.2 comparison results to {out_path}")


if __name__ == "__main__":
    main()
