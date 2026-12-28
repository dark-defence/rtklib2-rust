"""Archive rules from file lists and ZIP, tar and executable formats."""

import io
import copy
from contextlib import redirect_stdout
import hashlib
import shlex
import struct
from pathlib import Path
import tempfile
import tarfile
import unittest
from unittest import mock
import urllib.error
import zipfile
import warnings

import desktop


class ArchiveTests(unittest.TestCase):
    @staticmethod
    def distribution_inputs(target):
        suffix = ".exe" if desktop.TARGETS[target] == "zip" else ""
        return (dict(head="a" * 40, compiler="fixture"), {"notices/terms.txt": b"terms"},
                {"rtklib2" + suffix: b"cli", "rtklib2-gui" + suffix: b"gui"})

    @staticmethod
    def checksum_bytes(archive):
        digest = hashlib.sha256(archive.read_bytes()).hexdigest().encode("ascii")
        return digest + b"  " + archive.name.encode("ascii") + b"\n"

    def test_bad_zip_members_and_duplicate(self):
        with tempfile.TemporaryDirectory() as folder:
            archive = Path(folder) / "bad.zip"
            for name in ["../LICENSE", "/LICENSE", "C:/LICENSE", "folder\\LICENSE"]:
                with zipfile.ZipFile(archive, "w") as out:
                    out.writestr(name, b"terms")
                with self.assertRaises(ValueError):
                    desktop.read_archive(archive, {"LICENSE": b"terms"}, {"LICENSE": 0o644})
            with warnings.catch_warnings(), zipfile.ZipFile(archive, "w") as out:
                warnings.simplefilter("ignore", UserWarning)
                for _ in range(2):
                    item = zipfile.ZipInfo("LICENSE")
                    item.create_system, item.external_attr = 3, 0o100644 << 16
                    out.writestr(item, b"terms")
            with self.assertRaisesRegex(ValueError, "duplicate"):
                desktop.read_archive(archive, {"LICENSE": b"terms"}, {"LICENSE": 0o644})

    def test_complete_distribution_files(self):
        with tempfile.TemporaryDirectory() as folder, mock.patch("desktop.check_startup", return_value=["fixture"]):
            for target in desktop.TARGETS:
                report, notices, programs = self.distribution_inputs(target)
                output = Path(folder) / target
                result = desktop.distribute(output, target, report, notices, programs)
                self.assertEqual(len(list(output.iterdir())), 3)
                archive = output / desktop.archive_name(target)
                self.assertEqual(result["archive"]["sha256"], desktop.sha256(archive.read_bytes()))
                self.assertEqual((output / (archive.name + ".sha256")).read_bytes(), self.checksum_bytes(archive))
                self.assertEqual(result["retention_days"], 1)
                with self.assertRaisesRegex(ValueError, "missing archive notices"):
                    desktop.distribute(output, target, report, {}, programs)

    def test_windows_sidecar_ignores_text_newlines(self):
        original_open = Path.open
        with tempfile.TemporaryDirectory() as folder, mock.patch("desktop.check_startup", return_value=["fixture"]):
            for target, extension in desktop.TARGETS.items():
                if extension != "zip":
                    continue
                with self.subTest(target=target):
                    output = Path(folder) / target
                    archive = output / desktop.archive_name(target)
                    sidecar = output / (archive.name + ".sha256")

                    def windows_text_open(file, mode="r", *args, **kwargs):
                        if file == sidecar and mode == "w" and kwargs.get("newline") is None:
                            kwargs["newline"] = "\r\n"
                        return original_open(file, mode, *args, **kwargs)

                    with mock.patch.object(Path, "open", windows_text_open):
                        desktop.distribute(output, target, *self.distribution_inputs(target))
                    self.assertEqual(sidecar.read_bytes(), self.checksum_bytes(archive))

    def test_bad_written_sidecar_blocks_distribution(self):
        changes = {
            "empty": lambda data: b"",
            "missing-byte": lambda data: data[1:],
            "extra-byte": lambda data: data + b"x",
            "wrong-digest": lambda data: (b"0" if data[:1] != b"0" else b"1") + data[1:],
            "wrong-name": lambda data: data.replace(b"rtklib2-", b"rtklib3-", 1),
            "crlf": lambda data: data[:-1] + b"\r\n",
            "missing-lf": lambda data: data[:-1],
            "extra-lf": lambda data: data + b"\n",
            "one-space": lambda data: data.replace(b"  ", b" ", 1),
        }
        original_write = Path.write_bytes
        with tempfile.TemporaryDirectory() as folder, mock.patch("desktop.check_startup", return_value=["fixture"]):
            for target in desktop.TARGETS:
                for fault, change in changes.items():
                    with self.subTest(target=target, fault=fault):
                        output = Path(folder) / (target + "-" + fault)
                        archive = output / desktop.archive_name(target)
                        sidecar = output / (archive.name + ".sha256")

                        def corrupt_write(file, data):
                            if file == sidecar:
                                self.assertEqual(data, self.checksum_bytes(archive))
                                data = change(data)
                            return original_write(file, data)

                        with mock.patch.object(Path, "write_bytes", corrupt_write), \
                                self.assertRaisesRegex(ValueError, "archive checksum bytes differ"):
                            desktop.distribute(output, target, *self.distribution_inputs(target))
                        self.assertEqual(sidecar.read_bytes(), change(self.checksum_bytes(archive)))
                        self.assertFalse((output / "verification.json").exists())

    def test_six_formats_and_modes(self):
        with tempfile.TemporaryDirectory() as folder:
            for target in desktop.TARGETS:
                with self.subTest(target=target):
                    payload = {"bin/program": b"program", "LICENSE": b"terms"}
                    modes = {"bin/program": 0o755, "LICENSE": 0o644}
                    archive = Path(folder) / desktop.archive_name(target)
                    desktop.make_archive(archive, payload, modes)
                    self.assertEqual(desktop.read_archive(archive, payload, modes), payload)
                    with self.assertRaisesRegex(ValueError, "member bytes"):
                        desktop.read_archive(archive, {**payload, "LICENSE": b"other"}, modes)
                    with self.assertRaisesRegex(ValueError, "wrong mode"):
                        desktop.read_archive(archive, payload, {**modes, "bin/program": 0o644})
                    for bad in [{"LICENSE": b"wrong"}, {**payload, "extra": b""}]:
                        with self.assertRaises(ValueError):
                            desktop.read_archive(archive, bad, {p: 0o644 for p in bad})

    def test_bad_tar_members(self):
        with tempfile.TemporaryDirectory() as folder:
            archive = Path(folder) / "bad.tar.gz"
            for name, kind in [("../LICENSE", tarfile.REGTYPE), ("/LICENSE", tarfile.REGTYPE),
                               ("LICENSE", tarfile.SYMTYPE), ("LICENSE", tarfile.DIRTYPE)]:
                with self.subTest(name=name, kind=kind):
                    with tarfile.open(archive, "w:gz") as out:
                        item = tarfile.TarInfo(name)
                        item.type, item.mode = kind, 0o644
                        out.addfile(item, io.BytesIO())
                    with self.assertRaises(ValueError):
                        desktop.read_archive(archive, {"LICENSE": b""}, {"LICENSE": 0o644})


