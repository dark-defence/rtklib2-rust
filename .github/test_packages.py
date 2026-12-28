"""Package rules from made-up archives, file trees and mocked system tools."""

import argparse
import base64
import contextlib
from contextlib import redirect_stdout
import io
import json
import os
from pathlib import Path
import plistlib
import shutil
import struct
import subprocess
import tempfile
import unittest
from unittest import mock

import desktop
import packages


HEAD = "a" * 40
LINUX = "x86_64-unknown-linux-gnu"
WINDOWS = ("x86_64-pc-windows-msvc", "aarch64-pc-windows-msvc")


def fake_program(target, mark=b""):
    """A header that passes the check of the program type, then some bytes."""
    arm = target.startswith("aarch64-")
    if "windows" in target:
        # "MZ", offset of the PE header at 0x3c, then the COFF header and PE32+.
        data = bytearray(512)
        data[:2], data[128:132] = b"MZ", b"PE\0\0"
        struct.pack_into("<I", data, 0x3C, 128)
        desktop.COFF_HEADER.pack_into(data, 132, 0xAA64 if arm else 0x8664, 0, 0, 0, 0, 240, 2)
        struct.pack_into("<H", data, 152, 0x20B)
        return bytes(data) + b"program " + target.encode() + mark
    if "linux" in target:
        ident = b"\x7fELF\x02\x01\x01".ljust(16, b"\0")
        header = desktop.ELF_HEADER.pack(ident, 2, 183 if arm else 62, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0)
    else:
        machine = 0x0100000C if arm else 0x01000007
        header = desktop.MACH_HEADER.pack(0xFEEDFACF, machine, 0, 2, 0, 0, 0, 0).ljust(64, b"\0")
    return header + b"program " + target.encode() + mark


def archive_files(target):
    """Files of an archive with a list that names each notice text."""
    notices = {"notices/terms.txt": b"terms", "notices/rust.html": b"rust", "notices/extra.txt": b"extra"}
    if "linux" in target:
        notices.update({"notices/rebuild.txt": b"rebuild", "notices/kde-blur.xml": b"<blur/>"})
    item = lambda name: dict(file=name, sha256=desktop.sha256(notices[name]))
    catalog = dict(packages=[dict(notices=[item("notices/terms.txt")])],
                   rust_standard_library=dict(item("notices/rust.html"), supplementary=[item("notices/extra.txt")]))
    report = dict(head=HEAD, version=desktop.VERSION, target=target,
                  programs=[dict(package="rtklib2-gui", glibc="2.34")])
    return {"LICENSE": b"license", "notices.json": json.dumps(catalog).encode(), **notices,
            "build.json": json.dumps(report).encode(), packages.program_name(target): fake_program(target)}


def write_artifact(folder, target, attempt=1, run=7, files=None, head=HEAD, **change):
    """One downloaded artifact folder, as the archive jobs upload it."""
    directory = folder / f"desktop-{desktop.VERSION}-{target}-{run}-{attempt}"
    directory.mkdir(parents=True)
    prefix = f"rtklib2-{desktop.VERSION}-{target}/"
    payload = {prefix + name: data for name, data in (files or archive_files(target)).items()}
    modes = {name: 0o755 if name.endswith("rtklib2-gui") else 0o644 for name in payload}
    archive = directory / desktop.archive_name(target)
    desktop.make_archive(archive, payload, modes)
    data = archive.read_bytes()
    record = dict(version=desktop.VERSION, target=target, head=head,
                  archive=dict(name=archive.name, bytes=len(data), sha256=desktop.sha256(data)),
                  members=[dict(path=name, bytes=len(value), sha256=desktop.sha256(value), mode=oct(modes[name]))
                           for name, value in payload.items()])
    record.update(change)
    (directory / "verification.json").write_text(json.dumps(record))
    (directory / (archive.name + ".sha256")).write_bytes(
        f"{desktop.sha256(data)}  {archive.name}\n".encode())
    return directory


