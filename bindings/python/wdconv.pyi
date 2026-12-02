from os import PathLike
from typing import Optional, Sequence, Union

class WdconvError(RuntimeError):
    """Raised when wdconv encounters a configuration, I/O, or conversion error."""
    ...

class ConvertSummary:
    chapters: int
    assets: int
    bytes: int
    warnings: int

def convert(
    input_path: Union[str, PathLike[str]],
    output_path: Union[str, PathLike[str]],
    *,
    title: Optional[str] = None,
    authors: Optional[Sequence[str]] = None,
    format: Optional[str] = None,
    language: Optional[str] = None,
    raw: Optional[str] = None,
    toc: bool = True,
    jobs: Optional[int] = None,
) -> ConvertSummary: ...

def convert_bytes(
    data: Union[bytes, str],
    input_format: str,
    output_format: str,
    *,
    title: Optional[str] = None,
    authors: Optional[Sequence[str]] = None,
    language: Optional[str] = None,
    raw: Optional[str] = None,
    toc: bool = True,
    jobs: Optional[int] = None,
) -> bytes: ...
