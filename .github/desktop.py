"""Build and check temporary desktop archives. Python 3 standard library only."""

import gzip
import argparse
import copy
from collections import Counter
from datetime import datetime, timedelta, timezone
import hashlib
import io
import json
import os
from pathlib import Path, PurePosixPath
import re
import shutil
import stat
import struct
import subprocess
import tempfile
import tarfile
import time
import tomllib
import urllib.error
import urllib.request
import xml.etree.ElementTree as ET
import zipfile


VERSION = "0.3.0"
TARGETS = {
    "x86_64-unknown-linux-gnu": "tar.gz",
    "aarch64-unknown-linux-gnu": "tar.gz",
    "x86_64-apple-darwin": "tar.gz",
    "aarch64-apple-darwin": "tar.gz",
    "x86_64-pc-windows-msvc": "zip",
    "aarch64-pc-windows-msvc": "zip",
}
ROOT = Path(__file__).resolve().parent.parent
# File layouts: ELF(5), XNU mach-o/loader.h and Microsoft's PE format.
ELF_HEADER = struct.Struct("<16sHHIQQQIHHHHHH")
ELF_PROGRAM_HEADER = struct.Struct("<IIQQQQQQ")
ELF_DYNAMIC_ENTRY = struct.Struct("<QQ")
# Version needs: glibc elf/elf.h, DT_VERNEED, DT_VERNEEDNUM, Elf64_Verneed and
# Elf64_Vernaux.
DT_VERNEED = 0x6FFFFFFE
DT_VERNEEDNUM = 0x6FFFFFFF
ELF_VERNEED = struct.Struct("<HHIII")
ELF_VERNAUX = struct.Struct("<IHHII")
# glibc of Ubuntu 22.04, the oldest Linux that the archives support.
GLIBC_LIMIT = (2, 35)
MACH_HEADER = struct.Struct("<IIIIIIII")
MACH_LOAD_COMMAND = struct.Struct("<II")
PE_HEADER_OFFSET = 0x3C
# Microsoft PE format: field Subsystem of the optional header, and its values.
PE_SUBSYSTEM_OFFSET = 68
PE_SUBSYSTEM_GUI = 2
PE_SUBSYSTEM_CONSOLE = 3
# Starts of the DLL names of the Microsoft C runtime, in lower case.
PE_RUNTIME_DLLS = ("vcruntime", "msvcp", "api-ms-win-crt-")
PE_SIGNATURE_SIZE = 4
COFF_HEADER = struct.Struct("<HHIIIHH")
PE_IMPORT_RVA_OFFSET = 120
PE_DATA_DIRECTORY_SIZE = 8
PE_SECTION_SIZE = 40
PE_SECTION_DATA_OFFSET = 8
PE_IMPORT_DESCRIPTOR = struct.Struct("<IIIII")
MAX_NATIVE_NAME_BYTES = 1024
BUILD_TIMEOUT_SECONDS = 3600
STARTUP_TIMEOUT_SECONDS = 30
# Each archive build fetches its notice texts from one server, and that server can
# answer once that it is busy. A text is asked for again after each of these waits.
NOTICE_RETRY_WAITS_SECONDS = (5, 15, 45, 90)
# HTTP status codes: too many requests (RFC 6585, section 4) and the first of the
# server errors (RFC 9110, section 15.6).
HTTP_TOO_MANY_REQUESTS = 429
HTTP_SERVER_ERRORS = 500
BLUR_INTERFACES = {"org_kde_kwin_blur", "org_kde_kwin_blur_manager"}
# wayland-scanner 0.31.11 c_interfaces.rs:39-112 and protocol.rs:55-59,
# applied only to the pinned blur.xml requests with named object arguments.
BLUR_GENERATED_NAMES = {
    "org_kde_kwin_blur_manager_interface", "org_kde_kwin_blur_manager_requests",
    "org_kde_kwin_blur_manager_requests_create_types", "org_kde_kwin_blur_manager_requests_unset_types",
    "org_kde_kwin_blur_interface", "org_kde_kwin_blur_requests", "org_kde_kwin_blur_requests_set_region_types",
}
HPND_PACKAGES = {
    "wayland-protocols@0.32.13": ("23d0c813de3daa2ed6520af85a3bd49b0e722a3078506899aa9686fea58dc4b6", 5),
    "wayland-protocols-wlr@0.3.12": ("eb04e52f7836d7c7976c78ca0250d61e33873c34156a2a1fc9474828ec268234", 6),
}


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
            require(not archive.comment, "unexpected ZIP comment")
            for member in archive.infolist():
                require(member.create_system == 3 and not member.extra and not member.comment
                        and member.date_time == (1980, 1, 1, 0, 0, 0), "unexpected ZIP metadata")
                bits = member.external_attr >> 16
                accept(member.filename, member.file_size, stat.S_IMODE(bits), stat.S_ISREG(bits),
                       lambda: archive.read(member))
    else:
        with tarfile.open(source, "r:gz") as archive:
            for member in archive:
                require(not member.pax_headers and not member.uid and not member.gid and not member.mtime
                        and not member.uname and not member.gname, "unexpected tar metadata")
                accept(member.name, member.size, member.mode, member.isreg(),
                       lambda: archive.extractfile(member).read())
    require(set(seen) == set(payload), "missing archive member")
    return seen


def allowed(event, repository, enabled, fuzz_seconds, toolchain):
    return (event == "workflow_dispatch" and repository == "dark-defence/rtklib2-rust"
            and enabled is True and fuzz_seconds == "0" and toolchain == "stable")


def executable_header(data, target):
    """ELF64 header, Mach-O mach_header_64, or Microsoft PE32+ image header."""
    require(target in TARGETS and len(data) >= ELF_HEADER.size, "short executable or wrong target")
    arm = target.startswith("aarch64-")
    if "linux" in target:
        # ELF(5): EI_CLASS=2, EI_DATA=1, e_type at 16, e_machine at 18.
        require(data[:7] == b"\x7fELF\x02\x01\x01", "not little-endian ELF64")
        _, kind, machine, *_ = ELF_HEADER.unpack_from(data)
        require(kind in (2, 3) and machine == (183 if arm else 62), "wrong ELF machine")
        return "ELF64"
    if "apple" in target:
        # XNU mach-o/loader.h and mach/machine.h: MH_MAGIC_64 and MH_EXECUTE.
        magic, machine, _, kind, *_ = MACH_HEADER.unpack_from(data)
        require(magic == 0xFEEDFACF and kind == 2, "not Mach-O executable")
        require(machine == (0x0100000C if arm else 0x01000007), "wrong Mach-O machine")
        return "Mach-O64"
    # Microsoft PE format: DOS e_lfanew at 0x3c, then PE signature and COFF header.
    offset = struct.unpack_from("<I", data, PE_HEADER_OFFSET)[0]
    require(data[:2] == b"MZ" and ELF_HEADER.size <= offset <= len(data) - PE_SIGNATURE_SIZE - COFF_HEADER.size - 2,
            "bad PE offset")
    require(data[offset:offset + PE_SIGNATURE_SIZE] == b"PE\0\0", "bad PE signature")
    machine, _, _, _, _, optional_size, flags = COFF_HEADER.unpack_from(data, offset + PE_SIGNATURE_SIZE)
    require(optional_size >= PE_IMPORT_RVA_OFFSET + PE_DATA_DIRECTORY_SIZE
            and offset + PE_SIGNATURE_SIZE + COFF_HEADER.size + optional_size <= len(data), "short PE optional header")
    magic = struct.unpack_from("<H", data, offset + PE_SIGNATURE_SIZE + COFF_HEADER.size)[0]
    require(machine == (0xAA64 if arm else 0x8664), "wrong PE machine")
    require(flags & 2 and not flags & 0x2000 and magic == 0x20B, "not PE32+ executable")
    return "PE32+"