class SourceTests(unittest.TestCase):
    def setUp(self):
        folder = tempfile.TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        self.folder = Path(folder.name)

    def read(self, target=LINUX):
        return packages.read_source(self.folder, target, HEAD)

    def test_the_highest_attempt_counts_as_a_number(self):
        for attempt in (9, 10):
            files = dict(archive_files(LINUX), LICENSE=b"attempt %d" % attempt)
            write_artifact(self.folder, LINUX, attempt, files=files)
        source = self.read()
        self.assertEqual((source["attempt"], source["files"]["LICENSE"]), (10, b"attempt 10"))
        write_artifact(self.folder, LINUX, run=8)
        with self.assertRaisesRegex(ValueError, "more than one run"):
            self.read()

    def test_a_changed_archive_or_record_is_refused(self):
        other = "aarch64-unknown-linux-gnu"
        with self.assertRaisesRegex(ValueError, "missing archive"):
            self.read(other)
        cases = [("another run", dict(head="b" * 40)), ("another run", dict(version="0.0.0"))]
        for index, (message, change) in enumerate(cases):
            with self.subTest(change=change):
                write_artifact(self.folder / str(index), LINUX, **change)
                with self.assertRaisesRegex(ValueError, message):
                    packages.read_source(self.folder / str(index), LINUX, HEAD)
        directory = write_artifact(self.folder, LINUX)
        sidecar = directory / (desktop.archive_name(LINUX) + ".sha256")
        good = sidecar.read_bytes()
        sidecar.write_bytes(b"0" * 64 + good[64:])
        with self.assertRaisesRegex(ValueError, "checksum file differs"):
            self.read()
        sidecar.write_bytes(good)
        record = json.loads((directory / "verification.json").read_text())
        for message, members in [
                ("member sum", [dict(record["members"][0], sha256="0" * 64), *record["members"][1:]]),
                ("differs from the record", record["members"][1:]),
                ("missing archive member", record["members"] + [dict(record["members"][0], path="x")])]:
            with self.subTest(message=message):
                (directory / "verification.json").write_text(json.dumps(dict(record, members=members)))
                with self.assertRaisesRegex(ValueError, message):
                    self.read()

    def test_a_lost_or_different_notice_is_refused(self):
        sources = []
        for target in ("x86_64-apple-darwin", "aarch64-apple-darwin"):
            write_artifact(self.folder, target)
            sources.append(self.read(target))
        texts = packages.package_texts(sources)
        self.assertEqual(sorted(name for name in texts if name.endswith(".json")),
                         ["notices-aarch64.json", "notices-x86_64.json"])
        self.assertIn("LICENSE", texts)
        sources[1]["files"]["LICENSE"] = b"other"
        with self.assertRaisesRegex(ValueError, "two texts"):
            packages.package_texts(sources)
        del sources[0]["files"]["notices/terms.txt"]
        with self.assertRaisesRegex(ValueError, "missing or differs"):
            packages.package_texts(sources)
        write_artifact(self.folder, LINUX)
        source = self.read()
        del source["files"]["notices/rebuild.txt"]
        with self.assertRaisesRegex(ValueError, "relink"):
            packages.package_texts([source])

class DebTests(unittest.TestCase):
    def source(self, target=LINUX):
        files = archive_files(target)
        report = json.loads(files["build.json"])
        return dict(target=target, files=files, report=report)

    def test_files_modes_and_libraries(self):
        files = packages.deb_files(self.source())
        doc = "usr/share/doc/rtklib2-gui/"
        icons = [f"usr/share/icons/hicolor/{n}x{n}/apps/rtklib2-gui.png" for n in (16, 32, 48, 256)]
        texts = ["LICENSE", "copyright", "notices.json", "notices/terms.txt", "notices/rust.html",
                 "notices/extra.txt", "notices/rebuild.txt", "notices/kde-blur.xml"]
        self.assertEqual(sorted(files), sorted(["usr/bin/rtklib2-gui", "usr/share/applications/rtklib2-gui.desktop",
                                                *icons, *(doc + name for name in texts)]))
        self.assertEqual({name for name, (_, mode) in files.items() if mode == 0o755}, {"usr/bin/rtklib2-gui"})
        self.assertEqual({mode for _, mode in files.values()}, {0o644, 0o755})
        self.assertEqual(files["usr/bin/rtklib2-gui"][0], fake_program(LINUX))
        control = dict(line.split(": ", 1) for line in packages.deb_control(self.source(), files).splitlines()
                       if not line.startswith(" "))
        self.assertEqual(control["Architecture"], "amd64")
        self.assertEqual(control["Depends"].split(", "),
                         ["libx11-6", "libx11-xcb1", "libxcursor1", "libxi6", "libxcb1", "libxkbcommon0",
                          "libxkbcommon-x11-0", "libwayland-client0", "libwayland-egl1", "libegl1",
                          "libfontconfig1", "libdbus-1-3", "libgcc-s1", "libc6 (>= 2.34)"])
        self.assertIn("libvulkan1", control["Recommends"])

    def test_one_name_for_the_window_and_the_desktop_file(self):
        main = (desktop.ROOT / "crates/rtklib2-gui/src/main.rs").read_text(encoding="utf-8")
        self.assertIn('const APP_ID: &str = "rtklib2-gui";', main)
        self.assertIn(".with_app_id(APP_ID)", main)
        entry = packages.deb_files(self.source())["usr/share/applications/rtklib2-gui.desktop"][0].decode()
        self.assertIn("\nStartupWMClass=rtklib2-gui\n", entry)
        self.assertIn("\nTerminal=false\n", entry)

    def test_the_check_runs_in_both_systems_by_digest(self):
        with mock.patch("packages.run_logged") as run:
            for image in packages.UBUNTU_IMAGES:
                packages.check_deb(Path("out") / "a.deb", image)
        images = [call.args[0][5] for call in run.call_args_list]
        self.assertEqual([image.split("@")[0] for image in images], ["ubuntu:22.04", "ubuntu:26.04"])
        for image in images:
            self.assertRegex(image, r"@sha256:[0-9a-f]{64}$")
        for library in packages.LINUX_LIBRARIES:
            self.assertIn(library, packages.DEB_CHECK_SCRIPT)

