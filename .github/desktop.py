"""Build and check temporary desktop archives. Python 3 standard library only."""

import gzip
import hashlib
import io
import json
from pathlib import Path, PurePosixPath
import stat
import tarfile
import zipfile


VERSION = "0.1.0"
TARGETS = {
    "x86_64-unknown-linux-gnu": "tar.gz",
    "aarch64-unknown-linux-gnu": "tar.gz",
    "x86_64-apple-darwin": "tar.gz",
    "aarch64-apple-darwin": "tar.gz",
    "x86_64-pc-windows-msvc": "zip",
    "aarch64-pc-windows-msvc": "zip",
}
ROOT = Path(__file__).resolve().parent.parent


def require(condition, message):
    if not condition:
        raise ValueError(message)


def sha256(data):
    return hashlib.sha256(data).hexdigest()


def json_bytes(value):
    return (json.dumps(value, indent=2, sort_keys=True) + "\n").encode()


def safe_name(name):
    require(isinstance(name, str) and name and "\\" not in name and ":" not in name,
            "unsafe member name")
    parts = PurePosixPath(name).parts
    require(not name.startswith("/") and all(p not in ("", ".", "..") for p in name.split("/")),
            "unsafe member path")
    require(str(PurePosixPath(*parts)) == name, "noncanonical member path")
    return name


def archive_name(target):
    require(target in TARGETS, "unsupported desktop target")
    return f"rtklib2-{VERSION}-{target}.{TARGETS[target]}"


def make_archive(destination, payload, modes):
    require(set(payload) == set(modes) and payload, "archive file set differs")
    for name in payload:
        safe_name(name)
        require(modes[name] in (0o644, 0o755), "wrong payload mode")
    if destination.suffix == ".zip":
        with zipfile.ZipFile(destination, "w", zipfile.ZIP_DEFLATED) as archive:
            for name, data in sorted(payload.items()):
                info = zipfile.ZipInfo(name, (1980, 1, 1, 0, 0, 0))
                info.create_system = 3
                info.external_attr = (stat.S_IFREG | modes[name]) << 16
                archive.writestr(info, data, compress_type=zipfile.ZIP_DEFLATED)
    else:
        with destination.open("wb") as raw, gzip.GzipFile(fileobj=raw, mode="wb", mtime=0) as zipped:
            with tarfile.open(fileobj=zipped, mode="w", format=tarfile.USTAR_FORMAT) as archive:
                for name, data in sorted(payload.items()):
                    info = tarfile.TarInfo(name)
                    info.size, info.mode = len(data), modes[name]
                    archive.addfile(info, io.BytesIO(data))


def read_archive(source, payload, modes):
    """Check actual members before writing or starting any file."""
    seen = {}

    def accept(name, size, mode, regular, read):
        safe_name(name)
        require(name not in seen and name in payload, "duplicate or unexpected member")
        require(regular and mode == modes[name], "nonregular member or wrong mode")
        require(size == len(payload[name]), "member size differs")
        data = read()
        require(data == payload[name], "member bytes differ")
        seen[name] = data

    if source.suffix == ".zip":
        with zipfile.ZipFile(source) as archive:
            for member in archive.infolist():
                bits = member.external_attr >> 16
                accept(member.filename, member.file_size, stat.S_IMODE(bits), stat.S_ISREG(bits),
                       lambda: archive.read(member))
    else:
        with tarfile.open(source, "r:gz") as archive:
            for member in archive:
                accept(member.name, member.size, member.mode, member.isreg(),
                       lambda: archive.extractfile(member).read())
    require(set(seen) == set(payload), "missing archive member")
    return seen