class WorkflowTests(unittest.TestCase):
    def test_workflow_upload_contract(self):
        text = (desktop.ROOT / ".github/workflows/ci.yml").read_text()
        check = text.split("  check:\n", 1)[1].split("\n  audit:\n", 1)[0]
        gate = ("github.repository == 'dark-defence/rtklib2-rust' && "
                "github.event_name == 'workflow_dispatch' && inputs.desktop_archives == true && "
                "inputs.fuzz_seconds == '0' && matrix.toolchain == 'stable'")
        gates = desktop.re.findall(r"^        if: >-\n((?:          [^\n]+\n)+)", check, desktop.re.M)
        self.assertEqual([" ".join(block.split()) for block in gates], [gate] * 3)
        self.assertIn("type: boolean\n        default: false", text)
        self.assertIn("persist-credentials: false", check)
        self.assertEqual(set(desktop.re.findall(r"desktop_target: (\S+)", check)), set(desktop.TARGETS))
        steps = check.split("\n  check-macos-arm64:\n", 1)[0]
        upload = steps.split("      - name: Upload temporary desktop archives\n", 1)[1]
        self.assertIn("retention-days: 1\n", upload)
        self.assertIn("if-no-files-found: error\n", upload)
        self.assertIn("overwrite: false\n", upload)
        self.assertNotIn("*", upload)
        self.assertEqual(upload.count("${{ runner.temp }}/desktop-output/"), 3)
        self.assertIn("${{ github.run_id }}-${{ github.run_attempt }}", upload)

    def test_macos_arm64_machine_only_for_archives(self):
        # GitHub labels: macos-<number>-intel is x86-64, macos-latest and
        # macos-<number> are ARM64.
        text = (desktop.ROOT / ".github/workflows/ci.yml").read_text()
        jobs = desktop.re.split(r"^  (?=[a-z0-9-]+:\n)", text.split("\njobs:\n", 1)[1], flags=desktop.re.M)
        arm = [job for job in jobs if desktop.re.search(r"\bmacos-(?:latest|[0-9]+)\b(?!-intel)", job)]
        self.assertEqual([job.split(":", 1)[0] for job in arm], ["check-macos-arm64", "package-macos"])
        gate = desktop.re.findall(r"^    if: >-\n((?:      [^\n]+\n)+)", arm[0], desktop.re.M)
        self.assertEqual([" ".join(block.split()) for block in gate],
                         ["github.event_name == 'workflow_dispatch' && inputs.desktop_archives == true && "
                          "inputs.fuzz_seconds == '0'"])
        self.assertIn("\n    steps: *check_steps\n", arm[0])

    def test_catalog_matches_locked_package_identities(self):
        catalog = desktop.json.loads((desktop.ROOT / ".github/notices.json").read_bytes())
        lock = desktop.tomllib.loads((desktop.ROOT / "Cargo.lock").read_text())
        checksums = {f"{p['name']}@{p['version']}": p.get("checksum") for p in lock["package"]}
        self.assertEqual(catalog["schema"], 1)
        for key, pin in catalog["packages"].items():
            self.assertEqual(key, pin["package"])
            self.assertEqual(pin["checksum"], checksums[key])
            self.assertTrue(pin["files"] or pin["upstream"])
            for record in pin["files"]:
                self.assertEqual(desktop.safe_name(record["path"]), record["path"])
                self.assertRegex(record["sha256"], r"^[a-f0-9]{64}$")
            self.assertTrue(set(pin["upstream"]) <= catalog["upstream"].keys())

    def test_every_linked_package_has_a_license_text(self):
        # Only an archive run packs the texts, so a missing one would show late.
        catalog = desktop.json.loads((desktop.ROOT / ".github/notices.json").read_bytes())
        base, locked = ["cargo"], ["--locked"]
        for target in desktop.TARGETS:
            metadata = desktop.json.loads(desktop.command(
                [*base, "metadata", *locked, "--format-version", "1", "--filter-platform", target]).stdout)
            for program in ["rtklib2-gui", "rtklib2-cli"]:
                linked = desktop.linked_packages(base, locked, program, target, metadata["packages"])
                missing = sorted(f"{p['name']}@{p['version']}" for p in linked
                                 if p["source"] == desktop.REGISTRY
                                 and f"{p['name']}@{p['version']}" not in catalog["packages"])
                with self.subTest(program=program, target=target):
                    self.assertTrue(linked)
                    self.assertEqual(missing, [])


