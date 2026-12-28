"""Package rules from made-up archives, file trees and mocked system tools."""

import hashlib
import json
from pathlib import Path
import struct
import tempfile
import unittest
from unittest import mock

import desktop
import packages


HEAD = "a" * 40
LINUX = "x86_64-unknown-linux-gnu"


def fake_program(target, mark=b""):
    """A header that passes the check of the program type, then some bytes."""
    arm = target.startswith("aarch64-")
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
            "build.json": json.dumps(report).encode(), "rtklib2-gui": fake_program(target)}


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


if __name__ == "__main__":
    unittest.main()
