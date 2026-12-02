"""M30.1: Measure Horizon 3 reader RSS & timing budgets (typst, asciidoc, ipynb).

Runs `target/release/wdconv.exe --v2` on 500- and 1,000-chapter corpora for each
H3 reader class with Lua filters off and on, records PeakWorkingSetSize (MB) and
wall time (ms), fits `base + k * MB` linear equations, and writes JSON results to
`bench/results/m30_budgets.json`.
"""

import argparse
import ctypes
import json
import os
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


def dir_size_mb(path: Path) -> float:
    total = sum(p.stat().st_size for p in path.rglob("*") if p.is_file())
    return round(total / (1024 * 1024), 2)


def measure_run(cmd: list[str], timeout_sec: int = 180) -> dict:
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
                            raise TimeoutError(f"Command timed out: {cmd}")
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
            proc.wait(timeout=timeout_sec)

        elapsed_ms = (time.perf_counter() - start) * 1000.0
        if proc.returncode != 0:
            out_f.seek(0)
            err_f.seek(0)
            raise RuntimeError(
                f"Command failed ({proc.returncode}): {' '.join(cmd)}\n"
                f"STDOUT: {out_f.read().decode(errors='replace')}\n"
                f"STDERR: {err_f.read().decode(errors='replace')}"
            )

    return {
        "duration_ms": round(elapsed_ms, 2),
        "peak_rss_mb": round(peak_bytes / (1024 * 1024), 2),
    }


def fit_linear(x1: float, y1: float, x2: float, y2: float) -> dict:
    if abs(x2 - x1) < 1e-9:
        return {"base_mb": round(y1, 2), "slope_mb_per_corpus_mb": 0.0}
    slope = (y2 - y1) / (x2 - x1)
    base = y1 - slope * x1
    return {
        "base_mb": round(base, 2),
        "slope_mb_per_corpus_mb": round(slope, 3),
    }


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--binary", default="target/release/wdconv.exe")
    parser.add_argument("--out", default="bench/results/m30_budgets.json")
    args = parser.parse_args()

    binary = str(Path(args.binary).resolve())
    workloads = [
        ("typst", "typst-500", "typst-1k"),
        ("asciidoc", "asciidoc-500", "asciidoc-1k"),
        ("ipynb", "ipynb-500", "ipynb-1k"),
    ]

    with tempfile.TemporaryDirectory() as tmpdir:
        tmp = Path(tmpdir)
        lua_path = tmp / "noop.lua"
        lua_path.write_text("function Str(el)\n  return el\nend\n", encoding="utf-8")
        cfg_path = tmp / "wdconv.toml"
        cfg_path.write_text(
            f'[[filters]]\ntype = "lua"\npath = "{lua_path.as_posix()}"\n',
            encoding="utf-8",
        )

        results = []
        summaries = {}

        for reader, c500_name, c1k_name in workloads:
            c500 = Path("bench/corpora") / c500_name
            c1k = Path("bench/corpora") / c1k_name
            sz500 = dir_size_mb(c500)
            sz1k = dir_size_mb(c1k)

            class_data = {
                "corpus_500_mb": sz500,
                "corpus_1k_mb": sz1k,
            }

            for filters_on in (False, True):
                suffix = "filters_on" if filters_on else "filters_off"
                for scale_label, cdir, sz_mb in [("500", c500, sz500), ("1k", c1k, sz1k)]:
                    out_epub = tmp / f"{reader}_{scale_label}_{suffix}.epub"
                    cmd = [
                        binary,
                        "--v2",
                        str(cdir),
                        "-t",
                        f"{reader} {scale_label}",
                        "-a",
                        "Bench Author",
                        "-o",
                        str(out_epub),
                        "--force",
                        "--quiet",
                    ]
                    if filters_on:
                        cmd.extend(["--config", str(cfg_path)])

                    print(f"Measuring {reader} ({scale_label}, {suffix})...", flush=True)
                    m = measure_run(cmd)
                    out_mb = round(out_epub.stat().st_size / (1024 * 1024), 2)
                    print(
                        f"  -> {m['duration_ms']} ms | {m['peak_rss_mb']} MB RSS | out {out_mb} MB",
                        flush=True,
                    )
                    results.append(
                        {
                            "reader": reader,
                            "scale": scale_label,
                            "filters": "on" if filters_on else "off",
                            "input_mb": sz_mb,
                            "duration_ms": m["duration_ms"],
                            "peak_rss_mb": m["peak_rss_mb"],
                            "output_mb": out_mb,
                        }
                    )
                    class_data[f"rss_{scale_label}_{suffix}_mb"] = m["peak_rss_mb"]
                    class_data[f"time_{scale_label}_{suffix}_ms"] = m["duration_ms"]

                fit = fit_linear(
                    sz500,
                    class_data[f"rss_500_{suffix}_mb"],
                    sz1k,
                    class_data[f"rss_1k_{suffix}_mb"],
                )
                class_data[f"fit_{suffix}"] = fit

            summaries[reader] = class_data

        payload = {
            "recorded_at": time.strftime("%Y-%m-%d"),
            "binary": args.binary,
            "summaries": summaries,
            "runs": results,
        }
        out_file = Path(args.out)
        out_file.parent.mkdir(parents=True, exist_ok=True)
        out_file.write_text(json.dumps(payload, indent=2) + "\n", encoding="utf-8")
        print(f"Saved M30.1 measurements to {out_file}")


if __name__ == "__main__":
    main()