MAC_TARGETS = ("x86_64-apple-darwin", "aarch64-apple-darwin")


def universal(*programs):
    """A universal program from (cpu type, bytes) pairs, as lipo lays it out."""
    offset = packages.FAT_HEADER.size + len(programs) * packages.FAT_ARCH.size
    head, body = packages.FAT_HEADER.pack(packages.FAT_MAGIC, len(programs)), b""
    for cpu, data in programs:
        head += packages.FAT_ARCH.pack(cpu, 0, offset + len(body), len(data), 0)
        body += data
    return head + body


class MacTests(unittest.TestCase):
    sources = [dict(target=target, files={"rtklib2-gui": fake_program(target)}) for target in MAC_TARGETS]
    parts = [(0x01000007, fake_program(MAC_TARGETS[0])), (0x0100000C, fake_program(MAC_TARGETS[1]))]

    def test_each_part_equals_its_archive(self):
        packages.check_universal(universal(*self.parts), self.sources)
        (first, x86), (second, arm) = self.parts
        for message, parts in [("differs", [(first, arm), (second, x86)]),
                               ("differs", [(first, x86), (second, arm[:-1] + b"?")]),
                               ("CPU types", [*self.parts, (7, b"third")]),
                               ("CPU types", self.parts[:1])]:
            with self.subTest(parts=[cpu for cpu, _ in parts]), self.assertRaisesRegex(ValueError, message):
                packages.check_universal(universal(*parts), self.sources)

    def test_list_and_icon_of_the_bundle(self):
        info = plistlib.loads(packages.info_plist())
        self.assertEqual(info["CFBundleExecutable"], packages.PROGRAM)
        self.assertEqual(info["CFBundleShortVersionString"], desktop.VERSION)
        self.assertEqual(info["CFBundleIdentifier"], "io.github.dark-defence.rtklib2-gui")
        self.assertEqual(info["LSMinimumSystemVersion"], "11.0")
        self.assertTrue(info["NSHighResolutionCapable"])
        png = (packages.ASSETS / "icon_macos.png").read_bytes()
        data = packages.icns(png)
        self.assertEqual((data[:4], data[8:12], struct.unpack(">I", data[4:8])[0]), (b"icns", b"ic09", len(data)))
        self.assertEqual(data[16:], png)
        with self.assertRaisesRegex(ValueError, "icon"):
            packages.icns((packages.ASSETS / "icon_256.png").read_bytes())

def signing_environment():
    values = {name: "secret-" + name.lower() for name in packages.SIGNING_NAMES}
    values["MACOS_CERTIFICATE_P12"] = base64.b64encode(b"certificate").decode()
    return values