class ProgramTests(unittest.TestCase):
    def test_command_specific_help_outputs(self):
        outputs = [(b"rtklib2 0.3.0\n", "stderr"), (b"rtklib2-gui 0.3.0\n", "stdout"),
                   (b"\n usage: rtklib2 <command> [options]\n", "stderr"),
                   (b"\n Synopsis\n\n rtklib2 convbin [option ...] file\n", "stderr"),
                   (b"\n usage: rtklib2 str2str [-in stream] [-out stream [-out stream...]] [options]\n", "stderr"),
                   (b"\n usage: rtklib2 rnx2rtkp [option]... file file [...]\n", "stderr")]

        def result(text, stream):
            return desktop.subprocess.CompletedProcess([], 0, stdout=text if stream == "stdout" else b"",
                                                       stderr=text if stream == "stderr" else b"")

        with mock.patch("desktop.command", side_effect=[result(*text) for text in outputs]) as run:
            checks = desktop.check_startup(Path("payload"), "aarch64-apple-darwin")
            self.assertEqual(len(checks), 6)
            self.assertEqual(run.call_args_list[3].args[0][1:], ["convbin", "-h"])
            self.assertEqual(run.call_args_list[4].args[0][1:], ["str2str", "-h"])
            self.assertEqual(run.call_args_list[5].args[0][1:], ["rnx2rtkp", "-h"])
        good = outputs[3][0]
        for bad in [(b"\n Wrong title\n\n rtklib2 convbin [option ...] file\n", "stderr"),
                    (good, "stdout"), (b"usage: unrelated command\n", "stderr")]:
            outputs[3] = bad
            with mock.patch("desktop.command", side_effect=[result(*text) for text in outputs]):
                with self.assertRaisesRegex(ValueError, "convbin -h"):
                    desktop.check_startup(Path("payload"), "aarch64-apple-darwin")
        outputs[3] = (good.replace(b"\n", b"\r\n"), "stderr")
        with mock.patch("desktop.command", side_effect=[result(*text) for text in outputs]):
            desktop.check_startup(Path("payload"), "aarch64-apple-darwin")

    def test_native_import_names(self):
        # ELF64: one load segment, one dynamic table, DT_STRTAB and DT_NEEDED.
        data = bytearray(512)
        struct.pack_into("<Q", data, 32, 64)
        struct.pack_into("<HH", data, 54, 56, 2)
        struct.pack_into("<IIQQQQQQ", data, 64, 1, 0, 0, 0, 0, 512, 512, 1)
        struct.pack_into("<IIQQQQQQ", data, 120, 2, 0, 176, 176, 176, 48, 48, 1)
        struct.pack_into("<QQQQQQ", data, 176, 5, 256, 1, 1, 0, 0)
        data[256:267] = b"\0libc.so.6\0"
        self.assertEqual(desktop.native_libraries(data, "aarch64-unknown-linux-gnu"), ["libc.so.6"])
        # Mach-O64: LC_LOAD_DYLIB, name offset 24 inside its load command.
        data = bytearray(128)
        struct.pack_into("<I", data, 16, 1)
        struct.pack_into("<III", data, 32, 0xC, 64, 24)
        data[56:83] = b"/usr/lib/libSystem.B.dylib\0"
        self.assertEqual(desktop.native_libraries(data, "aarch64-apple-darwin"), ["libSystem.B.dylib"])
        # PE32+: import directory in one section, terminated IMAGE_IMPORT_DESCRIPTOR.
        data = bytearray(512)
        struct.pack_into("<I", data, 60, 64)
        struct.pack_into("<H", data, 70, 1)
        struct.pack_into("<H", data, 84, 240)
        struct.pack_into("<I", data, 208, 4096)
        struct.pack_into("<IIII", data, 336, 128, 4096, 128, 384)
        struct.pack_into("<IIIII", data, 384, 1, 0, 0, 4180, 0)
        data[468:481] = b"KERNEL32.dll\0"
        self.assertEqual(desktop.native_libraries(data, "aarch64-pc-windows-msvc"), ["KERNEL32.dll"])
        with self.assertRaises((ValueError, struct.error)):
            desktop.native_libraries(data[:64], "aarch64-pc-windows-msvc")

    @staticmethod
    def version_needs(libraries, flags=0, version=1):
        """ELF64 with version needs, laid out as glibc elf/elf.h describes."""
        # Addresses differ from file offsets by this much.
        base, strings, needs = 4096, bytearray(b"\0"), bytearray()
        for index, names in enumerate(libraries):
            last = index + 1 == len(libraries)
            # Elf64_Verneed, then one Elf64_Vernaux of 16 bytes for each name.
            needs += struct.pack("<HHIII", version, len(names), 0, 16, 0 if last else 16 + 16 * len(names))
            for number, name in enumerate(names):
                step = 0 if number + 1 == len(names) else 16
                needs += struct.pack("<IHHII", 0, flags, 0, len(strings), step)
                strings += name.encode() + b"\0"
        # DT_STRTAB, DT_VERNEED, DT_VERNEEDNUM, DT_NULL at offset 176.
        start = 176 + 64
        tags = [5, base + start + len(needs), 0x6FFFFFFE, base + start, 0x6FFFFFFF, len(libraries), 0, 0]
        data = bytearray(start) + needs + strings
        data[:7] = b"\x7fELF\x02\x01\x01"
        struct.pack_into("<Q", data, 32, 64)
        struct.pack_into("<HH", data, 54, 56, 2)
        struct.pack_into("<IIQQQQQQ", data, 64, 1, 0, 0, base, base, len(data), len(data), 1)
        struct.pack_into("<IIQQQQQQ", data, 120, 2, 0, 176, base + 176, base + 176, 64, 64, 1)
        struct.pack_into("<8Q", data, 176, *tags)
        return bytes(data)

    def test_linux_glibc_need_and_limit(self):
        # Limit 2.35 is the glibc of Ubuntu 22.04.
        for libraries, expected in [
                ([["GLIBC_2.2.5", "GLIBC_2.34"], ["GCC_4.2.0"]], "2.34"),
                ([["GLIBC_2.4"], ["GLIBC_2.35", "GLIBC_2.4"]], "2.35"),
                ([["GLIBC_2.17", "GCC_99.0"], ["GCC_99.0"]], "2.17")]:
            with self.subTest(libraries=libraries):
                self.assertEqual(desktop.glibc_version(self.version_needs(libraries)), expected)
        for libraries, options, message in [
                ([["GLIBC_2.2.5", "GLIBC_2.34"], ["GLIBC_2.17", "GLIBC_2.36"]], {}, r"2\.36.*2\.35"),
                ([["GLIBC_2.34", "GLIBC_2.43"], ["GLIBC_2.17"]], dict(flags=2), r"2\.43.*2\.35"),
                ([["GLIBC_2.34", "GLIBC_3.0"], ["GLIBC_2.17"]], {}, r"3\.0.*2\.35"),
                ([["GLIBC_2.34", "GLIBC_ABI_DT_RELR"], ["GLIBC_2.17"]], {}, "GLIBC_ABI_DT_RELR"),
                ([["GCC_3.0", "GCC_3.0"], ["GCC_3.0"]], {}, "no GLIBC"),
                ([["GLIBC_2.34", "GLIBC_2.17"], ["GLIBC_2.17"]], dict(version=2), "version need record")]:
            with self.subTest(libraries=libraries, options=options):
                with self.assertRaisesRegex(ValueError, message):
                    desktop.glibc_version(self.version_needs(libraries, **options))

    def test_selected_cargo_artifact(self):
        target = "aarch64-apple-darwin"
        folder = Path("/build")
        message = dict(reason="compiler-artifact", package_id="package", features=["default"],
                       profile=dict(test=False, debug_assertions=False, opt_level="3"),
                       target=dict(kind=["bin"]), executable=f"/build/{target}/release/program",
                       filenames=[f"/build/{target}/release/program"])
        packages = {"package": dict(name="program", version="0.3.0")}

        def read(item, finished=True):
            data = desktop.json_bytes(item).decode().replace("\n", "") + "\n"
            data += desktop.json.dumps(dict(reason="build-finished", success=finished))
            return desktop.build_messages(data.encode(), packages, "program", target, folder)

        selected, compiled, _, _ = read(message)
        self.assertEqual(selected, Path(message["executable"]))
        self.assertEqual(compiled["program@0.3.0"][0]["role"], "target input")
        with self.assertRaisesRegex(ValueError, "build result"):
            read(message, False)
        for field, value in [("executable", None), ("executable", "/elsewhere/program"),
                             ("reason", "unknown")]:
            with self.assertRaises(ValueError):
                read({**message, field: value})
        with self.assertRaisesRegex(ValueError, "optimization"):
            read({**message, "profile": {**message["profile"], "opt_level": "0"}})
        host = {**message, "target": dict(kind=["lib"]), "executable": None,
                "filenames": ["/build/release/deps/library.rlib"]}
        records = []
        for items in [[message, host, host], [host, message, host]]:
            data = b"\n".join(desktop.json.dumps(item).encode() for item in
                              [*items, dict(reason="build-finished", success=True)])
            records.append(desktop.build_messages(data, packages, "program", target, folder)[1])
        self.assertEqual(records[0], records[1])
        self.assertEqual(len(records[0]["program@0.3.0"]), 3)

    def test_native_headers(self):
        # Hand-built file headers from ELF(5), XNU and the Microsoft PE format.
        cases = [("x86_64-unknown-linux-gnu", "ELF64", b"\x3e\0"),
                 ("aarch64-unknown-linux-gnu", "ELF64", b"\xb7\0"),
                 ("x86_64-apple-darwin", "Mach-O64", b"\x07\0\0\x01"),
                 ("aarch64-apple-darwin", "Mach-O64", b"\x0c\0\0\x01"),
                 ("x86_64-pc-windows-msvc", "PE32+", b"\x64\x86"),
                 ("aarch64-pc-windows-msvc", "PE32+", b"\x64\xaa")]
        for target, kind, machine in cases:
            data = bytearray(512)
            if kind == "ELF64":
                data[:7], data[16:18], data[18:20] = b"\x7fELF\x02\x01\x01", b"\x03\0", machine
            elif kind == "Mach-O64":
                data[:4], data[4:8], data[12:16] = b"\xcf\xfa\xed\xfe", machine, b"\x02\0\0\0"
            else:
                data[:2], data[60:64], data[64:68] = b"MZ", b"\x40\0\0\0", b"PE\0\0"
                data[84:86] = b"\xf0\0"
                data[68:70], data[86:90] = machine, b"\x02\0\x0b\x02"
            self.assertEqual(desktop.executable_header(data, target), kind)
            for other in desktop.TARGETS.keys() - {target}:
                with self.assertRaises(ValueError):
                    desktop.executable_header(data, other)
            with self.assertRaises(ValueError):
                desktop.executable_header(data[:32], target)

    def test_upload_gate(self):
        good = ["workflow_dispatch", "dark-defence/rtklib2-rust", True, "0", "stable"]
        self.assertTrue(desktop.allowed(*good))
        for index, bad in [(0, "push"), (0, "pull_request"), (0, "schedule"),
                           (1, "another/repository"), (2, False), (2, "true"),
                           (3, ""), (3, "00"), (3, "1"), (3, "bad"), (4, "1.89")]:
            changed = good.copy()
            changed[index] = bad
            self.assertFalse(desktop.allowed(*changed))

    @staticmethod
    def windows_program(subsystem):
        data = bytearray(512)
        struct.pack_into("<I", data, 0x3C, 128)
        # PE signature (4), COFF header (20), then field 68 of the optional header.
        struct.pack_into("<H", data, 128 + 4 + 20 + 68, subsystem)
        return bytes(data)

    def test_windows_subsystem_and_runtime_libraries(self):
        check = desktop.check_windows_program
        for target in ["x86_64-pc-windows-msvc", "aarch64-pc-windows-msvc"]:
            for program, good, bad in [("rtklib2-gui", 2, 3), ("rtklib2-cli", 3, 2)]:
                check(program, self.windows_program(good), ["KERNEL32.dll", "ws2_32.dll"], target)
                with self.assertRaisesRegex(ValueError, "subsystem"):
                    check(program, self.windows_program(bad), ["KERNEL32.dll"], target)
                for library in ["VCRUNTIME140.dll", "vcruntime140.dll", "MSVCP140.dll",
                                "api-ms-win-crt-math-l1-1-0.dll", "API-MS-WIN-CRT-heap-l1-1-0.dll"]:
                    with self.subTest(target=target, library=library), \
                            self.assertRaisesRegex(ValueError, "runtime DLL"):
                        check(program, self.windows_program(good), ["KERNEL32.dll", library], target)
        check("rtklib2-gui", b"", ["libc.so.6"], "x86_64-unknown-linux-gnu")

    def test_wrong_version_and_failed_program(self):
        with mock.patch("desktop.command") as run:
            run.return_value.stdout = b"rtklib2 0.0.0\n"
            run.return_value.stderr = b""
            with self.assertRaisesRegex(ValueError, "entry output"):
                desktop.check_startup(Path("payload"), "aarch64-apple-darwin")
        with mock.patch("desktop.subprocess.run") as run:
            run.return_value.returncode = 1
            with self.assertRaisesRegex(ValueError, "command failed"):
                desktop.command(["rtklib2", "--version"])