def native_name(data, offset):
    require(0 <= offset < len(data), "native import offset outside program")
    end = data.find(b"\0", offset, offset + MAX_NATIVE_NAME_BYTES)
    require(end >= offset, "native import name is not terminated")
    name = data[offset:end].decode("ascii")
    require(name and "\\" not in name, "invalid native import name")
    return PurePosixPath(name).name


def elf_file_offset(loads, address, what):
    """File offset of an address, through the PT_LOAD segment that holds it."""
    found = [h for h in loads if h[3] <= address < h[3] + h[5]]
    require(len(found) == 1, f"bad ELF {what} address")
    return found[0][2] + address - found[0][3]


def elf_value(tags, tag, what):
    values = [value for kind, value in tags if kind == tag]
    require(len(values) == 1, f"missing ELF {what}")
    return values[0]


def elf_dynamic(data):
    """PT_LOAD headers, dynamic table entries and string table offset of ELF64."""
    _, _, _, _, _, offset, _, _, _, size, count, *_ = ELF_HEADER.unpack_from(data)
    require(size >= ELF_PROGRAM_HEADER.size and offset + size * count <= len(data), "bad ELF program headers")
    headers = [ELF_PROGRAM_HEADER.unpack_from(data, offset + size * i) for i in range(count)]
    dynamic = [header for header in headers if header[0] == 2]
    require(len(dynamic) == 1, "missing ELF dynamic table")
    header = dynamic[0]
    tags = []
    for offset in range(header[2], header[2] + header[5], ELF_DYNAMIC_ENTRY.size):
        tag = ELF_DYNAMIC_ENTRY.unpack_from(data, offset)
        if tag[0] == 0:
            break
        tags.append(tag)
    loads = [h for h in headers if h[0] == 1]
    strings = elf_file_offset(loads, elf_value(tags, 5, "dynamic strings"), "dynamic string")
    return loads, tags, strings


def glibc_version(data):
    """Highest glibc version an ELF64 program needs, refused above the limit."""
    loads, tags, strings = elf_dynamic(data)
    offset = elf_file_offset(loads, elf_value(tags, DT_VERNEED, "version needs"), "version need")
    found = []
    for _ in range(elf_value(tags, DT_VERNEEDNUM, "version need count")):
        version, count, _, first, following = ELF_VERNEED.unpack_from(data, offset)
        require(version == 1, "unknown ELF version need record")
        entry = offset + first
        for _ in range(count):
            # Weak needs count too: one linker marks some weak, another does not.
            _, _, _, name_offset, next_entry = ELF_VERNAUX.unpack_from(data, entry)
            name = native_name(data, strings + name_offset)
            if name.startswith("GLIBC_"):
                match = re.fullmatch(r"GLIBC_(\d+(?:\.\d+){1,2})", name)
                require(match, f"unknown glibc version name: {name}")
                found.append((tuple(map(int, match[1].split("."))), match[1]))
            entry += next_entry
        offset += following
    require(found, "no GLIBC version need")
    number, text = max(found)
    limit = ".".join(map(str, GLIBC_LIMIT))
    require(number <= GLIBC_LIMIT, f"program needs glibc {text}, above the limit {limit}")
    return text


def native_libraries(data, target):
    """Read direct native imports using the executable formats named above."""
    names = []
    if "apple" in target:
        _, _, _, _, count, *_ = MACH_HEADER.unpack_from(data)
        offset = MACH_HEADER.size
        for _ in range(count):
            kind, size = MACH_LOAD_COMMAND.unpack_from(data, offset)
            require(size >= MACH_LOAD_COMMAND.size and offset + size <= len(data), "bad Mach-O load command")
            if kind in (0xC, 0x80000018, 0x8000001F, 0x20, 0x80000023):
                names.append(native_name(data, offset + struct.unpack_from("<I", data, offset + MACH_LOAD_COMMAND.size)[0]))
            offset += size
    elif "linux" in target:
        _, tags, strings = elf_dynamic(data)
        names = [native_name(data, strings + value) for kind, value in tags if kind == 1]
    else:
        pe = struct.unpack_from("<I", data, PE_HEADER_OFFSET)[0]
        _, count, _, _, _, optional_size, _ = COFF_HEADER.unpack_from(data, pe + PE_SIGNATURE_SIZE)
        optional = pe + PE_SIGNATURE_SIZE + COFF_HEADER.size
        sections = [struct.unpack_from("<IIII", data, optional + optional_size + PE_SECTION_SIZE * i + PE_SECTION_DATA_OFFSET)
                    for i in range(count)]

        def file_offset(rva):
            candidates = [s for s in sections if s[1] <= rva < s[1] + s[2]]
            require(len(candidates) == 1, "bad PE import address")
            return candidates[0][3] + rva - candidates[0][1]

        rva = struct.unpack_from("<I", data, optional + PE_IMPORT_RVA_OFFSET)[0]
        if rva:
            offset = file_offset(rva)
            while True:
                item = PE_IMPORT_DESCRIPTOR.unpack_from(data, offset)
                if not any(item):
                    break
                names.append(native_name(data, file_offset(item[3])))
                offset += PE_IMPORT_DESCRIPTOR.size
    require(names and len(names) == len(set(names)), "missing or duplicate native imports")
    return sorted(names)


def command(args, cwd=ROOT, timeout=BUILD_TIMEOUT_SECONDS, env=None):
    result = subprocess.run(args, cwd=cwd, env=env, capture_output=True, timeout=timeout)
    require(result.returncode == 0, f"command failed: {Path(args[0]).name}")
    return result


