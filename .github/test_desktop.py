"""Archive rules from the accepted file list and ZIP, tar and executable formats."""

import io
from pathlib import Path
import tempfile
import tarfile
import unittest
import zipfile

import desktop


class ArchiveTests(unittest.TestCase):
    def test_six_formats_and_modes(self):
        with tempfile.TemporaryDirectory() as folder:
            for target in desktop.TARGETS:
                with self.subTest(target=target):
                    payload = {"bin/program": b"program", "LICENSE": b"terms"}
                    modes = {"bin/program": 0o755, "LICENSE": 0o644}
                    archive = Path(folder) / desktop.archive_name(target)
                    desktop.make_archive(archive, payload, modes)
                    self.assertEqual(desktop.read_archive(archive, payload, modes), payload)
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


if __name__ == "__main__":
    unittest.main()