class LinuxPackagingTests(unittest.TestCase):
    # wayland-scanner 0.31.11 c_interfaces.rs:39-112 and protocol.rs:55-59,
    # applied to the pinned blur.xml requests and their named object arguments.
    interfaces = ["org_kde_kwin_blur", "org_kde_kwin_blur_manager"]
    generated = ["org_kde_kwin_blur_manager_interface", "org_kde_kwin_blur_manager_requests",
                 "org_kde_kwin_blur_manager_requests_create_types", "org_kde_kwin_blur_manager_requests_unset_types",
                 "org_kde_kwin_blur_interface", "org_kde_kwin_blur_requests",
                 "org_kde_kwin_blur_requests_set_region_types"]

    def test_blur_generated_names_are_not_extra_interfaces(self):
        data = b"\0".join(name.encode() for name in self.interfaces + self.generated) + b"\0"
        self.assertEqual(desktop.kde_interfaces(data), self.interfaces)

    def protocol_inputs(self, stage):
        catalog = desktop.json.loads((desktop.ROOT / ".github/notices.json").read_bytes())
        scanner, plasma = "wayland-scanner@0.31.11", "wayland-protocols-plasma@0.3.12"
        pin = next(record for record in catalog["packages"][plasma]["files"] if record["path"].endswith("/blur.xml"))
        row = dict(package=plasma, path=pin["path"], xml_bytes=pin["bytes"], xml_sha256=pin["sha256"],
                   interfaces=[dict(name=name, nul_count=1) for name in self.interfaces])
        build = dict(material={scanner: {}, plasma: {}}, compiled={scanner: [], plasma: []},
                     data=b"\0".join(name.encode() for name in self.interfaces + self.generated) + b"\0")
        return build, catalog, dict(stage=stage, protocols=[row])

    def test_blur_source_pins_and_name_kinds_in_both_builds(self):
        for stage in ["original-before-notices", "relinked-before-acceptance"]:
            build, catalog, observation = self.protocol_inputs(stage)
            report = desktop.checked_linux_protocols(build, catalog, observation)
            self.assertEqual(report["interfaces"], self.interfaces)
            self.assertEqual(report["generated_names"], sorted(self.generated))
            self.assertEqual(report["stage"], stage)
            build["data"] = b"\0".join(name.encode() for name in self.interfaces) + b"\0"
            self.assertEqual(desktop.checked_linux_protocols(build, catalog, observation)["generated_names"], [])
            for package in ["wayland-scanner@0.31.11", "wayland-protocols-plasma@0.3.12"]:
                bad = copy.deepcopy(catalog)
                bad["packages"][package]["checksum"] = "0" * 64
                with self.assertRaisesRegex(ValueError, "source identity"):
                    desktop.checked_linux_protocols(build, bad, observation)
            observation["protocols"][0]["xml_sha256"] = "0" * 64
            with self.assertRaisesRegex(ValueError, "unverified blur XML"):
                desktop.checked_linux_protocols(build, catalog, observation)

    def test_missing_interfaces_and_extra_names_fail_in_both_builds(self):
        for stage in ["original-before-notices", "relinked-before-acceptance"]:
            for missing in self.interfaces:
                build, catalog, observation = self.protocol_inputs(stage)
                build["data"] = build["data"].replace(missing.encode() + b"\0", b"")
                with self.assertRaisesRegex(ValueError, "unexpected KDE"):
                    desktop.checked_linux_protocols(build, catalog, observation)
            for extra in ["org_kde_kwin_blur_requests_release_types", "org_kde_kwin_blur_interface_extra",
                          "org_kde_unknown", "org_kde_kwin_shadow"]:
                build, catalog, observation = self.protocol_inputs(stage)
                build["data"] += extra.encode() + b"\0"
                with self.assertRaisesRegex(ValueError, "unexpected KDE"):
                    desktop.checked_linux_protocols(build, catalog, observation)
            for extra in ["org_kde_kwin_shadow", "_wl_fullscreen_shell", "zkde_screencast_unstable_v1"]:
                build, catalog, observation = self.protocol_inputs(stage)
                build["data"] += extra.encode() + b"\0"
                observation["protocols"].append(dict(package="wayland-protocols-plasma@0.3.12",
                                                    path="extra.xml", interfaces=[dict(name=extra, nul_count=1)]))
                with self.assertRaisesRegex(ValueError, "unexpected Plasma"):
                    desktop.checked_linux_protocols(build, catalog, observation)

    def test_fixed_build_options_for_all_programs_and_targets(self):
        for target in desktop.TARGETS:
            for program, binary in [("rtklib2-cli", "rtklib2"), ("rtklib2-gui", "rtklib2-gui")]:
                linux_gui = "linux" in target and program == "rtklib2-gui"
                for replace in ([False, True] if linux_gui else [False]):
                    with self.subTest(target=target, program=program, replacement=replace), tempfile.TemporaryDirectory() as folder:
                        root = Path(folder)
                        scratch = root / "scratch"
                        scratch.mkdir()
                        dependency = root / "local-deps/wayland-protocols-plasma"
                        packages = [dict(id="program", name=program, version="0.3.0", source=None,
                                         manifest_path=str(root / "Cargo.toml"))]
                        replacement, patch = None, []
                        tree = f"{program} v0.3.0\n"
                        if replace:
                            packages.append(dict(id="plasma", name="wayland-protocols-plasma", version="0.3.12",
                                                 source=None, manifest_path=str(dependency / "Cargo.toml")))
                            replacement = dict(root=dependency, package=dict(source=desktop.REGISTRY))
                            patch = ["--config", "patch.crates-io.wayland-protocols-plasma.path=" + desktop.json.dumps(dependency.as_posix())]
                            tree += "wayland-protocols-plasma v0.3.12\n"
                        compiled = {f"{p['name']}@{p['version']}": [] for p in packages}
                        options = ["--config", "profile.release.lto=true"] if linux_gui else []
                        if "windows" in target:
                            options = ["--config", f'target.{target}.rustflags=["-C", "target-feature=+crt-static"]']
                        responses = [desktop.subprocess.CompletedProcess([], 0, stdout=desktop.json_bytes(dict(packages=packages))),
                                     desktop.subprocess.CompletedProcess([], 0, stdout=tree.encode())]
                        executable = scratch / program / "target" / target / "release" / binary
                        with mock.patch("desktop.command", side_effect=responses) as commands, \
                             mock.patch("desktop.package_material", return_value={}) as material, \
                             mock.patch("desktop.subprocess.run", return_value=desktop.subprocess.CompletedProcess([], 0, b"messages", b"")) as run, \
                             mock.patch("desktop.build_messages", return_value=(executable, compiled, [], [])), \
                             mock.patch("desktop.regular_bytes", return_value=b"program"), \
                             mock.patch("desktop.executable_header", return_value="fixture"), \
                             mock.patch("desktop.native_libraries", return_value=[]), \
                             mock.patch("desktop.check_windows_program"), \
                             mock.patch("desktop.glibc_version", return_value="fixture-glibc"):
                            result = desktop.build_program(program, binary, target, scratch,
                                       dict(packages={"wayland-protocols-plasma@0.3.12": {}}), {},
                                       offline=replace, root=root, replacement=replacement)
                        locked = ["--locked", *(["--offline"] if replace else [])]
                        expected = ["cargo", "+stable", "build", *patch, *options, *locked, "--release", "--target", target,
                                    "-p", program, "--bin", binary, "--message-format=json"]
                        self.assertEqual(run.call_args.args[0], expected)
                        config_positions = [index for index, value in enumerate(run.call_args.args[0]) if value == "--config"]
                        self.assertEqual(config_positions, list(range(3, 3 + len(patch) + len(options), 2)))
                        self.assertEqual(result["report"]["build_options"], options)
                        if "linux" in target:
                            self.assertEqual(result["report"]["glibc"], "fixture-glibc")
                        else:
                            self.assertNotIn("glibc", result["report"])
                        self.assertEqual(commands.call_count, 2)
                        self.assertEqual(commands.call_args_list[0].args[0], ["cargo", "+stable", *patch, "metadata",
                                         *locked, "--format-version", "1", "--filter-platform", target])
                        self.assertEqual(commands.call_args_list[1].args[0], ["cargo", "+stable", *patch, "tree",
                                         *locked, "--target", target, "-p", program, "--edges", "normal,build",
                                         "--prefix", "none", "--no-dedupe", "--format", "{p}"])
                        if replace:
                            self.assertEqual(material.call_args.kwargs["source_root"], dependency)

    def test_rebuild_commands_keep_the_fixed_linux_options(self):
        for target in ["x86_64-unknown-linux-gnu", "aarch64-unknown-linux-gnu"]:
            text = desktop.rebuild_text("a" * 40, "1.100.1", target).decode()
            commands = [shlex.split(line) for line in text.splitlines()
                        if line.startswith(("cargo ", "CARGO_TARGET_DIR=")) and " build " in line]
            self.assertIn("Python 3.11 or newer", text)
            base = ["cargo", "+1.100.1"]
            tail = ["--release", "--target", target, "-p", "rtklib2-gui", "--bin", "rtklib2-gui", "--message-format=json"]
            self.assertEqual(commands, [[*base, "build", "--config", "profile.release.lto=true", "--locked", *tail],
                ["CARGO_TARGET_DIR=relink-target", *base, "build", "--config",
                 'patch.crates-io.wayland-protocols-plasma.path="local-deps/wayland-protocols-plasma"',
                 "--config", "profile.release.lto=true", "--locked", "--offline", *tail]])

    def test_release_environment_overrides_still_fail(self):
        for key in ["RUSTFLAGS", "CARGO_ENCODED_RUSTFLAGS", "CARGO_BUILD_RUSTFLAGS", "CARGO_PROFILE_RELEASE_LTO"]:
            with mock.patch.dict(desktop.os.environ, {key: "false"}, clear=True), \
                 mock.patch("desktop.source_head"), mock.patch("desktop.build_program") as build:
                with self.assertRaisesRegex(ValueError, "unexpected release overrides"):
                    desktop.run_build(desktop.argparse.Namespace(ci=False, head="a" * 40))
                build.assert_not_called()

    def test_relink_rejects_differing_build_options(self):
        for target in ["x86_64-unknown-linux-gnu", "aarch64-unknown-linux-gnu"]:
            for wrong in [None, "original", "relink"]:
                with self.subTest(target=target, wrong=wrong), tempfile.TemporaryDirectory() as folder:
                    root = Path(folder)
                    scratch, dependency = root / "scratch", root / "registry"
                    scratch.mkdir()
                    dependency.mkdir()
                    (dependency / "Cargo.toml").write_text("fixture")
                    lock = ('version = 4\n[[package]]\nname = "wayland-protocols-plasma"\nversion = "0.3.12"\n'
                            f'source = "{desktop.REGISTRY}"\nchecksum = "hash"\n').encode()
                    (root / "Cargo.lock").write_bytes(lock)
                    source = scratch / "relink-source"

                    def command(args, **kwargs):
                        if args[:2] == ["git", "clone"]:
                            source.mkdir()
                            (source / "Cargo.lock").write_bytes(lock)
                        output = b"Cargo.lock" if args[:2] == ["git", "diff"] else b"rtklib2-gui 0.3.0\n"
                        return desktop.subprocess.CompletedProcess(args, 0, stdout=output)

                    options = ["--config", "profile.release.lto=true"]
                    protocols = dict(interfaces=self.interfaces)
                    first = dict(packages={"wayland-protocols-plasma@0.3.12": dict(manifest_path=str(dependency / "Cargo.toml"))},
                                 compiled={}, report=dict(build_options=[] if wrong == "original" else options,
                                 sha256="original", linux_protocols=protocols))
                    second = dict(compiled={}, data=b"", executable=root / "program",
                                  report=dict(build_options=[] if wrong == "relink" else options, sha256="relinked"))
                    with mock.patch("desktop.ROOT", root), mock.patch("desktop.command", side_effect=command), \
                         mock.patch("desktop.build_program", return_value=second) as build, \
                         mock.patch("desktop.emit_protocol_diagnostics", return_value={}), \
                         mock.patch("desktop.checked_linux_protocols", return_value=protocols):
                        if wrong:
                            with self.assertRaisesRegex(ValueError, "build options differ"):
                                desktop.clean_relink(scratch, "a" * 40, target, first, {}, {})
                            self.assertEqual(build.call_count, 0 if wrong == "original" else 1)
                        else:
                            report = desktop.clean_relink(scratch, "a" * 40, target, first, {}, {})
                            self.assertEqual(report["original_build_options"], options)
                            self.assertEqual(report["rebuilt_build_options"], options)