class Tools:
    """Stands for the tools of macOS. Keeps the order of the calls."""

    def __init__(self, status="Accepted"):
        self.status, self.calls, self.files = status, [], []

    def __call__(self, args, **kwargs):
        args = [str(arg) for arg in args]
        name = " ".join(args[:3]) if args[0] == "xcrun" else " ".join(args[:2])
        self.calls.append(name)
        out = b""
        if args[0] == "lipo":
            x86, arm = (Path(arg).read_bytes() for arg in args[2:4])
            Path(args[-1]).write_bytes(universal((0x01000007, x86), (0x0100000C, arm)))
        elif args[0] == "arch":
            out = f"rtklib2-gui {desktop.VERSION}\n".encode()
        elif args[:2] == ["hdiutil", "create"]:
            self.stage = Path(args[args.index("-srcfolder") + 1])
            Path(args[-1]).write_bytes(b"image")
        elif args[0] == "ditto":
            app = self.stage / packages.APP
            for name, data in packages.app_files(app).items():
                packages.write_tree(Path(args[2]), {name: (data, 0o644)})
        elif args[:2] == ["security", "find-identity"]:
            out = b'  1) ' + b"AB" * 20 + b' "Developer ID Application: Example (TEAM)"\n'
        elif args[:2] == ["security", "import"]:
            self.files.append(Path(args[2]))
        elif args[:3] == ["xcrun", "notarytool", "submit"]:
            self.files.append(Path(args[args.index("--key") + 1]))
            out = json.dumps(dict(id="1234", status=self.status)).encode()
        elif args[:3] == ["xcrun", "stapler", "staple"]:
            with open(args[-1], "ab") as image:
                image.write(b" and the answer of Apple")
        return subprocess.CompletedProcess(args, 0, stdout=out, stderr=b"")


class SigningTests(unittest.TestCase):
    def make(self, values, tools):
        folder = tempfile.TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        root = Path(folder.name)
        for target in MAC_TARGETS:
            write_artifact(root / "artifacts", target)
        args = argparse.Namespace(artifacts=root / "artifacts", head=HEAD, output=root / "out",
                                  scratch=root / "scratch", signing=values)
        with mock.patch("desktop.command", side_effect=tools), \
                mock.patch("subprocess.run", side_effect=tools), \
                mock.patch("os.symlink"), redirect_stdout(io.StringIO()):
            record = packages.make_macos(args)
        return root, record

    def test_all_five_values_or_none(self):
        self.assertIsNone(packages.signing_values({}))
        self.assertIsNone(packages.signing_values(dict.fromkeys(packages.SIGNING_NAMES, "")))
        environment = dict(signing_environment(), HOME="kept")
        self.assertEqual(packages.signing_values(environment), signing_environment())
        self.assertEqual(environment, dict(HOME="kept"))
        for missing in packages.SIGNING_NAMES:
            values = dict(signing_environment(), **{missing: ""})
            with self.subTest(missing=missing), self.assertRaises(ValueError) as caught:
                packages.signing_values(values)
            self.assertIn(missing, str(caught.exception))
            self.assertNotIn("secret-", str(caught.exception))

    def test_unsigned_image_says_so_in_its_name(self):
        tools = Tools()
        root, record = self.make(None, tools)
        name = f"rtklib2-gui-{desktop.VERSION}-macos-universal-unsigned.dmg"
        self.assertEqual((record["package"]["name"], record["signed"]), (name, False))
        self.assertIn("codesign --force", tools.calls)
        self.assertFalse([call for call in tools.calls if "notarytool" in call or call.startswith("security")])

    def test_signed_image_and_its_sum(self):
        tools = Tools()
        root, record = self.make(signing_environment(), tools)
        name = f"rtklib2-gui-{desktop.VERSION}-macos-universal.dmg"
        self.assertEqual((record["package"]["name"], record["signed"]), (name, True))
        image = (root / "out" / name).read_bytes()
        self.assertEqual(image, b"image and the answer of Apple")
        self.assertEqual((root / "out" / (name + ".sha256")).read_bytes(),
                         f"{desktop.sha256(image)}  {name}\n".encode())
        order = ["codesign --force", "codesign --verify", "hdiutil create", "codesign --force",
                 "xcrun notarytool submit", "xcrun stapler staple", "xcrun stapler validate",
                 "hdiutil attach", "spctl --assess"]
        calls = iter(tools.calls)
        self.assertTrue(all(step in calls for step in order), tools.calls)
        self.assertIn("security delete-keychain", tools.calls)
        self.assertEqual([file.exists() for file in tools.files], [False, False])

    def test_refused_by_apple_with_exit_code_0(self):
        tools = Tools(status="Invalid")
        with self.assertRaisesRegex(ValueError, "did not accept the image: Invalid"):
            self.make(signing_environment(), tools)
        self.assertNotIn("xcrun stapler staple", tools.calls)
        self.assertIn("security delete-keychain", tools.calls)
        self.assertEqual([file.exists() for file in tools.files], [False, False])

    def test_no_error_shows_a_password(self):
        expired = subprocess.TimeoutExpired(["security", "-P", "secret-password"], 1)
        for error in (expired, ValueError("command failed: security")):
            with mock.patch("desktop.command", side_effect=error), self.assertRaises(ValueError) as caught:
                packages.security("import", "file", "-P", "secret-password")
            self.assertEqual(str(caught.exception), "command failed: security import")
            self.assertTrue(caught.exception.__suppress_context__)

