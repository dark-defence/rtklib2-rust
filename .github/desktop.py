"""Build and check temporary desktop archives. Python 3 standard library only."""

import gzip
import hashlib
import io
import json
import os
from pathlib import Path, PurePosixPath
import stat
import struct
import subprocess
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


def allowed(event, repository, enabled, fuzz_seconds, toolchain):
    return (event == "workflow_dispatch" and repository == "dark-defence/rtklib2-rust"
            and enabled is True and fuzz_seconds == "0" and toolchain == "stable")


def executable_header(data, target):
    """ELF64 header, Mach-O mach_header_64, or Microsoft PE32+ image header."""
    require(target in TARGETS and len(data) >= 64, "short executable or wrong target")
    arm = target.startswith("aarch64-")
    if "linux" in target:
        # ELF(5): EI_CLASS=2, EI_DATA=1, e_type at 16, e_machine at 18.
        require(data[:7] == b"\x7fELF\x02\x01\x01", "not little-endian ELF64")
        kind, machine = struct.unpack_from("<HH", data, 16)
        require(kind in (2, 3) and machine == (183 if arm else 62), "wrong ELF machine")
        return "ELF64"
    if "apple" in target:
        # XNU mach-o/loader.h and mach/machine.h: MH_MAGIC_64 and MH_EXECUTE.
        magic, machine, _, kind = struct.unpack_from("<IIII", data)
        require(magic == 0xFEEDFACF and kind == 2, "not Mach-O executable")
        require(machine == (0x0100000C if arm else 0x01000007), "wrong Mach-O machine")
        return "Mach-O64"
    # Microsoft PE format: DOS e_lfanew at 0x3c, then PE signature and COFF header.
    offset = struct.unpack_from("<I", data, 0x3C)[0]
    require(data[:2] == b"MZ" and 64 <= offset <= len(data) - 26, "bad PE offset")
    require(data[offset:offset + 4] == b"PE\0\0", "bad PE signature")
    machine = struct.unpack_from("<H", data, offset + 4)[0]
    flags, magic = struct.unpack_from("<HH", data, offset + 22)
    require(machine == (0xAA64 if arm else 0x8664), "wrong PE machine")
    require(flags & 2 and not flags & 0x2000 and magic == 0x20B, "not PE32+ executable")
    return "PE32+"


def command(args, cwd=ROOT, timeout=3600, env=None):
    result = subprocess.run(args, cwd=cwd, env=env, capture_output=True, timeout=timeout)
    require(result.returncode == 0, f"command failed: {Path(args[0]).name}")
    return result


def check_startup(folder, target):
    suffix = ".exe" if TARGETS[target] == "zip" else ""
    cli, gui = folder / ("rtklib2" + suffix), folder / ("rtklib2-gui" + suffix)
    checks = [(cli, ["--version"], f"rtklib2 {VERSION}", True),
              (gui, ["--version"], f"rtklib2-gui {VERSION}", True),
              (cli, ["-h"], "usage: rtklib2 <command>", False),
              (cli, ["convbin", "-h"], "usage:", False),
              (cli, ["str2str", "-h"], "usage:", False)]
    for program, args, expected, exact in checks:
        result = command([str(program), *args], cwd=folder, timeout=30)
        text = (result.stdout + result.stderr).decode("utf-8").strip()
        require(text == expected if exact else expected in text, "wrong program entry output")
    return [f"{program.name} {' '.join(args)}" for program, args, _, _ in checks]