class HpndNoticeTests(unittest.TestCase):
    def inputs(self, key):
        catalog = desktop.json.loads((desktop.ROOT / ".github/notices.json").read_bytes())
        pin = copy.deepcopy(catalog["packages"][key])
        records = [record for record in pin["files"] if record.get("license") == "HPND-sell-variant"]
        material, credits = {"LICENSE": b"Fixture license."}, {}
        pin["upstream"], pin["files"] = [], [dict(path="LICENSE", kind="notice")]
        for index, record in enumerate(records):
            credit = f"Copyright fixture {index}\nPermission fixture".encode()
            xml = b'<protocol><copyright>' + credit + b'</copyright><interface name="fixture_' + str(index).encode() + b'"/></protocol>'
            pin["files"].append({**record, "bytes": len(xml), "sha256": hashlib.sha256(xml).hexdigest()})
            material[record["path"]], credits[record["path"]] = xml, credit
        return pin, material, dict(packages={key: copy.deepcopy(pin)}), credits

    def notice_hash(self, data):
        if data == b"Permission fixture":
            return "3067aa9f9adb85684bbad1d5963eacc6404f158212a788996dbeab3863cc8cf5"
        return hashlib.sha256(data).hexdigest()

    def test_all_eleven_full_source_notices_keep_actual_matches_separate(self):
        for target in ["x86_64-unknown-linux-gnu", "aarch64-unknown-linux-gnu"]:
            for key, count in [("wayland-protocols@0.32.13", 5), ("wayland-protocols-wlr@0.3.12", 6)]:
                for data in [b"", b"fixture_0\0"]:
                    pin, material, catalog, credits = self.inputs(key)
                    with tempfile.TemporaryDirectory() as folder, mock.patch("desktop.sha256", side_effect=self.notice_hash):
                        payload, report = desktop.dependency_notices({}, pin, material, [], data, catalog, Path(folder),
                                                                    target, "rtklib2-gui")
                    self.assertEqual(len(report["protocol_source_notices"]), count)
                    self.assertEqual({row["path"] for row in report["protocol_source_notices"]}, set(credits))
                    self.assertTrue(all(credit in payload.values() for credit in credits.values()))
                    self.assertEqual([row["interfaces"] for row in report["protocols"]], [["fixture_0"]] if data else [])

    def test_missing_or_changed_notice_fails_despite_four_other_matches(self):
        for fault in ["missing", "changed", "omitted", "extra", "checksum", "new file", "new package"]:
            pin, material, catalog, credits = self.inputs("wayland-protocols@0.32.13")
            data = b"fixture_0\0fixture_1\0fixture_2\0fixture_3\0"
            with tempfile.TemporaryDirectory() as folder, mock.patch("desktop.sha256", side_effect=self.notice_hash):
                _, report = desktop.dependency_notices({}, pin, material, [], data, catalog, Path(folder),
                                                       "aarch64-unknown-linux-gnu", "rtklib2-gui")
                self.assertEqual(len(report["protocols"]), 4)
            last = list(credits)[-1]
            if fault == "missing":
                del material[last]
            elif fault == "changed":
                material[last] += b"changed"
            elif fault == "omitted":
                pin["files"].pop()
            elif fault == "extra":
                pin["files"].append({**pin["files"][-1], "path": "outside-approved.xml"})
            elif fault == "new file":
                pin["files"].append({**pin["files"][-1], "path": "outside-approved.xml"})
                catalog["packages"][pin["package"]] = copy.deepcopy(pin)
            else:
                pin["checksum"] = "0" * 64
                if fault == "new package":
                    catalog["packages"][pin["package"]] = copy.deepcopy(pin)
            error = {"missing": "missing required HPND source notice", "changed": "notice digest",
                     "omitted": "HPND source identity", "extra": "HPND source identity",
                     "checksum": "HPND source identity", "new file": "HPND source inventory",
                     "new package": "HPND source identity"}[fault]
            with tempfile.TemporaryDirectory() as folder, mock.patch("desktop.sha256", side_effect=self.notice_hash):
                with self.assertRaisesRegex(ValueError, error):
                    desktop.dependency_notices({}, pin, material, [], data, catalog, Path(folder),
                                               "aarch64-unknown-linux-gnu", "rtklib2-gui")

    def test_broken_terms_and_out_of_scope_sources_fail(self):
        for scope in ["permission", "body", "identity", "target", "program"]:
            pin, material, catalog, credits = self.inputs("wayland-protocols@0.32.13")
            target, program = "aarch64-unknown-linux-gnu", "rtklib2-gui"
            with tempfile.TemporaryDirectory() as folder, mock.patch("desktop.sha256", side_effect=self.notice_hash):
                _, report = desktop.dependency_notices({}, pin, material, [], b"fixture_0\0", catalog, Path(folder), target, program)
                self.assertEqual(len(report["protocol_source_notices"]), 5)
            if scope in ("permission", "body"):
                name = next(iter(credits))
                material[name] = material[name].replace(b"Permission fixture", b"No grant" if scope == "permission" else b"Permission bad")
                record = next(record for record in pin["files"] if record["path"] == name)
                record.update(bytes=len(material[name]), sha256=hashlib.sha256(material[name]).hexdigest())
                catalog["packages"][pin["package"]] = copy.deepcopy(pin)
            elif scope == "identity":
                pin["package"] = "other@1"
            elif scope == "target":
                target = "aarch64-apple-darwin"
            else:
                program = "rtklib2-cli"
            error = {"permission": "missing protocol permission text", "body": "unexpected protocol permission text"}.get(
                scope, "unapproved reached protocol")
            with tempfile.TemporaryDirectory() as folder, mock.patch("desktop.sha256", side_effect=self.notice_hash):
                with self.assertRaisesRegex(ValueError, error):
                    desktop.dependency_notices({}, pin, material, [], b"fixture_0\0", catalog, Path(folder), target, program)