class SetupScriptTests(unittest.TestCase):
    def test_fixed_values_of_the_setup_script(self):
        text = packages.SETUP_SCRIPT.read_text(encoding="utf-8")
        lines = text.splitlines()
        for line in ["AppId=585F161B-47F7-4A09-984E-6A9BEB902A41", "PrivilegesRequired=lowest",
                     "ArchitecturesAllowed=x64compatible or arm64", f"UninstallDisplayName={packages.TITLE}",
                     "UninstallDisplayIcon={app}\\rtklib2-gui.exe"]:
            self.assertIn(line, lines)
        files = [line for line in lines if line.startswith("Source: ")]
        self.assertEqual(len(files), 3)
        for line in files:
            self.assertIn("ignoreversion", line)
        self.assertRegex(files[0], r'\\x86_64\\rtklib2-gui\.exe".*Check: not IsArm64$')
        self.assertRegex(files[1], r'\\aarch64\\rtklib2-gui\.exe".*Check: IsArm64$')
        icon = [line for line in lines if line.startswith("Name: ")]
        self.assertEqual(icon, ['Name: "{autoprograms}\\rtklib2 GUI"; Filename: "{app}\\rtklib2-gui.exe"; '
                                'WorkingDir: "{%USERPROFILE}"'])
        self.assertIn("Flags: postinstall nowait skipifsilent", text)

    def test_the_entry_is_read_by_the_id_of_the_script(self):
        registry = mock.MagicMock()
        registry.QueryValueEx.side_effect = lambda key, name: (name.lower(), 1)
        with mock.patch.dict("sys.modules", winreg=registry):
            self.assertEqual(packages.installed_entry()["DisplayName"], "displayname")
            self.assertEqual(registry.OpenKey.call_args.args[1],
                             "Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\"
                             "585F161B-47F7-4A09-984E-6A9BEB902A41_is1")
            registry.OpenKey.side_effect = FileNotFoundError
            self.assertIsNone(packages.installed_entry())


class FakeWindows:
    """Stands for the compiler, the setup program and the system around them."""

    def __init__(self, root, installs, late_removal=0):
        self.folder = root / "local" / "Programs" / packages.TITLE
        self.shortcut = root / "roaming/Microsoft/Windows/Start Menu/Programs/rtklib2 GUI.lnk"
        self.profile, self.installs, self.late_removal = str(root / "home"), installs, late_removal
        self.environment = dict(LOCALAPPDATA=str(root / "local"), APPDATA=str(root / "roaming"),
                                USERPROFILE=self.profile, **{"ProgramFiles(x86)": str(root / "x86")})
        self.entry, self.calls, self.waits = None, [], None

    def __call__(self, args, **kwargs):
        args = [str(arg) for arg in args]
        self.calls.append(args)
        name, out = Path(args[0]).name, b""
        if name == "ISCC.exe":
            self.staged = packages.app_files(Path(args[2].removeprefix("/DStage=")))
            (Path(args[3].removeprefix("/O")) / (args[4].removeprefix("/F") + ".exe")).write_bytes(b"setup")
            out = b"Compiler engine version: Inno Setup 6.7.1\r\n"
        elif name == packages.setup_name():
            packages.write_tree(self.folder, {path: (data, 0o644) for path, data in self.installs.items()})
            packages.write_tree(self.shortcut.parent, {self.shortcut.name: (b"link", 0o644)})
            self.entry = dict(DisplayName=packages.TITLE, DisplayVersion=desktop.VERSION,
                              DisplayIcon=str(self.folder / "rtklib2-gui.exe"),
                              InstallLocation=str(self.folder) + os.sep,
                              UninstallString=f'"{self.folder / "unins000.exe"}"')
        elif name == "unins000.exe":
            self.waits = self.late_removal
            self.sleep(0)
        elif name == "powershell":
            out = json.dumps([str(self.folder / "rtklib2-gui.exe"), self.profile]).encode()
        else:
            out = f"rtklib2-gui {desktop.VERSION}\r\n".encode()
        return subprocess.CompletedProcess(args, 0, stdout=out, stderr=b"")

    def sleep(self, seconds):
        """The copy of the removal program ends after some waits."""
        if self.waits == 0:
            shutil.rmtree(self.folder)
            self.shortcut.unlink()
            self.entry = None
        if self.waits is not None:
            self.waits -= 1

    @contextlib.contextmanager
    def patched(self):
        with mock.patch.dict(os.environ, self.environment), mock.patch("subprocess.run", side_effect=self), \
                mock.patch("packages.installed_entry", side_effect=lambda: self.entry), \
                mock.patch("time.sleep", side_effect=self.sleep), redirect_stdout(io.StringIO()):
            yield


