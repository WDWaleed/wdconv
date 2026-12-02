import os
import subprocess
import tempfile
from pathlib import Path
import pytest
import wdconv


def test_directory_to_epub_and_cli_parity():
    os.environ["SOURCE_DATE_EPOCH"] = "1700000000"
    with tempfile.TemporaryDirectory() as tmp:
        root = Path(tmp)
        in_dir = root / "book"
        in_dir.mkdir()
        (in_dir / "01.md").write_text("# Chapter One\n\nHello *Python*.\n", encoding="utf-8")

        py_out = root / "py.epub"
        summary = wdconv.convert(
            in_dir,
            py_out,
            title="Parity Book",
            authors=["Author"],
            toc=True,
        )
        assert summary.chapters == 1
        assert py_out.read_bytes()[:4] == b"PK\x03\x04"

        # Match Rust CLI byte-for-byte when target/release/wdconv or target/debug/wdconv is present
        repo_root = Path(__file__).resolve().parents[3]
        for cand in [
            repo_root / "target" / "release" / ("wdconv.exe" if os.name == "nt" else "wdconv"),
            repo_root / "target" / "debug" / ("wdconv.exe" if os.name == "nt" else "wdconv"),
        ]:
            if cand.is_file():
                cli_out = root / "cli.epub"
                subprocess.run(
                    [
                        str(cand),
                        "--v2",
                        str(in_dir),
                        "--title",
                        "Parity Book",
                        "--author",
                        "Author",
                        "--output",
                        str(cli_out),
                    ],
                    check=True,
                )
                assert py_out.read_bytes() == cli_out.read_bytes()
                break


def test_convert_bytes_epub_docx_latex():
    os.environ["SOURCE_DATE_EPOCH"] = "1700000000"
    md = "# In-Memory\n\nBody text.\n"

    epub = wdconv.convert_bytes(md, "markdown", "epub", title="Mem", authors=["A"])
    assert epub[:4] == b"PK\x03\x04"

    docx = wdconv.convert_bytes(md.encode("utf-8"), "markdown", "docx", title="Mem", authors=["A"])
    assert docx[:4] == b"PK\x03\x04"

    latex = wdconv.convert_bytes(md, "markdown", "latex", title="Mem", authors=["A"])
    assert b"In-Memory" in latex


def test_invalid_inputs_raise_wdconv_error():
    with pytest.raises(wdconv.WdconvError):
        wdconv.convert("/nonexistent/path/for/wdconv", "/tmp/out.epub")

    with pytest.raises(wdconv.WdconvError):
        wdconv.convert_bytes(b"hi", "markdown", "unknown_format_xyz")