def check_startup(folder, target):
    suffix = ".exe" if TARGETS[target] == "zip" else ""
    cli, gui = folder / ("rtklib2" + suffix), folder / ("rtklib2-gui" + suffix)
    checks = [(cli, ["--version"], f"rtklib2 {VERSION}\n", True),
              (gui, ["--version"], f"rtklib2-gui {VERSION}\n", True),
              (cli, ["-h"], "\n usage: rtklib2 <command> [options]\n", False),
              (cli, ["convbin", "-h"], "\n Synopsis\n\n rtklib2 convbin [option ...] file\n", False),
              (cli, ["str2str", "-h"],
               "\n usage: rtklib2 str2str [-in stream] [-out stream [-out stream...]] [options]\n", False),
              (cli, ["rnx2rtkp", "-h"], "\n usage: rtklib2 rnx2rtkp [option]... file file [...]\n", False)]
    for program, args, expected, exact in checks:
        result = command([str(program), *args], cwd=folder, timeout=STARTUP_TIMEOUT_SECONDS)
        stdout, stderr = (data.replace(b"\r\n", b"\n").decode("utf-8") for data in (result.stdout, result.stderr))
        text, other = (stdout, stderr) if program == gui else (stderr, stdout)
        matches = text == expected if exact else text.startswith(expected) and text.endswith("\n")
        require(matches and not other,
                f"wrong program entry output: {program.name} {' '.join(args)}")
    return [f"{program.name} {' '.join(args)}" for program, args, _, _ in checks]


REGISTRY = "registry+https://github.com/rust-lang/crates.io-index"


def checked(data, pin):
    require(len(data) == pin["bytes"] and sha256(data) == pin["sha256"], "notice digest differs")
    return data


def regular_bytes(file):
    require(stat.S_ISREG(file.lstat().st_mode), "input is not a regular file")
    return file.read_bytes()


def package_material(package, pin, checksums, source_root=None):
    """Match selected source bytes to their locked registry archive."""
    key = f"{package['name']}@{package['version']}"
    require(package["source"] == REGISTRY and key == pin["package"], "wrong package identity")
    require(package["license"] == pin["license"], "package license differs")
    require(checksums.get((package["name"], package["version"], REGISTRY)) == pin["checksum"],
            "package lock checksum differs")
    root = Path(package["manifest_path"]).parent
    require(root.parent.parent.name == "src", "unsupported registry source layout")
    cache = root.parent.parent.parent / "cache" / root.parent.name
    source = regular_bytes(cache / f"{package['name']}-{package['version']}.crate")
    require(sha256(source) == pin["checksum"], "registry archive digest differs")
    root = source_root or root
    prefix = f"{package['name']}-{package['version']}/"
    records = [{"path": "Cargo.toml", **pin["manifest"]}, *pin["files"]]
    if pin.get("vcs"):
        records.append({"path": ".cargo_vcs_info.json", **pin["vcs"]})
    material = {}
    with tarfile.open(fileobj=io.BytesIO(source), mode="r:gz") as archive:
        names = archive.getnames()
        require(len(names) == len(set(names)), "duplicate registry member")
        expected = {name[len(prefix):] for name in names}
        actual = {file.relative_to(root).as_posix() for file in root.rglob("*") if not file.is_dir()}
        require(actual - {".cargo-ok", ".cargo-checksum.json"} == expected, "registry source set differs")
        for member in archive:
            require(member.name.startswith(prefix) and member.isreg(), "unsafe registry member")
            relative = safe_name(member.name[len(prefix):])
            require(archive.extractfile(member).read() == regular_bytes(root / relative),
                    "installed source bytes differ")
        for record in records:
            name = prefix + safe_name(record["path"])
            require(names.count(name) == 1, "missing or duplicate source member")
            member = archive.getmember(name)
            require(member.isreg(), "source member is not regular")
            data = checked(archive.extractfile(member).read(), record)
            require(data == regular_bytes(root / record["path"]), "installed source bytes differ")
            material[record["path"]] = data
    return material


def font_notices(data):
    """OpenType name table: keep original names, credits, terms and links."""
    count = struct.unpack_from(">H", data, 4)[0]
    tables = [struct.unpack_from(">4sIII", data, 12 + 16 * i) for i in range(count)]
    tables = [table for table in tables if table[0] == b"name"]
    require(len(tables) == 1, "font name table missing")
    _, _, offset, size = tables[0]
    table = data[offset:offset + size]
    format_id, count, strings = struct.unpack_from(">HHH", table)
    require(format_id == 0, "unsupported font name format")
    notices = []
    for i in range(count):
        platform, encoding, language, name, length, offset = struct.unpack_from(">HHHHHH", table, 6 + 12 * i)
        if name in (0, 7, 8, 9, 13, 14):
            raw = table[strings + offset:strings + offset + length]
            require(len(raw) == length, "short font name")
            text = raw.decode("utf-16-be" if platform in (0, 3) else "mac_roman")
            notices.append(dict(name_id=name, platform=platform, encoding=encoding,
                                language=language, text=text))
    return "\n\n".join(f"Name {item['name_id']}, platform {item['platform']}, encoding {item['encoding']}, "
                       f"language {item['language']}:\n{item['text']}" for item in notices).encode()


class NoRedirect(urllib.request.HTTPRedirectHandler):
    def redirect_request(self, *args, **kwargs):
        raise ValueError("unexpected notice redirect")


def fetch_notice(url, limit):
    """At most `limit` bytes of a notice text. A busy server, a connection that
    fails and a timeout are asked again. Any other end is final, also a text that
    stops early."""
    opener = urllib.request.build_opener(NoRedirect())
    for wait in (*NOTICE_RETRY_WAITS_SECONDS, None):
        try:
            with opener.open(url, timeout=30) as response:
                require(response.url == url, "notice origin differs")
                return response.read(limit)
        except OSError as error:
            final = (isinstance(error, urllib.error.HTTPError)
                     and error.code != HTTP_TOO_MANY_REQUESTS
                     and error.code < HTTP_SERVER_ERRORS)
            if final or wait is None:
                raise
            print(f"notice text: {error}; asked again in {wait} s", flush=True)
        time.sleep(wait)


def upstream_notice(pin, cache, offline=False):
    # URLs come only from the checked-in catalog, never from a crate manifest.
    require(re.fullmatch(r"https://raw\.githubusercontent\.com/[A-Za-z0-9_-]+/"
                         r"[A-Za-z0-9_-]+/[a-f0-9]{40}/LICENSE[.A-Za-z0-9_-]*", pin["url"]),
            "unapproved notice URL")
    require(re.fullmatch(r"[a-f0-9]{64}", pin["sha256"]), "unsafe notice cache name")
    file = cache / pin["sha256"]
    if file.exists():
        data = checked(regular_bytes(file), pin)
    else:
        require(not offline, "offline notice text is not cached")
        data = checked(fetch_notice(pin["url"], pin["bytes"] + 1), pin)
    blob = hashlib.sha1(b"blob " + str(len(data)).encode() + b"\0" + data).hexdigest()
    require(blob == pin["git_blob"], "upstream Git blob differs")
    if not file.exists():
        file.write_bytes(data)
    return data