class KdeNoticeTests(unittest.TestCase):
    def test_only_the_pinned_file_in_the_linux_gui_passes(self):
        names = ["org_kde_kwin_blur", "org_kde_kwin_blur_manager"]
        xml = "".join(f'<interface name="{name}"/>' for name in names)
        xml = f"<protocol><copyright>LGPL fixture</copyright>{xml}</protocol>".encode()
        data = b"".join(name.encode() + b"\0" for name in names)
        terms = b"x" * 25906
        blur = dict(path="plasma-wayland-protocols/src/protocols/blur.xml", kind="protocol",
                    license="LGPL-2.1-or-later",
                    sha256="a8a8aaf9f9284d55960b0ca628469cd7c06646a5d69c5362a03a525f0ea773b7")
        base = dict(package="wayland-protocols-plasma@0.3.12", checksum="fixture", license="MIT", selected="MIT",
                    upstream=[], blur_source="fixture origin",
                    files=[blur, dict(kind="blur-terms", path="terms", bytes=len(terms),
                                      sha256=desktop.sha256(terms))])
        linux = ["x86_64-unknown-linux-gnu", "aarch64-unknown-linux-gnu"]

        def notices(pin, target, program):
            material = {record["path"]: xml for record in pin["files"]}
            material["terms"] = terms
            with tempfile.TemporaryDirectory() as folder:
                return desktop.dependency_notices({}, pin, material, [], data, {}, Path(folder), target, program)

        for target in linux:
            payload, _ = notices(base, target, "rtklib2-gui")
            self.assertEqual(payload["notices/kde-blur.xml"], xml)
        changed, added = copy.deepcopy(base), copy.deepcopy(base)
        changed["files"][0]["sha256"] = "0" * 64
        added["files"].insert(1, {**blur, "path": "more.xml"})
        for pin, target, program in [(changed, linux[0], "rtklib2-gui"), (added, linux[0], "rtklib2-gui"),
                                     (base, "aarch64-apple-darwin", "rtklib2-gui"),
                                     (base, "x86_64-pc-windows-msvc", "rtklib2-gui"),
                                     (base, linux[0], "rtklib2-cli")]:
            with self.assertRaisesRegex(ValueError, "unapproved reached protocol"):
                notices(pin, target, program)