class SetupTests(unittest.TestCase):
    def setUp(self):
        folder = tempfile.TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        self.root = Path(folder.name)
        for target in WINDOWS:
            write_artifact(self.root / "artifacts", target)
        self.sources = [packages.read_source(self.root / "artifacts", target, HEAD) for target in WINDOWS]
        self.texts = packages.package_texts(self.sources)

    def build(self, output):
        compiler = self.root / "x86" / packages.SETUP_COMPILER
        compiler.parent.mkdir(parents=True, exist_ok=True)
        compiler.write_bytes(b"compiler")
        args = argparse.Namespace(artifacts=self.root / "artifacts", head=HEAD, output=output)
        windows = FakeWindows(self.root, {})
        with windows.patched():
            return windows, packages.make_windows(args)

    def installed(self, target):
        return {**self.texts, "rtklib2-gui.exe": fake_program(target),
                "unins000.exe": b"remove", "unins000.dat": b"list"}

    def check(self, windows, target=WINDOWS[1], packages_folder="out"):
        args = argparse.Namespace(artifacts=self.root / "artifacts", head=HEAD, target=target,
                                  packages=self.root / packages_folder)
        with windows.patched():
            return packages.check_setup(args)

    def test_both_programs_and_texts_go_into_an_unsigned_setup_program(self):
        windows, record = self.build(self.root / "out")
        name = f"rtklib2-gui-{desktop.VERSION}-windows-setup-unsigned.exe"
        self.assertEqual((record["package"]["name"], record["signed"]), (name, False))
        self.assertEqual(record["tools"], ["Inno Setup 6.7.1"])
        self.assertEqual({path: data for path, data in windows.staged.items() if not path.startswith("texts/")},
                         {"x86_64/rtklib2-gui.exe": fake_program(WINDOWS[0]),
                          "aarch64/rtklib2-gui.exe": fake_program(WINDOWS[1])})
        self.assertIn("texts/notices-x86_64.json", windows.staged)
        self.assertIn("texts/notices-aarch64.json", windows.staged)
        self.assertEqual([list(source["program_sha256_before_signing"]) for source in record["sources"]],
                         [["rtklib2-gui.exe"]] * 2)
        os.remove(self.root / "x86" / packages.SETUP_COMPILER)
        with FakeWindows(self.root, {}).patched(), self.assertRaisesRegex(ValueError, "Inno Setup"):
            packages.build_setup(self.sources, self.root / "out")

    def test_install_twice_and_wait_for_a_late_removal(self):
        self.build(self.root / "out")
        windows = FakeWindows(self.root, self.installed(WINDOWS[1]), late_removal=3)
        self.check(windows)
        setup = [call for call in windows.calls if call[0].endswith("setup-unsigned.exe")]
        self.assertEqual([call[1:] for call in setup],
                         [["/VERYSILENT", "/SUPPRESSMSGBOXES", "/NORESTART", "/SP-"]] * 2)
        self.assertLess(windows.waits, 0)
        self.assertFalse(windows.folder.exists())

    def test_wrong_install_or_removal_is_refused(self):
        self.build(self.root / "out")
        cases = [("differ from the archive", self.installed(WINDOWS[0])),
                 ("differ from the archive", dict(self.installed(WINDOWS[1]), **{"more.dll": b""})),
                 ("differ from the archive", {name: data for name, data in self.installed(WINDOWS[1]).items()
                                              if name != "LICENSE"})]
        for message, files in cases:
            with self.subTest(files=sorted(files)), self.assertRaisesRegex(ValueError, message):
                self.check(FakeWindows(self.root, files))
            shutil.rmtree(self.root / "local")
            shutil.rmtree(self.root / "roaming")
        windows = FakeWindows(self.root, self.installed(WINDOWS[1]), late_removal=10**6)
        with mock.patch("packages.REMOVAL_SECONDS", 0), self.assertRaisesRegex(ValueError, "removal left"):
            self.check(windows)

    def test_one_or_two_downloaded_setup_artifacts(self):
        (self.root / "two").mkdir()
        for attempt in (9, 10):
            self.build(self.root / f"two/package-windows-7-{attempt}")
        package, _ = packages.find_setup(self.root / "two", HEAD, self.sources)
        self.assertEqual(package.parent.name, "package-windows-7-10")
        self.assertEqual(packages.find_setup(package.parent, HEAD, self.sources)[0], package)
        package.write_bytes(b"changed")
        with self.assertRaisesRegex(ValueError, "sum differs"):
            packages.find_setup(self.root / "two", HEAD, self.sources)