def protocol_observations(build, catalog, target, stage):
    """Count verified source identifiers in bytes; this does not prove code use."""
    require(stage in ("original-before-notices", "relinked-before-acceptance"), "unknown protocol scan stage")
    require(target in ("x86_64-unknown-linux-gnu", "aarch64-unknown-linux-gnu"), "wrong protocol scan target")
    data = build["data"]
    header = executable_header(data, target)
    rows, catalog_names = [], set()
    # Source labels for display only. This table grants no permissions.
    classes = {"MIT", "BSD-3-Clause", "HPND-sell-variant", "LGPL-2.1-or-later", "MIT-CMU", "unknown"}
    for key, material in sorted(build["material"].items()):
        require(key in catalog["packages"], "unknown protocol source package")
        pin = catalog["packages"][key]
        require(pin["package"] == key and re.fullmatch(r"[-A-Za-z0-9_.+]+@[-A-Za-z0-9_.+]+", key),
                "wrong protocol package identity")
        require(re.fullmatch(r"[a-f0-9]{64}", pin["checksum"]), "wrong protocol package checksum")
        allowed = {record["path"] for record in pin["files"]}
        allowed |= {"Cargo.toml"} if pin.get("manifest") else set()
        allowed |= {".cargo_vcs_info.json"} if pin.get("vcs") else set()
        require(set(material) <= allowed, "unknown protocol source member")
        for record in sorted(pin["files"], key=lambda value: value["path"]):
            if record["kind"] != "protocol":
                continue
            name = safe_name(record["path"])
            require(record["license"] in classes, "unknown protocol source class")
            require(name in material, "missing protocol source member")
            source = checked(material[name], record)
            xml = ET.fromstring(source)
            require(xml.tag == "protocol", "wrong protocol source root")
            interfaces = []
            for item in xml.findall("interface"):
                identifier = item.attrib.get("name", "")
                require(re.fullmatch(r"[A-Za-z_][A-Za-z0-9_]*", identifier), "unsafe protocol source identifier")
                encoded = identifier.encode()
                catalog_names.add(encoded)
                interfaces.append(dict(name=identifier, utf8_count=data.count(encoded),
                                       nul_count=data.count(encoded + b"\0")))
            copyright = (xml.findtext("copyright") or "").encode()
            rows.append(dict(package=key, registry_sha256=pin["checksum"], path=name,
                             license=record["license"], xml_bytes=len(source), xml_sha256=sha256(source),
                             copyright_bytes=len(copyright), copyright_sha256=sha256(copyright),
                             interfaces=interfaces))
    found = Counter(name[:-1] for name in re.findall(rb"(?:org_kde_|kde_)[a-z0-9_]+\0", data))
    known = sorted(name for name in found if name in catalog_names)
    expected = {b"org_kde_kwin_blur", b"org_kde_kwin_blur_manager"}
    unknown = sorted((dict(sha256=sha256(name), bytes=len(name), count=count)
                      for name, count in found.items() if name not in catalog_names), key=lambda value: value["sha256"])
    # Unknown byte strings never reach logs. Keep bounded counts and hashes only.
    max_unknown_fingerprints = 32
    kde = dict(catalog_matches=[name.decode() for name in known],
               unexpected_catalog_matches=[name.decode() for name in known if name not in expected],
               missing_expected=[name.decode() for name in sorted(expected - found.keys())],
               unknown_distinct=len(unknown), unknown_occurrences=sum(item["count"] for item in unknown),
               unknown_fingerprints=unknown[:max_unknown_fingerprints],
               omitted_fingerprints=max(0, len(unknown) - max_unknown_fingerprints))
    return dict(stage=stage, target=target, header=header, program_bytes=len(data), program_sha256=sha256(data),
                catalog_data_sha256=sha256(json_bytes(catalog)), protocols=rows, kde=kde)


def emit_protocol_diagnostics(build, catalog, target, stage):
    result = protocol_observations(build, catalog, target, stage)
    summary = {key: value for key, value in result.items() if key != "protocols"}
    summary.update(diagnostic="protocol-summary", protocol_count=len(result["protocols"]),
                   scope="Exact identifier byte matches. These do not prove linked code use.")
    print(json.dumps(summary, sort_keys=True), flush=True)
    for row in result["protocols"]:
        print(json.dumps(dict(diagnostic="protocol-source", stage=stage, target=target, **row), sort_keys=True), flush=True)
    return result


def hpnd_protocol_inventory(pin, catalog, target, program):
    if not (target in ("x86_64-unknown-linux-gnu", "aarch64-unknown-linux-gnu")
            and program == "rtklib2-gui" and pin["package"] in HPND_PACKAGES):
        return {}
    checksum, count = HPND_PACKAGES[pin["package"]]
    require(pin == catalog["packages"][pin["package"]] and pin["checksum"] == checksum,
            "HPND source identity differs")
    records = {record["path"]: record for record in pin["files"]
               if record["kind"] == "protocol" and record["license"] == "HPND-sell-variant"}
    require(len(records) == count, "HPND source inventory differs")
    return records