class SourceTests(unittest.TestCase):
    def test_font_terms_stay_full_readable_text(self):
        text = "Copyright fixture\nFull terms and warranty."
        encoded = text.encode("utf-16-be")
        table = struct.pack(">HHHHHHHHH", 0, 1, 18, 3, 1, 1033, 13, len(encoded), 0) + encoded
        data = bytearray(28)
        struct.pack_into(">H", data, 4, 1)
        struct.pack_into(">4sIII", data, 12, b"name", 0, 28, len(table))
        notice = desktop.font_notices(data + table)
        self.assertIn(text.encode(), notice)
        self.assertNotIn(b"\\n", notice)
        with self.assertRaises((ValueError, struct.error)):
            desktop.font_notices(data)

    def test_only_local_plasma_source_may_change_for_relink(self):
        source = desktop.REGISTRY
        before = ('version = 4\n[[package]]\nname = "wayland-protocols-plasma"\nversion = "0.3.12"\n'
                  f'source = "{source}"\nchecksum = "hash"\n').encode()
        after = b'version = 4\n[[package]]\nname = "wayland-protocols-plasma"\nversion = "0.3.12"\n'
        desktop.check_relink_lock(before, after)
        self.assertEqual(desktop.replacement_lock(before), after)
        for bad in [before, after.replace(b'0.3.12', b'0.3.13'), after.replace(b'version = 4', b'version = 5')]:
            with self.assertRaises(ValueError):
                desktop.check_relink_lock(before, bad)
        good = b"org_kde_kwin_blur\0org_kde_kwin_blur_manager\0"
        self.assertEqual(len(desktop.kde_interfaces(good)), 2)
        for bad in [good.replace(b"manager", b"other"), good + b"org_kde_kwin_shadow\0"]:
            with self.assertRaises(ValueError):
                desktop.kde_interfaces(bad)

    def test_protocol_terms_and_exact_blur(self):
        catalog = {}
        # Source fixtures below use complete independent text, never receiver data.
        xml = b'<protocol><copyright>terms</copyright><interface name="example"/></protocol>'
        generic = dict(package="example@1", checksum="checksum", license="MIT", selected="MIT",
                       upstream=[], files=[dict(path="protocol.xml", kind="protocol", license="unknown")])
        with tempfile.TemporaryDirectory() as folder:
            with self.assertRaisesRegex(ValueError, "unapproved reached protocol"):
                desktop.dependency_notices({}, generic, {"protocol.xml": xml}, [], b"example\0",
                                           catalog, Path(folder))
            with self.assertRaisesRegex(ValueError, "missing package notice"):
                desktop.dependency_notices({}, generic, {"protocol.xml": xml}, [], b"absent\0",
                                           catalog, Path(folder))
            generic["files"][0]["license"] = "MIT"
            _, report = desktop.dependency_notices({}, generic, {"protocol.xml": xml}, [], b"example\0",
                                                  catalog, Path(folder))
            self.assertEqual(report["protocols"][0]["interfaces"], ["example"])

    def test_upstream_origin_and_digest(self):
        pin = dict(url="https://unrelated.example/LICENSE", bytes=4,
                   sha256=desktop.sha256(b"good"), git_blob="blob")
        with tempfile.TemporaryDirectory() as folder:
            with self.assertRaisesRegex(ValueError, "unapproved notice URL"):
                desktop.upstream_notice(pin, Path(folder))
            pin["url"] = "https://raw.githubusercontent.com/owner/repo/" + "a" * 40 + "/LICENSE"
            with mock.patch("desktop.urllib.request.build_opener") as opener:
                response = opener.return_value.open.return_value.__enter__.return_value
                response.url, response.read.return_value = pin["url"], b"bad"
                with self.assertRaisesRegex(ValueError, "notice digest"):
                    desktop.upstream_notice(pin, Path(folder))
            (Path(folder) / pin["sha256"]).write_bytes(b"good")
            with self.assertRaisesRegex(ValueError, "Git blob"):
                desktop.upstream_notice(pin, Path(folder))

    def test_a_busy_server_is_asked_again_for_a_notice(self):
        url = "https://raw.githubusercontent.com/owner/repo/" + "a" * 40 + "/LICENSE"
        def answer(code):
            return urllib.error.HTTPError(url, code, "fixture", {}, None)
        good = mock.MagicMock()
        good.__enter__.return_value.url = url
        good.__enter__.return_value.read.return_value = b"terms"
        elsewhere = mock.MagicMock()
        elsewhere.__enter__.return_value.url = "https://unrelated.example/LICENSE"
        waits = list(desktop.NOTICE_RETRY_WAITS_SECONDS)
        busy = [answer(503), answer(429), urllib.error.URLError("reset"), TimeoutError()]
        cases = [
            ("first answer", [good], None, []),
            ("after each kind of a busy answer", busy + [good], None, waits),
            ("busy to the end", [answer(503)] * (len(waits) + 1), urllib.error.HTTPError, waits),
            ("not there", [answer(404), good], urllib.error.HTTPError, []),
            ("another origin", [elsewhere, good], ValueError, []),
        ]
        for name, answers, error, slept in cases:
            with (self.subTest(name), redirect_stdout(io.StringIO()),
                  mock.patch("desktop.urllib.request.build_opener") as opener,
                  mock.patch("desktop.time.sleep") as sleep):
                opener.return_value.open.side_effect = answers
                if error is None:
                    self.assertEqual(desktop.fetch_notice(url, 6), b"terms")
                else:
                    with self.assertRaises(error):
                        desktop.fetch_notice(url, 6)
                self.assertEqual([call.args[0] for call in sleep.call_args_list], slept)

    def test_offline_notice_never_fetches(self):
        data = b"Full fixture terms."
        pin = dict(url="https://raw.githubusercontent.com/owner/repo/" + "a" * 40 + "/LICENSE",
                   bytes=len(data), sha256=desktop.sha256(data),
                   git_blob=desktop.hashlib.sha1(b"blob " + str(len(data)).encode() + b"\0" + data).hexdigest())
        with tempfile.TemporaryDirectory() as folder, mock.patch("desktop.urllib.request.build_opener") as open_url:
            with self.assertRaisesRegex(ValueError, "offline notice"):
                desktop.upstream_notice(pin, Path(folder), offline=True)
            (Path(folder) / pin["sha256"]).write_bytes(data)
            self.assertEqual(desktop.upstream_notice(pin, Path(folder), offline=True), data)
            open_url.assert_not_called()

    def test_missing_blur_terms_and_empty_notice(self):
        pin = dict(package="wayland-protocols-plasma@0.3.12", files=[], upstream=[])
        with tempfile.TemporaryDirectory() as folder:
            with self.assertRaisesRegex(ValueError, "missing KDE blur terms"):
                desktop.dependency_notices({}, pin, {}, [], b"", {}, Path(folder))
            pin["files"] = [dict(kind="blur-terms", path="terms", bytes=25906, sha256="bad")]
            with self.assertRaisesRegex(ValueError, "notice digest"):
                desktop.dependency_notices({}, pin, {"terms": b"x" * 25906}, [], b"", {}, Path(folder))
            pin = dict(package="example@1", files=[dict(kind="notice", path="LICENSE")], upstream=[])
            with self.assertRaisesRegex(ValueError, "empty required notice"):
                desktop.dependency_notices({}, pin, {"LICENSE": b"  \n"}, [], b"", {}, Path(folder))

    def test_locked_source_and_notice_bytes(self):
        with tempfile.TemporaryDirectory() as folder:
            registry = Path(folder)
            root = registry / "src" / "registry-id" / "example-1"
            cache = registry / "cache" / "registry-id"
            root.mkdir(parents=True)
            cache.mkdir(parents=True)
            data = {"Cargo.toml": b"manifest", "LICENSE": b"full terms"}
            archive = cache / "example-1.crate"
            with tarfile.open(archive, "w:gz") as out:
                for name, value in data.items():
                    (root / name).write_bytes(value)
                    item = tarfile.TarInfo("example-1/" + name)
                    item.size = len(value)
                    out.addfile(item, io.BytesIO(value))
            package = dict(name="example", version="1", source=desktop.REGISTRY, license="MIT",
                           manifest_path=str(root / "Cargo.toml"))
            records = {name: dict(bytes=len(value), sha256=desktop.sha256(value))
                       for name, value in data.items()}
            pin = dict(package="example@1", license="MIT", checksum=desktop.sha256(archive.read_bytes()),
                       manifest=records["Cargo.toml"], files=[dict(path="LICENSE", **records["LICENSE"])])
            checksums = {("example", "1", desktop.REGISTRY): pin["checksum"]}
            self.assertEqual(desktop.package_material(package, pin, checksums), data)
            for field, value in [("package", "other@1"), ("checksum", "bad"), ("license", "other")]:
                bad = {**pin, field: value}
                with self.assertRaises(ValueError):
                    desktop.package_material(package, bad, checksums)
            bad = copy.deepcopy(pin)
            bad["files"][0]["path"] = "MISSING"
            with self.assertRaisesRegex(ValueError, "source member"):
                desktop.package_material(package, bad, checksums)
            bad = copy.deepcopy(pin)
            bad["files"][0]["sha256"] = "bad"
            with self.assertRaisesRegex(ValueError, "notice digest"):
                desktop.package_material(package, bad, checksums)
            (root / "LICENSE").write_bytes(b"changed")
            with self.assertRaisesRegex(ValueError, "installed source"):
                desktop.package_material(package, pin, checksums)