class WorkflowTests(unittest.TestCase):
    def jobs(self):
        text = (desktop.ROOT / ".github/workflows/ci.yml").read_text(encoding="utf-8")
        blocks = desktop.re.split(r"^  (?=[a-z0-9-]+:\n)", text.split("\njobs:\n", 1)[1], flags=desktop.re.M)
        return text, {block.split(":", 1)[0]: block for block in blocks if block.strip()}

    def test_package_jobs_run_only_by_hand_with_archives(self):
        _, jobs = self.jobs()
        for name, needs in [("packages", "check"), ("package-macos", "[check, check-macos-arm64]"),
                            ("check-setup", "packages")]:
            job = jobs[name]
            gate = desktop.re.findall(r"^    if: >-\n((?:      [^\n]+\n)+)", job, desktop.re.M)
            self.assertEqual([" ".join(block.split()) for block in gate],
                             ["github.repository == 'dark-defence/rtklib2-rust' && "
                              "github.event_name == 'workflow_dispatch' && inputs.desktop_archives == true && "
                              "inputs.fuzz_seconds == '0'"])
            self.assertIn(f"\n    needs: {needs}\n", job)
            lines = ["pattern: desktop-*-${{ github.run_id }}-*", "persist-credentials: false"]
            if name == "check-setup":
                lines.append("pattern: package-windows-${{ github.run_id }}-*")
                self.assertNotIn("upload-artifact", job)
            else:
                lines += ["retention-days: 1", "if-no-files-found: error", "overwrite: false",
                          "${{ github.run_id }}-${{ github.run_attempt }}"]
            for line in lines:
                self.assertIn(line + "\n", job)
            uses = desktop.re.findall(r"uses: (\S+)", job)
            self.assertEqual(len(uses), 3)
            for action in uses:
                self.assertRegex(action, r"@[0-9a-f]{40}$")
            self.assertNotIn("cargo", job)

    def test_the_setup_program_is_built_and_checked_on_windows(self):
        _, jobs = self.jobs()
        self.assertIn("- { os: windows-2025, package: windows }\n", jobs["packages"])
        self.assertIn("name: package-${{ matrix.package }}-${{ github.run_id }}-", jobs["packages"])
        self.assertIn("packages.py windows --head", jobs["packages"])
        self.assertEqual(desktop.re.findall(r"os: (windows[\w-]+), target: (\w+)", jobs["check-setup"]),
                         [("windows-2025", "x86_64"), ("windows-11-arm", "aarch64")])
        self.assertIn("packages.py check-setup --target", jobs["check-setup"])

    def test_secrets_only_in_the_signing_step(self):
        text, jobs = self.jobs()
        step = jobs["package-macos"].split("      - name: Build, sign and check the disk image\n", 1)[1]
        step = step.split("      - ", 1)[0]
        self.assertEqual(desktop.re.findall(r"secrets\.(\w+)", step), list(packages.SIGNING_NAMES))
        self.assertEqual(text.count("secrets."), len(packages.SIGNING_NAMES))
        self.assertIn("\n    environment: ${{ (github.ref == 'refs/heads/main' || github.ref == "
                      "'refs/heads/dev') && 'release-signing' || 'trial-packages' }}\n", jobs["package-macos"])
        self.assertEqual(text.count("environment:"), 1)


if __name__ == "__main__":
    unittest.main()