def dependency_notices(package, pin, material, features, gui, catalog, cache, target=None, program=None, offline=False):
    payload, sources, assets, protocols, source_notices = {}, [], [], [], []
    hpnd_inventory = hpnd_protocol_inventory(pin, catalog, target, program)
    require(hpnd_inventory.keys() <= material.keys(), "missing required HPND source notice")
    terms = [record for record in pin["files"] if record["kind"] == "blur-terms"]
    if pin["package"] == "wayland-protocols-plasma@0.3.12":
        require(len(terms) == 1 and terms[0]["bytes"] == 25906, "missing KDE blur terms")
        checked(material[terms[0]["path"]], terms[0])

    def add(data, origin, destination=None, purpose="source notice"):
        require(data.strip(), "empty required notice")
        destination = destination or f"notices/{sha256(data)}.txt"
        payload[destination] = data
        sources.append(dict(origin=origin, file=destination, bytes=len(data), sha256=sha256(data), purpose=purpose))

    for key in pin["upstream"]:
        upstream = catalog["upstream"][key]
        purpose = "package license"
        if key.startswith("AccessKit/") and not pin["package"].startswith("accesskit"):
            purpose = "full MIT terms for package license guide or manifest"
        if key.startswith("rust-windowing/gl-rs/"):
            purpose = "full Apache-2.0 terms"
        add(upstream_notice(upstream, cache, offline), upstream["url"], purpose=purpose)
    blur = False
    for record in pin["files"]:
        if record.get("feature") and record["feature"] not in features:
            if record["kind"] == "font":
                require(material[record["path"]] not in gui, "unexpected optional font bytes")
            continue
        name, kind = record["path"], record["kind"]
        data = material[name]
        origin = f"{pin['package']}/{name}"
        if kind == "notice":
            add(data, origin)
        elif kind in ("copyright", "notice-lines"):
            lines = data.splitlines(keepends=True)
            add(b"".join(lines[n - 1] for n in record["lines"]), origin)
        elif kind in ("asset", "font", "native-import"):
            assets.append(dict(path=name, kind=kind, bytes=len(data), sha256=sha256(data)))
            if kind in ("asset", "font"):
                assets[-1]["present_verbatim"] = data in gui
            if kind == "font":
                require(data in gui, "missing embedded default font")
                notice = font_notices(data)
                require(sha256(notice) == record["notice_sha256"], "font notice differs")
                if notice:
                    add(notice, origin + " name table")
                else:
                    require(name == "fonts/egui-icons.ttf" and "fonts/egui-icons.txt" in material,
                            "font credits missing")
                    assets[-1]["notice"] = "fonts/egui-icons.txt"
        elif kind == "protocol":
            hpnd = name in hpnd_inventory
            if hpnd:
                data = checked(data, hpnd_inventory[name])
            xml = ET.fromstring(data)
            reached = [item.attrib["name"] for item in xml.findall("interface")
                       if item.attrib["name"].encode() + b"\0" in gui]
            if not reached and not hpnd:
                continue
            linux_gui = (target in ("x86_64-unknown-linux-gnu", "aarch64-unknown-linux-gnu")
                         and program == "rtklib2-gui")
            is_blur = (pin["package"] == "wayland-protocols-plasma@0.3.12"
                       and name == "plasma-wayland-protocols/src/protocols/blur.xml"
                       and record["sha256"] == "a8a8aaf9f9284d55960b0ca628469cd7c06646a5d69c5362a03a525f0ea773b7"
                       and linux_gui)
            copyright = xml.findtext("copyright") or ""
            if hpnd:
                require("Permission" in copyright, "missing protocol permission text")
                body = " ".join(copyright[copyright.index("Permission"):].split()).encode()
                require(sha256(body) == "3067aa9f9adb85684bbad1d5963eacc6404f158212a788996dbeab3863cc8cf5",
                        "unexpected protocol permission text")
            require(record["license"] in ("MIT", "BSD-3-Clause") or is_blur or hpnd,
                    "unapproved reached protocol terms")
            add(copyright.encode(), origin + " copyright",
                purpose="conservative protocol source notice" if hpnd else "source notice")
            if hpnd:
                source_notices.append(dict(path=name, license=record["license"], bytes=len(data), sha256=sha256(data),
                                           copyright_bytes=len(copyright.encode()), copyright_sha256=sha256(copyright.encode())))
            if reached:
                protocols.append(dict(path=name, interfaces=reached, license=record["license"],
                                      bytes=len(data), sha256=sha256(data)))
            if is_blur:
                require(set(reached) == {"org_kde_kwin_blur", "org_kde_kwin_blur_manager"},
                        "missing KDE blur interface")
                add(data, pin["blur_source"], "notices/kde-blur.xml")
                blur = True
    if pin["package"] == "wayland-protocols-plasma@0.3.12":
        require(blur and len(protocols) == 1, "unexpected KDE protocol set")
        record = terms[0]
        add(checked(material[record["path"]], record), f"{pin['package']}/{record['path']}")
    require(sources, "missing package notice")
    return payload, dict(package=pin["package"], source=REGISTRY, checksum=pin["checksum"],
                         license=pin["license"], selected=pin["selected"],
                         notices=sources, assets=assets, protocols=protocols, protocol_source_notices=source_notices)


def build_messages(data, packages, program, target, target_dir):
    compiled, generated, links, executables = {}, [], [], []
    finished = False
    for line in data.splitlines():
        item = json.loads(line)
        reason = item["reason"]
        require(reason in ("compiler-artifact", "compiler-message", "build-script-executed", "build-finished"),
                "unknown Cargo build message")
        if reason == "build-finished":
            finished = item["success"]
            continue
        package = packages[item["package_id"]]
        key = f"{package['name']}@{package['version']}"
        if reason == "compiler-artifact":
            profile = item["profile"]
            require(not profile["test"] and not profile["debug_assertions"], "wrong build profile")
            files = [Path(name) for name in item["filenames"]]
            host = not any(file.is_relative_to(target_dir / target) for file in files)
            record = dict(features=sorted(item["features"]), kinds=item["target"]["kind"],
                          role="host build input" if host else "target input")
            compiled.setdefault(key, []).append(record)
            if package["name"] == program and item["executable"] and item["target"]["kind"] == ["bin"]:
                require(profile["opt_level"] == "3", "wrong release optimization")
                executables.append(Path(item["executable"]))
        elif reason == "build-script-executed":
            for name in item["linked_libs"]:
                require(re.fullmatch(r"[-.A-Za-z0-9_=:,+]+", name), "unexpected native link value")
                links.append(dict(package=key, library=name))
            directory = Path(item["out_dir"])
            require(directory.is_relative_to(target_dir), "generated output outside build folder")
            for file in sorted(directory.rglob("*")):
                if file.is_file():
                    raw = regular_bytes(file)
                    generated.append(dict(package=key, path=file.relative_to(directory).as_posix(),
                                          bytes=len(raw), sha256=sha256(raw)))
    require(finished and len(executables) == 1, "missing selected program or build result")
    executable = executables[0]
    require(executable.parent == target_dir / target / "release", "wrong selected executable path")
    for records in compiled.values():
        records.sort(key=lambda record: json.dumps(record, sort_keys=True))
    return executable, compiled, generated, links


def release_options(program, target):
    if program == "rtklib2-gui" and target in ("x86_64-unknown-linux-gnu", "aarch64-unknown-linux-gnu"):
        return ["--config", "profile.release.lto=true"]
    # The C runtime is linked into the Windows programs, so that they start on a PC
    # with no Visual C++ package.
    if target in ("x86_64-pc-windows-msvc", "aarch64-pc-windows-msvc"):
        return ["--config", f'target.{target}.rustflags=["-C", "target-feature=+crt-static"]']
    return []


def check_windows_program(program, data, libraries, target):
    """A Windows program has the expected kind and needs no C runtime DLL."""
    if "windows" not in target:
        return
    offset = struct.unpack_from("<I", data, PE_HEADER_OFFSET)[0]
    field = offset + PE_SIGNATURE_SIZE + COFF_HEADER.size + PE_SUBSYSTEM_OFFSET
    subsystem = struct.unpack_from("<H", data, field)[0]
    expected = PE_SUBSYSTEM_GUI if program == "rtklib2-gui" else PE_SUBSYSTEM_CONSOLE
    require(subsystem == expected, f"wrong Windows subsystem: {program}")
    needed = [name for name in libraries if name.lower().startswith(PE_RUNTIME_DLLS)]
    require(not needed, f"program needs a C runtime DLL: {', '.join(needed)}")


def linked_packages(base, locked, program, target, packages, cwd=ROOT, env=None):
    """Packages of the metadata that a build of the program for the target uses."""
    tree = command([*base, "tree", *locked, "--target", target, "-p", program, "--edges", "normal,build",
                    "--prefix", "none", "--no-dedupe", "--format", "{p}"], cwd=cwd, env=env).stdout.decode()
    keys = {tuple(line.split()[:2]) for line in tree.splitlines()}
    return [p for p in packages if (p["name"], "v" + p["version"]) in keys]