class ProtocolDiagnosticTests(unittest.TestCase):
    def inputs(self, names, license="MIT"):
        # Controlled XML and ELF64 fixtures. Interface bytes follow the C-string format.
        source = ('<protocol name="fixture"><copyright>Fixture terms.</copyright>'
                  + ''.join(f'<interface name="{name}"/>' for name in names) + '</protocol>').encode()
        record = dict(path="protocol.xml", kind="protocol", license=license,
                      bytes=len(source), sha256=hashlib.sha256(source).hexdigest())
        pin = dict(package="fixture@1", checksum="a" * 64, license="MIT", selected="MIT",
                   files=[record], upstream=[])
        data = bytearray(64)
        data[:7], data[16:20] = b"\x7fELF\x02\x01\x01", b"\x03\0\x3e\0"
        data.extend(b"\0".join(name.encode() for name in names) + b"\0")
        return dict(data=bytes(data), material={"fixture@1": {"protocol.xml": source}}), dict(packages={"fixture@1": pin})

    def test_exact_source_matches_and_stages(self):
        names = ["org_kde_kwin_blur", "org_kde_kwin_blur_manager"]
        build, catalog = self.inputs(names)
        for stage in ["original-before-notices", "relinked-before-acceptance"]:
            result = desktop.protocol_observations(build, catalog, "x86_64-unknown-linux-gnu", stage)
            self.assertEqual(result["stage"], stage)
            self.assertEqual(result["kde"]["catalog_matches"], names)
            self.assertEqual(result["kde"]["missing_expected"], [])
            self.assertEqual(result["protocols"][0]["interfaces"], [
                dict(name=names[0], utf8_count=2, nul_count=1), dict(name=names[1], utf8_count=1, nul_count=1)])
            self.assertEqual(result["protocols"][0]["xml_sha256"], catalog["packages"]["fixture@1"]["files"][0]["sha256"])
        arm = bytearray(build["data"])
        arm[18:20] = b"\xb7\0"
        report = desktop.protocol_observations({**build, "data": bytes(arm)}, catalog,
                                               "aarch64-unknown-linux-gnu", "original-before-notices")
        self.assertEqual(report["target"], "aarch64-unknown-linux-gnu")

    def test_new_and_missing_matches_keep_kde_gate_closed(self):
        for names in [["org_kde_kwin_blur_manager"],
                      ["org_kde_kwin_blur", "org_kde_kwin_blur_manager", "org_kde_extra"]]:
            build, catalog = self.inputs(names)
            result = desktop.protocol_observations(build, catalog, "x86_64-unknown-linux-gnu", "original-before-notices")
            self.assertTrue(result["kde"]["missing_expected"] or result["kde"]["unexpected_catalog_matches"])
            with self.assertRaisesRegex(ValueError, "unexpected KDE binary interfaces"):
                desktop.kde_interfaces(build["data"])

    def test_source_identifier_display_grammar(self):
        build, catalog = self.inputs(["_wl_fullscreen_shell", "_wl_fullscreen_shell_mode_feedback"])
        report = desktop.protocol_observations(build, catalog, "x86_64-unknown-linux-gnu", "original-before-notices")
        self.assertEqual(len(report["protocols"][0]["interfaces"]), 2)
        for name in ["bad/name", "bad.name", "bad-name", "bad value", "<unsafe>", "0bad", ""]:
            build, catalog = self.inputs([name])
            with self.assertRaises((ValueError, desktop.ET.ParseError)):
                desktop.protocol_observations(build, catalog, "x86_64-unknown-linux-gnu", "original-before-notices")

    def test_unknown_binary_names_are_bounded_fingerprints(self):
        build, catalog = self.inputs(["org_kde_kwin_blur", "org_kde_kwin_blur_manager"])
        unknown = [f"org_kde_unlisted_{n}".encode() for n in range(40)]
        build["data"] += b"\0".join(unknown) + b"\0/private/not-for-output\0"
        output = io.StringIO()
        with redirect_stdout(output):
            desktop.emit_protocol_diagnostics(build, catalog, "x86_64-unknown-linux-gnu", "relinked-before-acceptance")
        lines = [desktop.json.loads(line) for line in output.getvalue().splitlines()]
        self.assertEqual(lines[0]["stage"], "relinked-before-acceptance")
        self.assertEqual(lines[0]["kde"]["unknown_distinct"], 40)
        self.assertEqual(len(lines[0]["kde"]["unknown_fingerprints"]), 32)
        self.assertEqual(lines[0]["kde"]["omitted_fingerprints"], 8)
        self.assertNotIn("org_kde_unlisted_", output.getvalue())
        self.assertNotIn("/private/not-for-output", output.getvalue())
        with self.assertRaisesRegex(ValueError, "unexpected KDE binary interfaces"):
            desktop.kde_interfaces(build["data"])

    def test_unknown_and_mismatched_sources_fail_without_output(self):
        for cause in ["package", "member", "digest", "class", "checksum"]:
            build, catalog = self.inputs(["org_kde_kwin_blur"])
            if cause == "package":
                catalog["packages"] = {}
            elif cause == "member":
                build["material"]["fixture@1"]["unlisted.xml"] = b"not allowed"
            elif cause == "digest":
                original = build["material"]["fixture@1"]["protocol.xml"]
                build["material"]["fixture@1"]["protocol.xml"] = b"X" + original[1:]
            elif cause == "class":
                catalog["packages"]["fixture@1"]["files"][0]["license"] = "unlisted-class"
            else:
                catalog["packages"]["fixture@1"]["checksum"] = "bad"
            output = io.StringIO()
            with redirect_stdout(output), self.assertRaises(ValueError):
                desktop.emit_protocol_diagnostics(build, catalog, "x86_64-unknown-linux-gnu", "original-before-notices")
            self.assertEqual(output.getvalue(), "")

    def test_unapproved_notice_gate_still_precedes_distribution(self):
        build, catalog = self.inputs(["org_kde_kwin_blur", "org_kde_kwin_blur_manager"], license="unknown")
        extra, extra_catalog = self.inputs(["another_public_interface"], license="MIT-CMU")
        record = {**extra_catalog["packages"]["fixture@1"]["files"][0], "path": "more.xml"}
        catalog["packages"]["fixture@1"]["files"].append(record)
        build["material"]["fixture@1"]["more.xml"] = extra["material"]["fixture@1"]["protocol.xml"]
        build["data"] += b"another_public_interface\0"
        build.update(compiled={"fixture@1": [dict(features=[])]}, packages={"fixture@1": {}},
                     report=dict(package="rtklib2-gui", binary="rtklib2-gui"))
        cli = dict(data=build["data"], material={}, compiled={}, generated=[], links=[],
                   report=dict(package="rtklib2-cli", binary="rtklib2"))
        with tempfile.TemporaryDirectory() as folder:
            root = Path(folder) / "source"
            (root / ".github").mkdir(parents=True)
            (root / "Cargo.toml").write_text('[workspace.package]\nversion="0.3.0"\n')
            (root / "Cargo.lock").write_text('version=4\npackage=[]\n')
            (root / ".github/notices.json").write_bytes(desktop.json_bytes(dict(schema=1, upstream={}, **catalog)))
            args = desktop.argparse.Namespace(ci=False, head="a" * 40, target="x86_64-unknown-linux-gnu",
                                              scratch=Path(folder) / "build", output=Path(folder) / "output",
                                              notice_cache=None, offline=True)
            command = desktop.subprocess.CompletedProcess([], 0, stdout=b"host: x86_64-unknown-linux-gnu\nrelease: 1.100.1\n")
            output = io.StringIO()
            with mock.patch("desktop.ROOT", root), mock.patch("desktop.source_head"), \
                    mock.patch("desktop.command", return_value=command), \
                    mock.patch("desktop.build_program", side_effect=[cli, build]), \
                    mock.patch("desktop.clean_relink") as relink, mock.patch("desktop.distribute") as distribute, \
                    mock.patch.dict(desktop.os.environ, {}, clear=True), redirect_stdout(output), \
                    self.assertRaisesRegex(ValueError, "unapproved reached protocol terms"):
                desktop.run_build(args)
            rows = [desktop.json.loads(line) for line in output.getvalue().splitlines()]
            self.assertEqual(rows[0]["stage"], "original-before-notices")
            self.assertEqual(rows[0]["protocol_count"], 2)
            self.assertEqual({row["license"] for row in rows[1:]}, {"unknown", "MIT-CMU"})
            relink.assert_not_called()
            distribute.assert_not_called()
            self.assertFalse(args.output.exists())


if __name__ == "__main__":
    unittest.main()