def build_program(program, binary, target, scratch, catalog, checksums, offline=False, root=ROOT, replacement=None):
    directory = (scratch / program).resolve()
    require(not directory.exists(), "build folder already exists")
    directory.mkdir()
    target_dir = directory / "target"
    env = {**os.environ, "CARGO_TARGET_DIR": str(target_dir)}
    base = ["cargo", "+stable"]
    patch = patch_flags(replacement["root"]) if replacement else []
    locked = ["--locked", *(["--offline"] if offline else [])]
    metadata = json.loads(command([*base, *patch, "metadata", *locked, "--format-version", "1",
                                   "--filter-platform", target], cwd=root, env=env).stdout)
    packages = {p["id"]: p for p in metadata["packages"]}
    inputs = linked_packages([*base, *patch], locked, program, target, packages.values(), cwd=root, env=env)
    material = {}
    for package in inputs:
        key = f"{package['name']}@{package['version']}"
        if replacement and key == "wayland-protocols-plasma@0.3.12":
            require(Path(package["manifest_path"]).parent == replacement["root"], "wrong replacement path")
            material[key] = package_material(replacement["package"], catalog["packages"][key], checksums,
                                             source_root=replacement["root"])
        elif package["source"]:
            require(key in catalog["packages"], "missing pinned package notice")
            material[key] = package_material(package, catalog["packages"][key], checksums)
        else:
            require(package["version"] == VERSION and Path(package["manifest_path"]).is_relative_to(root),
                    "wrong project package identity")
    options = release_options(program, target)
    args = [*base, "build", *patch, *options, *locked, "--release", "--target", target, "-p", program,
            "--bin", binary, "--message-format=json"]
    result = subprocess.run(args, cwd=root, env=env, capture_output=True, timeout=BUILD_TIMEOUT_SECONDS)
    (directory / "cargo.jsonl").write_bytes(result.stdout)
    (directory / "cargo.stderr").write_bytes(result.stderr)
    require(result.returncode == 0, "release program build failed")
    executable, compiled, generated, links = build_messages(result.stdout, packages, program, target, target_dir)
    require(set(compiled) == {f"{p['name']}@{p['version']}" for p in inputs}, "build dependency set differs")
    data = regular_bytes(executable)
    header = executable_header(data, target)
    glibc = {"glibc": glibc_version(data)} if "linux" in target else {}
    libraries = native_libraries(data, target)
    check_windows_program(program, data, libraries, target)
    return dict(data=data, compiled=compiled, generated=generated, links=links, material=material,
                packages={f"{p['name']}@{p['version']}": p for p in inputs}, executable=executable,
                report=dict(package=program, binary=executable.name, bytes=len(data), sha256=sha256(data),
                            header=header, native_libraries=libraries, build_options=options, **glibc))


def patch_flags(directory):
    return ["--config", "patch.crates-io.wayland-protocols-plasma.path=" + json.dumps(directory.as_posix())]


def check_relink_lock(original, changed):
    before, after = tomllib.loads(original.decode()), tomllib.loads(changed.decode())
    expected = copy.deepcopy(before)
    packages = [p for p in expected["package"] if p["name"] == "wayland-protocols-plasma"]
    require(len(packages) == 1 and packages[0]["version"] == "0.3.12", "wrong relink dependency")
    require(packages[0].pop("source") == REGISTRY and packages[0].pop("checksum"), "wrong original relink source")
    require(expected == after, "relink changed more than Plasma source identity")


def replacement_lock(original):
    parts = original.split(b"\n[[package]]\n")
    found = 0
    for i, block in enumerate(parts[1:], 1):
        package = tomllib.loads((b"[[package]]\n" + block).decode())["package"][0]
        if package["name"] == "wayland-protocols-plasma":
            found += 1
            lines = block.splitlines(keepends=True)
            removed = [line for line in lines if line.startswith((b"source = ", b"checksum = "))]
            require(len(removed) == 2, "wrong original Plasma lock block")
            parts[i] = b"".join(line for line in lines if line not in removed)
    require(found == 1, "missing unique Plasma lock block")
    changed = b"\n[[package]]\n".join(parts)
    check_relink_lock(original, changed)
    return changed


def kde_interfaces(data):
    names = {name[:-1].decode() for name in re.findall(rb"(?:org_kde_|kde_)[a-z0-9_]+\0", data)}
    interfaces = names - BLUR_GENERATED_NAMES
    require(interfaces == BLUR_INTERFACES, "unexpected KDE binary interfaces")
    return sorted(interfaces)


def checked_linux_protocols(build, catalog, observation):
    scanner, plasma = "wayland-scanner@0.31.11", "wayland-protocols-plasma@0.3.12"
    pins = {scanner: "338e30461b3a2b67d70eb30a6d89f8e0c93a833e07d2ae89085cd070c4a00ac0",
            plasma: "2b6d8cf1eb2c1c31ed1f5643c88a6e53538129d4af80030c8cabd1f9fa884d91"}
    for key, checksum in pins.items():
        require(key in build["material"] and key in build["compiled"]
                and catalog["packages"][key]["checksum"] == checksum, "unverified blur source identity")
    rows = [row for row in observation["protocols"] if row["package"] == plasma]
    blur = [row for row in rows if row["path"] == "plasma-wayland-protocols/src/protocols/blur.xml"]
    require(len(blur) == 1 and blur[0]["xml_bytes"] == 1005 and blur[0]["xml_sha256"]
            == "a8a8aaf9f9284d55960b0ca628469cd7c06646a5d69c5362a03a525f0ea773b7", "unverified blur XML")
    matched = {item["name"] for row in rows for item in row["interfaces"] if item["nul_count"]}
    require(matched == BLUR_INTERFACES, "unexpected Plasma binary interfaces")
    interfaces = kde_interfaces(build["data"])
    return dict(interfaces=interfaces, generated_names=sorted(name for name in BLUR_GENERATED_NAMES
                if name.encode() + b"\0" in build["data"]), registry_sources=pins,
                blur_xml_sha256=blur[0]["xml_sha256"], stage=observation["stage"])


def clean_relink(scratch, head, target, first, catalog, checksums):
    options = release_options("rtklib2-gui", target)
    require(first["report"]["build_options"] == options, "original Linux GUI build options differ")
    source = scratch / "relink-source"
    command(["git", "clone", "--quiet", "--shared", "--no-checkout", str(ROOT), str(source)])
    command(["git", "checkout", "--quiet", "--detach", head], cwd=source)
    original = regular_bytes(ROOT / "Cargo.lock")
    require(regular_bytes(source / "Cargo.lock") == original, "relink source lock differs")
    package = first["packages"]["wayland-protocols-plasma@0.3.12"]
    dependency = source / "local-deps" / "wayland-protocols-plasma"
    shutil.copytree(Path(package["manifest_path"]).parent, dependency)
    changed = replacement_lock(original)
    (source / "Cargo.lock").write_bytes(changed)
    build = scratch / "relink-build"
    build.mkdir()
    second = build_program("rtklib2-gui", "rtklib2-gui", target, build, catalog, checksums, offline=True,
                           root=source, replacement=dict(root=dependency, package=package))
    require(second["report"]["build_options"] == options, "relink Linux GUI build options differ")
    observation = emit_protocol_diagnostics(second, catalog, target, "relinked-before-acceptance")
    second["report"]["linux_protocols"] = checked_linux_protocols(second, catalog, observation)
    require(second["compiled"] == first["compiled"], "relink build inputs or features differ")
    require(command([str(second["executable"]), "--version"], cwd=source, timeout=STARTUP_TIMEOUT_SECONDS).stdout.strip()
            == f"rtklib2-gui {VERSION}".encode(), "relinked program version differs")
    require(command(["git", "diff", "--name-only", head], cwd=source).stdout.strip() == b"Cargo.lock",
            "relink changed project source")
    interfaces = second["report"]["linux_protocols"]["interfaces"]
    require(interfaces == first["report"]["linux_protocols"]["interfaces"], "relink protocol set differs")
    return dict(source=f"https://github.com/dark-defence/rtklib2-rust/tree/{head}",
                dependency="wayland-protocols-plasma@0.3.12", replacement="same verified source bytes",
                original_lock_sha256=sha256(original), replacement_lock_sha256=sha256(changed),
                original_program_sha256=first["report"]["sha256"], rebuilt_program_sha256=second["report"]["sha256"],
                original_build_options=first["report"]["build_options"], rebuilt_build_options=second["report"]["build_options"],
                interfaces=interfaces, protocols=second["report"]["linux_protocols"],
                startup="rtklib2-gui --version", result="PASS")


def distribute(output, target, report, notices, programs):
    suffix = ".exe" if TARGETS[target] == "zip" else ""
    require(set(programs) == {"rtklib2" + suffix, "rtklib2-gui" + suffix}, "wrong program payload set")
    require(notices and all(value.strip() for value in notices.values()), "missing archive notices")
    payload = {"LICENSE": regular_bytes(ROOT / "LICENSE"), "README.md": regular_bytes(ROOT / "README.md"),
               **programs, **notices, "build.json": json_bytes(report)}
    payload["checksums.sha256"] = "".join(f"{sha256(data)}  {name}\n" for name, data in sorted(payload.items())).encode()
    prefix = f"rtklib2-{VERSION}-{target}"
    modes = {f"{prefix}/{name}": 0o755 if name in programs else 0o644 for name in payload}
    payload = {f"{prefix}/{name}": data for name, data in payload.items()}
    output.mkdir()
    file = output / archive_name(target)
    make_archive(file, payload, modes)
    validated = read_archive(file, payload, modes)
    with tempfile.TemporaryDirectory(prefix="desktop-payload-", dir=output.parent) as folder:
        folder = Path(folder)
        for name, data in validated.items():
            destination = folder / name
            destination.parent.mkdir(parents=True, exist_ok=True)
            destination.write_bytes(data)
            destination.chmod(modes[name])
        startup = check_startup(folder / prefix, target)
    digest = sha256(regular_bytes(file))
    checksum = f"{digest}  {file.name}\n".encode("ascii")
    sidecar = output / (file.name + ".sha256")
    sidecar.write_bytes(checksum)
    require(regular_bytes(sidecar) == checksum, "archive checksum bytes differ")
    verification = dict(version=VERSION, target=target, head=report["head"], compiler=report["compiler"],
                        archive=dict(name=file.name, bytes=file.stat().st_size, sha256=digest),
                        members=[dict(path=name, bytes=len(data), sha256=sha256(data), mode=oct(modes[name]))
                                 for name, data in sorted(payload.items())],
                        startup=startup, relink=report.get("relink"), retention_days=1)
    (output / "verification.json").write_bytes(json_bytes(verification))
    require({p.name for p in output.iterdir()} == {file.name, file.name + ".sha256", "verification.json"},
            "unexpected desktop output file")
    return verification


def rebuild_text(head, release, target):
    options = " ".join(release_options("rtklib2-gui", target))
    return f"""Linux GUI source and relink

Project source: https://github.com/dark-defence/rtklib2-rust/tree/{head}
Project terms: LICENSE in this archive and that source revision.
KDE blur input: notices/kde-blur.xml, unchanged. LGPL-2.1-or-later.
Original attribution and full terms: notices.json and its listed files.
Input origin: https://github.com/KDE/plasma-wayland-protocols/blob/3d8327f5c8727702c5b14730c32d70b30e2ae106/src/protocols/blur.xml
Binding package: wayland-protocols-plasma 0.3.12. All versions: Cargo.lock.
Inspect, change, rebuild and relink this material. Debugging such changes is allowed.

Use a private source checkout. Keep the downloaded program unchanged.
Install Git, Rust, Python 3.11 or newer (as python3) and the native Linux build libraries used by eframe.
Then run in a shell:

git clone https://github.com/dark-defence/rtklib2-rust
cd rtklib2-rust
git checkout --detach {head}
rustup toolchain install {release} --profile minimal
cargo +{release} fetch --locked --target {target}
cargo +{release} build {options} --locked --release --target {target} -p rtklib2-gui --bin rtklib2-gui --message-format=json
cargo +{release} metadata --locked --offline --format-version 1 --filter-platform {target} > metadata.json
python3 - <<'PY'
import json, pathlib, shutil
packages = json.loads(pathlib.Path('metadata.json').read_text())['packages']
package = next(p for p in packages if p['name'] == 'wayland-protocols-plasma' and p['version'] == '0.3.12')
shutil.copytree(pathlib.Path(package['manifest_path']).parent, 'local-deps/wayland-protocols-plasma')
PY

Change local-deps/wayland-protocols-plasma/plasma-wayland-protocols/src/protocols/blur.xml
as needed. Keep its original terms and mark your changes.
The next step removes only that package's registry source and checksum from the
private lock file. No dependency resolver runs without --locked. Review its diff:

python3 - <<'PY'
import pathlib, sys
sys.path.insert(0, '.github')
from desktop import replacement_lock
file = pathlib.Path('Cargo.lock')
file.write_bytes(replacement_lock(file.read_bytes()))
PY
git diff -- Cargo.lock

Only the source and checksum lines of wayland-protocols-plasma should leave the
lock file. Names, versions, features and all other packages must stay the same.
Use a fresh output folder to compile and relink the changed source:

CARGO_TARGET_DIR=relink-target cargo +{release} build --config 'patch.crates-io.wayland-protocols-plasma.path="local-deps/wayland-protocols-plasma"' {options} --locked --offline --release --target {target} -p rtklib2-gui --bin rtklib2-gui --message-format=json
./relink-target/{target}/release/rtklib2-gui --version

Run without --version on a Linux desktop to open the GUI. No receiver needed.
No additional restriction on inspection, change, debugging or relinking applies.
""".encode()


def source_head(head):
    require(re.fullmatch(r"[a-f0-9]{40}", head), "invalid source head")
    require(command(["git", "rev-parse", "HEAD"]).stdout.strip().decode() == head, "source head differs")
    require(not command(["git", "status", "--porcelain"]).stdout, "source checkout is not clean")


def run_build(args):
    source_head(args.head)
    if args.ci:
        require(allowed(os.getenv("GITHUB_EVENT_NAME"), os.getenv("GITHUB_REPOSITORY"),
                        os.getenv("DESKTOP_ARCHIVES") == "true", os.getenv("FUZZ_SECONDS"),
                        os.getenv("DESKTOP_TOOLCHAIN")), "desktop CI gate is closed")
        require(os.getenv("GITHUB_SHA") == args.head, "CI head differs")
        event = json.loads(regular_bytes(Path(os.environ["GITHUB_EVENT_PATH"])))
        enabled = event["inputs"]["desktop_archives"]
        enabled = enabled is True or (isinstance(enabled, str) and enabled == "true")
        require(enabled and event["inputs"]["fuzz_seconds"] == "0",
                "manual desktop inputs differ")
    require(not any(value for key, value in os.environ.items() if key in ("RUSTFLAGS", "CARGO_ENCODED_RUSTFLAGS",
                "CARGO_BUILD_RUSTFLAGS") or key.startswith("CARGO_PROFILE_RELEASE_")), "unexpected release overrides")
    require(tomllib.loads(regular_bytes(ROOT / "Cargo.toml").decode())["workspace"]["package"]["version"] == VERSION,
            "workspace version differs")
    compiler = command(["rustc", "+stable", "-vV"]).stdout.decode().strip()
    fields = dict(line.split(": ", 1) for line in compiler.splitlines() if ": " in line)
    require(fields["host"] == args.target and re.fullmatch(r"[0-9]+\.[0-9]+\.[0-9]+", fields["release"]),
            "stable host or compiler version differs")
    scratch, output = args.scratch.resolve(), args.output.resolve()
    require(not scratch.is_relative_to(ROOT) and not ROOT.is_relative_to(scratch)
            and not output.is_relative_to(ROOT) and not scratch.is_relative_to(output)
            and not output.is_relative_to(scratch), "build folders must be separate scratch paths")
    require(not output.exists(), "desktop output folder already exists")
    scratch.mkdir()
    catalog = json.loads(regular_bytes(ROOT / ".github/notices.json"))
    require(catalog["schema"] == 1, "unsupported notice catalog")
    cache = scratch / "notice-cache"
    cache.mkdir()
    for pin in catalog["upstream"].values():
        if args.notice_cache and (args.notice_cache / pin["sha256"]).exists():
            data = upstream_notice(pin, args.notice_cache, offline=True)
            (cache / pin["sha256"]).write_bytes(data)
    lock = tomllib.loads(regular_bytes(ROOT / "Cargo.lock").decode())
    checksums = {(p["name"], p["version"], p.get("source")): p.get("checksum") for p in lock["package"]}
    builds = [build_program(package, binary, args.target, scratch, catalog, checksums, args.offline)
              for package, binary in [("rtklib2-cli", "rtklib2"), ("rtklib2-gui", "rtklib2-gui")]]
    if "linux" in args.target:
        observation = emit_protocol_diagnostics(builds[1], catalog, args.target, "original-before-notices")
    report = dict(version=VERSION, target=args.target, head=args.head, compiler=compiler,
                  cargo=command(["cargo", "+stable", "--version"]).stdout.decode().strip(), programs=[], notices=[],
                  settings=dict(profile="release", locked=True, default_features=True, toolchain="stable"),
                  dependency_scope="Compiler inputs, including host helpers. This list does not prove final linked bytes.",
                  notice_catalog_sha256=sha256(regular_bytes(ROOT / ".github/notices.json")))
    notices, programs = {}, {}
    for build in builds:
        program = build["report"]["package"]
        programs[build["report"]["binary"]] = build["data"]
        for key, material in sorted(build["material"].items()):
            features = {feature for unit in build["compiled"][key] for feature in unit["features"]}
            data, entry = dependency_notices(build["packages"][key], catalog["packages"][key], material,
                                             features, builds[1]["data"], catalog, cache, args.target, program, args.offline)
            require(all(name not in notices or notices[name] == value for name, value in data.items()),
                    "notice destination collision")
            notices.update(data)
            report["notices"].append(dict(program=program, **entry))
        if "linux" in args.target and program == "rtklib2-gui":
            build["report"]["linux_protocols"] = checked_linux_protocols(build, catalog, observation)
        report["programs"].append({**build["report"], "dependencies": build["compiled"],
                                    "native_build_links": build["links"], "generated": build["generated"]})
    sysroot = Path(command(["rustc", "+stable", "--print", "sysroot"]).stdout.decode().strip())
    rust_notice = regular_bytes(sysroot / "share/doc/rust/COPYRIGHT-library.html")
    require(b"The Rust Standard Library" in rust_notice and b"Permission is hereby granted" in rust_notice,
            "incomplete Rust library notices")
    notices["notices/rust-COPYRIGHT-library.html"] = rust_notice
    rust_supplements = []
    for key in ["AccessKit/accesskit/f3026222559c7f5f46d8f25cb7404de68eb149f0/LICENSE-MIT",
                "rust-windowing/gl-rs/ea503e8d5fb6d73c6030e6191ce738cd3bf3433e/LICENSE"]:
        pin = catalog["upstream"][key]
        notices[f"notices/{pin['sha256']}.txt"] = upstream_notice(pin, cache, args.offline)
        rust_supplements.append(dict(file=f"notices/{pin['sha256']}.txt", bytes=pin["bytes"], sha256=pin["sha256"],
                                     origin=pin["url"], purpose="full license terms referenced by Rust notices"))
    report["rust_library_notice"] = dict(file="notices/rust-COPYRIGHT-library.html", bytes=len(rust_notice),
                                           sha256=sha256(rust_notice), source="installed rustc " + fields["release"],
                                           supplementary=rust_supplements)
    if "linux" in args.target:
        report["relink"] = clean_relink(scratch, args.head, args.target, builds[1], catalog, checksums)
        notices["notices/rebuild.txt"] = rebuild_text(args.head, fields["release"], args.target)
    notices["notices.json"] = json_bytes(dict(schema=1, packages=report["notices"],
                                              rust_standard_library=report["rust_library_notice"],
                                              rebuild="notices/rebuild.txt" if "linux" in args.target else None))
    source_head(args.head)
    verified = distribute(output, args.target, report, notices, programs)
    verified["cleanup_before_utc"] = (datetime.now(timezone.utc) + timedelta(days=1)).isoformat()
    (output / "verification.json").write_bytes(json_bytes(verified))
    source_head(args.head)
    print(json.dumps(dict(result="PASS", target=args.target, head=args.head, archive=verified["archive"])))


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--target", required=True, choices=TARGETS)
    parser.add_argument("--head", required=True)
    parser.add_argument("--output", type=Path, required=True)
    parser.add_argument("--scratch", type=Path, required=True)
    parser.add_argument("--ci", action="store_true")
    parser.add_argument("--offline", action="store_true")
    parser.add_argument("--notice-cache", type=Path, help="Use these pinned notice texts; required for a fully offline build.")
    run_build(parser.parse_args())
