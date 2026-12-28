"""Make ready-to-start packages of the desktop program from the checked archives.

Python 3 standard library only. Nothing is compiled here."""

import argparse
import base64
import contextlib
import io
import json
import os
from pathlib import Path
import plistlib
import re
import secrets
import shutil
import struct
import subprocess
import tarfile
import tempfile
import time
import zipfile

import desktop
from desktop import require, sha256


# Name of the program in the archives and in the packages.
PROGRAM = "rtklib2-gui"
# Name that a user sees in menus and on the window.
TITLE = "rtklib2 GUI"
RETENTION_DAYS = 1
ASSETS = desktop.ROOT / "crates/rtklib2-gui/assets"

# Libraries that the Linux program loads at run time, and their packages in Ubuntu
# 22.04 and newer.
LINUX_LIBRARIES = {
    "libX11.so.6": "libx11-6",
    "libX11-xcb.so.1": "libx11-xcb1",
    "libXcursor.so.1": "libxcursor1",
    "libXi.so.6": "libxi6",
    "libxcb.so.1": "libxcb1",
    "libxkbcommon.so.0": "libxkbcommon0",
    "libxkbcommon-x11.so.0": "libxkbcommon-x11-0",
    "libwayland-client.so.0": "libwayland-client0",
    "libwayland-egl.so.1": "libwayland-egl1",
    "libEGL.so.1": "libegl1",
    "libfontconfig.so.1": "libfontconfig1",
    "libdbus-1.so.3": "libdbus-1-3",
}
# Used when present: Vulkan drawing and the file dialog of the desktop.
RECOMMENDS = "libvulkan1, mesa-vulkan-drivers, xdg-desktop-portal"
DEB_CPU = {"x86_64-unknown-linux-gnu": "amd64", "aarch64-unknown-linux-gnu": "arm64"}
ICON_SIZES = (16, 32, 48, 256)
MAINTAINER = "rtklib2 developers <https://github.com/dark-defence/rtklib2-rust/issues>"
DESKTOP_ENTRY = f"""[Desktop Entry]
Type=Application
Name={TITLE}
Comment=Desktop program for u-blox receivers, recordings and tracks
Exec={PROGRAM}
Icon={PROGRAM}
Terminal=false
Categories=Science;Geoscience;
StartupWMClass={PROGRAM}
"""
# Test systems, never part of a package: official Ubuntu images by digest.
UBUNTU_IMAGES = (
    "ubuntu:22.04@sha256:f8094bc50f643efc04935a4bc01e4050c7e117cfaefc6653c8215aa876f7762f",
    "ubuntu:26.04@sha256:a8417def3fc37c2d8cf513fe69ef871d415a45a27847779fae461c5047710edd",
)
CONTAINER_TIMEOUT_SECONDS = 900
DEB_CHECKS = ["install with no recommended packages", "libraries found", "version of the installed program",
              "desktop file and icons", "window under Xvfb, class of the window, still running after 10 s",
              "removal"]
# Runs as root in a clean container. Arguments: package file, version.
DEB_CHECK_SCRIPT = f"""set -euo pipefail
export DEBIAN_FRONTEND=noninteractive
apt-get update -q
apt-get install -y -q --no-install-recommends "/pkg/$1"
loaded=$(ldconfig -p)
for library in {" ".join(LINUX_LIBRARIES)}; do
  grep -qF -- "$library (" <<< "$loaded" || {{ echo "missing library: $library"; exit 1; }}
done
test "$({PROGRAM} --version)" = "{PROGRAM} $2"
# Tools of the check come after the checks of what the package itself pulls in.
apt-get install -y -q --no-install-recommends desktop-file-utils xvfb x11-utils
desktop-file-validate /usr/share/applications/{PROGRAM}.desktop
grep -qx 'Name={TITLE}' /usr/share/applications/{PROGRAM}.desktop
for size in {" ".join(map(str, ICON_SIZES))}; do
  test -s "/usr/share/icons/hicolor/${{size}}x${{size}}/apps/{PROGRAM}.png"
done
Xvfb :99 -screen 0 1280x800x24 > /tmp/xvfb.log 2>&1 &
export DISPLAY=:99
for attempt in $(seq 30); do xdpyinfo > /dev/null 2>&1 && break; sleep 1; done
{PROGRAM} > /tmp/program.log 2>&1 &
program=$!
shown=
for attempt in $(seq 60); do
  kill -0 "$program" 2> /dev/null || break
  if [[ $(xwininfo -name '{TITLE}' 2> /dev/null) == *IsViewable* ]]; then shown=1; break; fi
  sleep 1
done
cat /tmp/program.log
test -n "$shown" || {{ echo "the window did not come up"; exit 1; }}
sleep 10
kill -0 "$program"
xprop -name '{TITLE}' WM_CLASS | grep -F '"{PROGRAM}"'
kill "$program"
timeout 60 apt-get remove -y -q {PROGRAM}
test ! -e /usr/bin/{PROGRAM}
test ! -e /usr/share/applications/{PROGRAM}.desktop
"""

MAC_TARGETS = ("x86_64-apple-darwin", "aarch64-apple-darwin")
# Fixed after the first release: macOS knows the program by it.
BUNDLE_ID = "io.github.dark-defence.rtklib2-gui"
APP = f"{TITLE}.app"
MINIMUM_MACOS = "11.0"
# Apple mach-o/fat.h: the header of a program for more than one CPU type, and one
# entry for each type (cpu type, cpu subtype, offset, size, alignment).
FAT_MAGIC = 0xCAFEBABE
FAT_HEADER = struct.Struct(">II")
FAT_ARCH = struct.Struct(">IIIII")
# XNU mach/machine.h, and the name that the tool "arch" uses for the type.
MACHO_CPU = {"x86_64-apple-darwin": (0x01000007, "x86_64"), "aarch64-apple-darwin": (0x0100000C, "arm64")}
# Icon file of macOS: type of a PNG picture of 512 by 512 pixels.
ICNS_TYPE_512 = b"ic09"
ICNS_SIDE = 512
# hdiutil fails at times with "Resource busy".
IMAGE_TRIES = 3
IMAGE_RETRY_SECONDS = 10

WINDOWS_TARGETS = ("x86_64-pc-windows-msvc", "aarch64-pc-windows-msvc")
SETUP_SCRIPT = desktop.ROOT / ".github/setup.iss"
# Place of the command line compiler of Inno Setup 6 below the 32-bit program folder.
SETUP_COMPILER = "Inno Setup 6/ISCC.exe"
SETUP_BUILD_CHECKS = ["programs equal those of their archives, with the header of their CPU type",
                      "license texts of both archives are complete"]
# No window and no question, for the setup program and for the removal.
SETUP_SILENT = ("/VERYSILENT", "/SUPPRESSMSGBOXES", "/NORESTART")
SETUP_TIMEOUT_SECONDS = 300
# The first start of PowerShell on a new ARM64 machine can take more than 30 s.
SHELL_TIMEOUT_SECONDS = 300
# The program that removes starts a copy of itself and can end before the copy is done.
REMOVAL_SECONDS = 60
UNINSTALL_KEY = r"Software\Microsoft\Windows\CurrentVersion\Uninstall"
ENTRY_VALUES = ("DisplayName", "DisplayVersion", "DisplayIcon", "InstallLocation", "UninstallString")
UNINSTALLER_FILES = {"unins000.exe", "unins000.dat"}
SHORTCUT_SCRIPT = ("$link = (New-Object -ComObject WScript.Shell).CreateShortcut($env:SHORTCUT); "
                   "ConvertTo-Json @($link.TargetPath, $link.WorkingDirectory)")

# Environment names of the signing values. All five, or none.
SIGNING_NAMES = ("MACOS_CERTIFICATE_P12", "MACOS_CERTIFICATE_PASSWORD", "MACOS_NOTARY_KEY",
                 "MACOS_NOTARY_KEY_ID", "MACOS_NOTARY_ISSUER_ID")
# The kind of certificate for programs that are given out outside the App Store.
IDENTITY = re.compile(r'\b([0-9A-F]{40}) "Developer ID Application: ')
KEYCHAIN_OPEN_SECONDS = 21600
NOTARY_WAIT = "45m"
NOTARY_TIMEOUT_SECONDS = 3000


def program_name(target):
    """File name of the program in the archive of a target."""
    return PROGRAM + (".exe" if desktop.TARGETS[target] == "zip" else "")


def find_artifact(folder, target):
    """The folder of the newest attempt of the run for one target, with its numbers."""
    pattern = re.compile(rf"desktop-{re.escape(desktop.VERSION)}-{re.escape(target)}-(\d+)-(\d+)")
    found = []
    for path in folder.iterdir():
        match = pattern.fullmatch(path.name)
        if match and path.is_dir():
            found.append((int(match[1]), int(match[2]), path))
    require(found, f"missing archive of target: {target}")
    require(len({run for run, _, _ in found}) == 1, "archives of more than one run")
    run, attempt, path = max(found, key=lambda item: item[1])
    return path, run, attempt


def member_data(file, records):
    """Bytes of the members that the record names, with their recorded size and sum."""
    data = {}

    def accept(name, size, read):
        require(name in records and name not in data and size == records[name]["bytes"],
                "archive member differs from the record")
        value = read()
        require(sha256(value) == records[name]["sha256"], "archive member sum differs")
        data[name] = value

    if file.suffix == ".zip":
        with zipfile.ZipFile(file) as archive:
            for item in archive.infolist():
                accept(item.filename, item.file_size, lambda: archive.read(item))
    else:
        with tarfile.open(file, "r:gz") as archive:
            for item in archive:
                require(item.isreg(), "nonregular archive member")
                accept(item.name, item.size, lambda: archive.extractfile(item).read())
    require(set(data) == set(records), "missing archive member")
    return data


def read_source(artifacts, target, head):
    """Check the archive of one target against its record and the run, then read it."""
    folder, run, attempt = find_artifact(artifacts, target)
    name = desktop.archive_name(target)
    require({path.name for path in folder.iterdir()} == {name, name + ".sha256", "verification.json"},
            "unexpected artifact files")
    record = json.loads(desktop.regular_bytes(folder / "verification.json"))
    require(record["head"] == head and record["version"] == desktop.VERSION and record["target"] == target,
            "archive record is from another run")
    file = folder / name
    data = desktop.regular_bytes(file)
    digest = sha256(data)
    require(record["archive"] == dict(name=name, bytes=len(data), sha256=digest), "archive sum differs")
    require(desktop.regular_bytes(folder / (name + ".sha256")) == f"{digest}  {name}\n".encode(),
            "archive checksum file differs")
    records = {item["path"]: item for item in record["members"]}
    require(len(records) == len(record["members"]), "duplicate member in the record")
    payload = member_data(file, records)
    # The same rules as at the build: names, modes and no extra file data.
    desktop.read_archive(file, payload, {path: int(item["mode"], 8) for path, item in records.items()})
    prefix = f"rtklib2-{desktop.VERSION}-{target}/"
    require(all(path.startswith(prefix) for path in payload), "unexpected archive folder")
    files = {path[len(prefix):]: value for path, value in payload.items()}
    report = json.loads(files["build.json"])
    require(report["head"] == head and report["version"] == desktop.VERSION and report["target"] == target,
            "program build is from another run")
    desktop.executable_header(files[program_name(target)], target)
    return dict(target=target, files=files, report=report, run=run, attempt=attempt,
                archive=name, sha256=digest)


def archive_texts(source):
    """License texts of one archive, complete by its own list."""
    files = source["files"]
    texts = {name: data for name, data in files.items()
             if name in ("LICENSE", "notices.json") or name.startswith("notices/")}
    require("LICENSE" in texts and "notices.json" in texts, "missing license texts")
    catalog = json.loads(texts["notices.json"])
    library = catalog["rust_standard_library"]
    listed = [item for package in catalog["packages"] for item in package["notices"]]
    for item in [*listed, library, *library["supplementary"]]:
        require(item["file"] in texts and sha256(texts[item["file"]]) == item["sha256"],
                f"notice text is missing or differs: {item['file']}")
    if "linux" in source["target"]:
        require("notices/rebuild.txt" in texts and "notices/kde-blur.xml" in texts, "missing relink texts")
    return texts


def package_texts(sources):
    """Texts of one package. With two CPU types: all texts, and one list for each."""
    result = {}
    for source in sources:
        for name, data in archive_texts(source).items():
            if name == "notices.json" and len(sources) > 1:
                name = f"notices-{source['target'].split('-')[0]}.json"
            require(result.setdefault(name, data) == data, f"two texts with one name: {name}")
    return result


def source_record(source):
    name = program_name(source["target"])
    programs = {name: sha256(source["files"][name])}
    return dict(target=source["target"], run=source["run"], attempt=source["attempt"],
                archive=source["archive"], sha256=source["sha256"], program_sha256_before_signing=programs)


def write_record(output, system, head, package, sources, **facts):
    """The sum file and the record. Call it when the package has its last bytes."""
    data = desktop.regular_bytes(package)
    digest = sha256(data)
    (output / (package.name + ".sha256")).write_bytes(f"{digest}  {package.name}\n".encode("ascii"))
    record = dict(version=desktop.VERSION, head=head, system=system,
                  sources=[source_record(source) for source in sources],
                  package=dict(name=package.name, bytes=len(data), sha256=digest),
                  retention_days=RETENTION_DAYS, **facts)
    name = f"packages-{system}.json"
    (output / name).write_bytes(desktop.json_bytes(record))
    require({path.name for path in output.iterdir()} == {package.name, package.name + ".sha256", name},
            "unexpected package output file")
    return record


def deb_files(source):
    """Files of the .deb as path: (bytes, mode)."""
    files = {f"usr/bin/{PROGRAM}": (source["files"][PROGRAM], 0o755),
             f"usr/share/applications/{PROGRAM}.desktop": (DESKTOP_ENTRY.encode(), 0o644)}
    for size in ICON_SIZES:
        icon = desktop.regular_bytes(ASSETS / f"icon_{size}.png")
        files[f"usr/share/icons/hicolor/{size}x{size}/apps/{PROGRAM}.png"] = (icon, 0o644)
    texts = package_texts([source])
    texts["copyright"] = (texts["LICENSE"] + b"\nTexts for third parties: notices.json and the folder "
                          b"notices beside this file.\n")
    for name, data in texts.items():
        files[f"usr/share/doc/{PROGRAM}/{desktop.safe_name(name)}"] = (data, 0o644)
    return files


def deb_control(source, files):
    glibc = [p["glibc"] for p in source["report"]["programs"] if p["package"] == PROGRAM]
    require(len(glibc) == 1 and re.fullmatch(r"\d+(\.\d+)+", glibc[0]), "missing glibc version of the program")
    depends = [*LINUX_LIBRARIES.values(), "libgcc-s1", f"libc6 (>= {glibc[0]})"]
    size = sum((len(data) + 1023) // 1024 for data, _ in files.values())
    return f"""Package: {PROGRAM}
Version: {desktop.VERSION}
Architecture: {DEB_CPU[source["target"]]}
Maintainer: {MAINTAINER}
Installed-Size: {size}
Depends: {", ".join(depends)}
Recommends: {RECOMMENDS}
Section: science
Priority: optional
Homepage: https://github.com/dark-defence/rtklib2-rust
Description: {TITLE}, desktop program for u-blox receivers
 Shows the fix, signals and satellites of receivers, draws tracks and
 records the data of a receiver.
"""


def write_tree(root, files):
    for name, (data, mode) in files.items():
        path = root / name
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_bytes(data)
        path.chmod(mode)
    for path in [root, *root.rglob("*")]:
        if path.is_dir():
            path.chmod(0o755)


def check_deb_files(data, files):
    """The files inside the built package, as dpkg-deb gives them."""
    found = {}
    with tarfile.open(fileobj=io.BytesIO(data), mode="r:") as archive:
        for item in archive:
            require((item.isdir() or item.isreg()) and item.uid == 0 and item.gid == 0,
                    "unexpected entry in the package")
            if item.isreg():
                found[item.name.removeprefix("./")] = (archive.extractfile(item).read(), item.mode)
    require(found == files, "package content differs")


def build_deb(source, output):
    files = deb_files(source)
    name = f"{PROGRAM}_{desktop.VERSION}_{DEB_CPU[source['target']]}.deb"
    package = output / name
    with tempfile.TemporaryDirectory(prefix="deb-") as folder:
        tree = Path(folder) / "tree"
        control = deb_control(source, files).encode()
        write_tree(tree, {**files, "DEBIAN/control": (control, 0o644)})
        desktop.command(["dpkg-deb", "--root-owner-group", "-Zxz", "--build", str(tree), str(package)])
    check_deb_files(desktop.command(["dpkg-deb", "--fsys-tarfile", str(package)]).stdout, files)
    return package


def run_logged(args, timeout):
    """Like desktop.command, but the output goes to the log. Never for secrets."""
    result = subprocess.run(args, timeout=timeout)
    require(result.returncode == 0, f"command failed: {Path(args[0]).name}")


def check_deb(package, image):
    run_logged(["docker", "run", "--rm", "--volume", f"{package.parent}:/pkg:ro", image,
                "bash", "-c", DEB_CHECK_SCRIPT, "check", package.name, desktop.VERSION], CONTAINER_TIMEOUT_SECONDS)


def make_deb(args):
    source = read_source(args.artifacts, args.target, args.head)
    args.output.mkdir()
    package = build_deb(source, args.output)
    for image in UBUNTU_IMAGES:
        check_deb(package, image)
    tool = desktop.command(["dpkg-deb", "--version"]).stdout.decode().splitlines()[0]
    return write_record(args.output, "linux", args.head, package, [source], signed=False,
                        tools=[tool], images=list(UBUNTU_IMAGES), checks=DEB_CHECKS)


def fat_parts(data):
    """The program of each CPU type inside a universal program."""
    require(len(data) >= FAT_HEADER.size, "short universal program")
    magic, count = FAT_HEADER.unpack_from(data)
    require(magic == FAT_MAGIC and FAT_HEADER.size + count * FAT_ARCH.size <= len(data),
            "not a universal program")
    parts = {}
    for index in range(count):
        cpu, _, offset, size, _ = FAT_ARCH.unpack_from(data, FAT_HEADER.size + index * FAT_ARCH.size)
        require(cpu not in parts and offset + size <= len(data), "bad part of the universal program")
        parts[cpu] = data[offset:offset + size]
    return parts


def check_universal(data, sources):
    """Each part is, byte for byte, the program of the archive of its CPU type."""
    parts = fat_parts(data)
    expected = {MACHO_CPU[source["target"]][0]: source["files"][PROGRAM] for source in sources}
    require(set(parts) == set(expected), "wrong CPU types in the universal program")
    require(parts == expected, "a part of the universal program differs from its archive")


def icns(png):
    """An icon file with one picture (Apple icon image format)."""
    require(png[:8] == b"\x89PNG\r\n\x1a\n" and png[12:16] == b"IHDR"
            and struct.unpack_from(">II", png, 16) == (ICNS_SIDE, ICNS_SIDE), "wrong icon picture")
    entry = ICNS_TYPE_512 + struct.pack(">I", 8 + len(png)) + png
    return b"icns" + struct.pack(">I", 8 + len(entry)) + entry


def info_plist():
    return plistlib.dumps(dict(
        CFBundleDevelopmentRegion="en", CFBundleDisplayName=TITLE, CFBundleExecutable=PROGRAM,
        CFBundleIconFile=f"{PROGRAM}.icns", CFBundleIdentifier=BUNDLE_ID,
        CFBundleInfoDictionaryVersion="6.0", CFBundleName=TITLE, CFBundlePackageType="APPL",
        CFBundleShortVersionString=desktop.VERSION, CFBundleVersion=desktop.VERSION,
        LSMinimumSystemVersion=MINIMUM_MACOS, NSHighResolutionCapable=True))


def build_app(sources, stage, scratch):
    """The bundle in the folder of the disk image, not signed."""
    contents = stage / APP / "Contents"
    files = {"Info.plist": (info_plist(), 0o644),
             f"Resources/{PROGRAM}.icns": (icns(desktop.regular_bytes(ASSETS / "icon_macos.png")), 0o644)}
    for name, data in package_texts(sources).items():
        files[f"Resources/{desktop.safe_name(name)}"] = (data, 0o644)
    write_tree(contents, files)
    thin = []
    for source in sources:
        path = scratch / f"{PROGRAM}-{source['target']}"
        path.write_bytes(source["files"][PROGRAM])
        thin.append(str(path))
    program = contents / "MacOS" / PROGRAM
    program.parent.mkdir()
    desktop.command(["lipo", "-create", *thin, "-output", str(program)])
    program.chmod(0o755)
    check_universal(desktop.regular_bytes(program), sources)
    return stage / APP


def app_files(app):
    return {path.relative_to(app).as_posix(): path.read_bytes() for path in app.rglob("*") if path.is_file()}


def sign_ad_hoc(app):
    """A signature with no identity: without it macOS calls the bundle damaged."""
    desktop.command(["codesign", "--force", "--sign", "-", str(app)])


def signing_values(environment):
    """Takes the signing values out of the environment, so that no child process
    gets them. None when there are none; some of the five is an error."""
    values = {name: environment.pop(name, "") for name in SIGNING_NAMES}
    missing = [name for name in SIGNING_NAMES if not values[name].strip()]
    if len(missing) == len(SIGNING_NAMES):
        return None
    require(not missing, "signing values are missing: " + ", ".join(missing))
    return values


def security(*args):
    """The tool "security". Its command line can hold a password, so an error
    names only the action."""
    try:
        return desktop.command(["security", *args], timeout=desktop.STARTUP_TIMEOUT_SECONDS).stdout.decode()
    except (ValueError, subprocess.TimeoutExpired):
        raise ValueError(f"command failed: security {args[0]}") from None


def write_private(file, data):
    """A new file that only this user can read."""
    with os.fdopen(os.open(file, os.O_WRONLY | os.O_CREAT | os.O_EXCL, 0o600), "wb") as out:
        out.write(data)
    return file


class Signer:
    """Signing with the certificate and the check of the image by Apple."""

    def __init__(self, values, keychain, identity, key):
        self.values, self.keychain, self.identity, self.key = values, keychain, identity, key

    def sign(self, path, *options):
        desktop.command(["codesign", "--force", *options, "--timestamp", "--sign", self.identity,
                         "--keychain", str(self.keychain), str(path)])

    def sign_app(self, app):
        self.sign(app, "--options", "runtime")

    def access(self):
        return ["--key", str(self.key), "--key-id", self.values["MACOS_NOTARY_KEY_ID"],
                "--issuer", self.values["MACOS_NOTARY_ISSUER_ID"]]

    def notarize(self, image):
        """Sends the image to Apple and attaches the answer to it. The answer itself
        decides, not only the exit code."""
        try:
            result = subprocess.run(["xcrun", "notarytool", "submit", str(image), *self.access(), "--wait",
                                     "--timeout", NOTARY_WAIT, "--output-format", "json"],
                                    capture_output=True, timeout=NOTARY_TIMEOUT_SECONDS)
        except subprocess.TimeoutExpired:
            raise ValueError("no answer of Apple in time") from None
        try:
            answer = json.loads(result.stdout)
            status, submission = str(answer.get("status")), str(answer.get("id"))
        except (ValueError, AttributeError):
            raise ValueError(f"no readable answer of Apple, exit code {result.returncode}") from None
        if result.returncode != 0 or status != "Accepted":
            # The report of Apple names the files and what is wrong with them.
            with contextlib.suppress(subprocess.TimeoutExpired):
                report = subprocess.run(["xcrun", "notarytool", "log", submission, *self.access()],
                                        capture_output=True, timeout=desktop.STARTUP_TIMEOUT_SECONDS)
                print(report.stdout.decode(errors="replace"), flush=True)
            raise ValueError(f"Apple did not accept the image: {status}, submission {submission}")
        desktop.command(["xcrun", "stapler", "staple", str(image)])
        desktop.command(["xcrun", "stapler", "validate", str(image)])


@contextlib.contextmanager
def open_signer(values):
    """A keychain and key files for this job only, removed at its end."""
    try:
        certificate = base64.b64decode(values["MACOS_CERTIFICATE_P12"])
    except ValueError:
        raise ValueError("MACOS_CERTIFICATE_P12 is not base64 text") from None
    folder = Path(tempfile.mkdtemp(prefix="signing-"))
    keychain, password = folder / "signing.keychain-db", secrets.token_hex(24)
    before = [line.strip().strip('"') for line in security("list-keychains", "-d", "user").splitlines()]
    try:
        file = write_private(folder / "certificate.p12", certificate)
        security("create-keychain", "-p", password, str(keychain))
        security("set-keychain-settings", "-lut", str(KEYCHAIN_OPEN_SECONDS), str(keychain))
        security("unlock-keychain", "-p", password, str(keychain))
        security("import", str(file), "-k", str(keychain), "-f", "pkcs12",
                 "-P", values["MACOS_CERTIFICATE_PASSWORD"], "-T", "/usr/bin/codesign")
        security("set-key-partition-list", "-S", "apple-tool:,apple:", "-s", "-k", password, str(keychain))
        security("list-keychains", "-d", "user", "-s", str(keychain), *before)
        found = set(IDENTITY.findall(security("find-identity", "-v", "-p", "codesigning", str(keychain))))
        require(len(found) == 1, "the certificate file needs one valid Developer ID Application identity")
        key = write_private(folder / "notary.p8", values["MACOS_NOTARY_KEY"].encode())
        yield Signer(values, keychain, found.pop(), key)
    finally:
        for args in (("list-keychains", "-d", "user", "-s", *before), ("delete-keychain", str(keychain))):
            try:
                security(*args)
            except ValueError as error:
                print(error, flush=True)
        shutil.rmtree(folder)


def check_app(app):
    """The list and the signature of a bundle are good, and both parts start."""
    desktop.command(["plutil", "-lint", str(app / "Contents/Info.plist")])
    desktop.command(["codesign", "--verify", "--deep", "--strict", str(app)])
    program = str(app / "Contents/MacOS" / PROGRAM)
    for _, cpu in MACHO_CPU.values():
        result = desktop.command(["arch", f"-{cpu}", program, "--version"],
                                 timeout=desktop.STARTUP_TIMEOUT_SECONDS)
        require(result.stdout == f"{PROGRAM} {desktop.VERSION}\n".encode(), f"wrong version output: {cpu}")


def signed_sums(app):
    data = desktop.regular_bytes(app / "Contents/MacOS" / PROGRAM)
    parts = fat_parts(data)
    return dict(universal=sha256(data),
                **{cpu: sha256(parts[number]) for number, cpu in MACHO_CPU.values()})


def build_image(stage, image):
    os.symlink("/Applications", stage / "Applications")
    for attempt in range(IMAGE_TRIES):
        try:
            desktop.command(["hdiutil", "create", "-volname", TITLE, "-srcfolder", str(stage),
                             "-format", "UDZO", "-ov", str(image)])
            return
        except ValueError:
            if attempt == IMAGE_TRIES - 1:
                raise
            print("hdiutil failed, tried again", flush=True)
            time.sleep(IMAGE_RETRY_SECONDS)


def check_image(image, app, scratch):
    """Take the program out of the mounted image, as a user does, and start it."""
    mount, copy = scratch / "mount", scratch / "copy" / APP
    mount.mkdir()
    desktop.command(["hdiutil", "attach", "-nobrowse", "-readonly", "-mountpoint", str(mount), str(image)])
    try:
        desktop.command(["ditto", str(mount / APP), str(copy)])
    finally:
        desktop.command(["hdiutil", "detach", str(mount)])
    require(app_files(copy) == app_files(app), "the bundle in the disk image differs")
    check_app(copy)
    desktop.command(["open", "-n", "-W", str(copy), "--args", "--version"],
                    timeout=desktop.STARTUP_TIMEOUT_SECONDS)
    return copy


def image_name(signed):
    mark = "" if signed else "-unsigned"
    return f"{PROGRAM}-{desktop.VERSION}-macos-universal{mark}.dmg"


MAC_CHECKS = ["both parts equal the programs of their archives", "plutil -lint",
              "codesign --verify --deep --strict", "version of both parts, from the bundle and from the "
              "mounted image", "start through LaunchServices"]
SIGNED_CHECKS = ["answer of Apple is Accepted", "stapler validate", "spctl --assess of the bundle and the image"]


def make_macos(args):
    sources = [read_source(args.artifacts, target, args.head) for target in MAC_TARGETS]
    args.scratch.mkdir()
    args.output.mkdir()
    stage = args.scratch / "image"
    stage.mkdir()
    signed = args.signing is not None
    with open_signer(args.signing) if signed else contextlib.nullcontext() as signer:
        app = build_app(sources, stage, args.scratch)
        if signed:
            signer.sign_app(app)
        else:
            sign_ad_hoc(app)
        check_app(app)
        programs = signed_sums(app)
        image = args.output / image_name(signed)
        build_image(stage, image)
        if signed:
            signer.sign(image)
            signer.notarize(image)
        copy = check_image(image, app, args.scratch)
        if signed:
            desktop.command(["spctl", "--assess", "--type", "execute", str(copy)])
            desktop.command(["spctl", "--assess", "--type", "open", "--context", "context:primary-signature",
                             str(image)])
        else:
            print("No signing values: the disk image has no certificate and no check by Apple.", flush=True)
    tool = desktop.command(["sw_vers", "-productVersion"]).stdout.decode().strip()
    return write_record(args.output, "macos", args.head, image, sources, signed=signed,
                        program_sha256_after_signing=programs, tools=[f"macOS {tool}"],
                        checks=MAC_CHECKS + (SIGNED_CHECKS if signed else []))


def setup_files(sources):
    """Files that the setup script takes, as path: (bytes, mode)."""
    files = {}
    for source in sources:
        name = program_name(source["target"])
        files[f"{source['target'].split('-')[0]}/{name}"] = (source["files"][name], 0o755)
    for name, data in package_texts(sources).items():
        files[f"texts/{desktop.safe_name(name)}"] = (data, 0o644)
    return files


def setup_name():
    return f"{PROGRAM}-{desktop.VERSION}-windows-setup-unsigned.exe"


def build_setup(sources, output):
    """Runs the compiler of Inno Setup. Returns the package and the compiler version."""
    folder = os.environ.get("ProgramFiles(x86)", "")
    compiler = Path(folder) / SETUP_COMPILER
    require(folder and compiler.is_file(), "Inno Setup 6 is not on this machine")
    package = output / setup_name()
    with tempfile.TemporaryDirectory(prefix="setup-") as stage:
        write_tree(Path(stage), setup_files(sources))
        result = subprocess.run([str(compiler), f"/DVersion={desktop.VERSION}", f"/DStage={stage}",
                                 f"/O{output}", f"/F{package.stem}", str(SETUP_SCRIPT)],
                                capture_output=True, timeout=desktop.BUILD_TIMEOUT_SECONDS)
    log = (result.stdout + result.stderr).decode(errors="replace")
    print(log, flush=True)
    version = re.search(r"Compiler engine version: ([^\r\n]+)", log)
    require(result.returncode == 0 and version, "the setup program was not built")
    return package, version[1]


def make_windows(args):
    sources = [read_source(args.artifacts, target, args.head) for target in WINDOWS_TARGETS]
    args.output.mkdir()
    package, compiler = build_setup(sources, args.output)
    return write_record(args.output, "windows", args.head, package, sources, signed=False,
                        tools=[compiler], checks=SETUP_BUILD_CHECKS)


def find_setup(folder, head, sources):
    """The downloaded setup program and its record. The download makes a folder for
    each artifact only when there is more than one: then the newest attempt counts."""
    record_name = "packages-windows.json"
    if not (folder / record_name).is_file():
        found = [(int(match[1]), path) for path in folder.iterdir()
                 if (match := re.fullmatch(r"package-windows-\d+-(\d+)", path.name))]
        require(found, "missing setup program")
        folder = max(found)[1]
    record = json.loads(desktop.regular_bytes(folder / record_name))
    require(record["head"] == head and record["version"] == desktop.VERSION
            and [item["sha256"] for item in record["sources"]] == [source["sha256"] for source in sources],
            "the setup program is from another run")
    package = folder / setup_name()
    data = desktop.regular_bytes(package)
    require(record["package"] == dict(name=package.name, bytes=len(data), sha256=sha256(data)),
            "setup program sum differs")
    require(desktop.regular_bytes(folder / (package.name + ".sha256"))
            == f"{sha256(data)}  {package.name}\n".encode(), "setup program checksum file differs")
    return package, record


def installed_places():
    """Folder of the program and its Start menu file, for the current user."""
    folder = Path(os.environ["LOCALAPPDATA"]) / "Programs" / TITLE
    menu = Path(os.environ["APPDATA"]) / "Microsoft/Windows/Start Menu/Programs"
    return folder, menu / f"{TITLE}.lnk"


def installed_entry():
    """The entry of the list of installed apps of the current user, or None."""
    import winreg  # Only Windows has it.

    script = SETUP_SCRIPT.read_text(encoding="utf-8")
    app_id = re.search(r"^AppId=([0-9A-F-]+)$", script, re.M)[1]
    try:
        with winreg.OpenKey(winreg.HKEY_CURRENT_USER, f"{UNINSTALL_KEY}\\{app_id}_is1") as key:
            return {name: winreg.QueryValueEx(key, name)[0] for name in ENTRY_VALUES}
    except FileNotFoundError:
        return None


def same_path(first, second):
    first, second = (os.path.normcase(os.path.normpath(path)) for path in (first, second))
    return first == second


def check_installed(source, texts):
    """The installed program, texts, menu file and entry. Returns the entry."""
    folder, shortcut = installed_places()
    name = program_name(source["target"])
    program = folder / name
    found = {path.relative_to(folder).as_posix(): path.read_bytes() for path in folder.rglob("*")
             if path.is_file()}
    require(UNINSTALLER_FILES <= set(found), "no program for the removal")
    require({key: data for key, data in found.items() if key not in UNINSTALLER_FILES}
            == {**texts, name: source["files"][name]}, "installed files differ from the archive")
    result = desktop.command([str(program), "--version"], timeout=desktop.STARTUP_TIMEOUT_SECONDS)
    require(result.stdout.replace(b"\r\n", b"\n") == f"{PROGRAM} {desktop.VERSION}\n".encode(),
            "wrong version output of the installed program")
    require(shortcut.is_file(), "no Start menu entry")
    result = desktop.command(["powershell", "-NoProfile", "-NonInteractive", "-Command", SHORTCUT_SCRIPT],
                             timeout=SHELL_TIMEOUT_SECONDS,
                             env=dict(os.environ, SHORTCUT=str(shortcut)))
    target, working = json.loads(result.stdout)
    require(same_path(target, program) and same_path(working, os.environ["USERPROFILE"]),
            "wrong Start menu entry")
    entry = installed_entry()
    require(entry is not None, "no entry in the installed apps")
    require(entry["DisplayName"] == TITLE and entry["DisplayVersion"] == desktop.VERSION
            and same_path(entry["DisplayIcon"], program) and same_path(entry["InstallLocation"], folder),
            "wrong entry in the installed apps")
    return entry


def left_over():
    folder, shortcut = installed_places()
    places = [("program folder", folder.exists()), ("Start menu entry", shortcut.exists()),
              ("entry in the installed apps", installed_entry() is not None)]
    return [what for what, there in places if there]


def remove_setup(entry):
    run_logged([entry["UninstallString"].strip('"'), *SETUP_SILENT], SETUP_TIMEOUT_SECONDS)
    deadline = time.monotonic() + REMOVAL_SECONDS
    while left := left_over():
        require(time.monotonic() < deadline, "the removal left: " + ", ".join(left))
        time.sleep(1)


def check_setup(args):
    """Installs, starts and removes the setup program on the CPU type of the target."""
    sources = [read_source(args.artifacts, target, args.head) for target in WINDOWS_TARGETS]
    source = sources[WINDOWS_TARGETS.index(args.target)]
    package, record = find_setup(args.packages, args.head, sources)
    texts = package_texts(sources)
    require(not left_over(), "the program is installed before the check")
    install = [str(package), *SETUP_SILENT, "/SP-"]
    run_logged(install, SETUP_TIMEOUT_SECONDS)
    check_installed(source, texts)
    # A second install over the first one writes the program again.
    (installed_places()[0] / program_name(args.target)).write_bytes(b"old program")
    run_logged(install, SETUP_TIMEOUT_SECONDS)
    remove_setup(check_installed(source, texts))
    return record


def main(arguments=None):
    parser = argparse.ArgumentParser(description=__doc__)
    systems = parser.add_subparsers(dest="system", required=True)
    deb = systems.add_parser("deb", help="Build and check the .deb of one CPU type.")
    deb.add_argument("--target", required=True, choices=DEB_CPU)
    deb.set_defaults(make=make_deb)
    macos = systems.add_parser("macos", help="Build and check the universal disk image.")
    macos.add_argument("--scratch", type=Path, required=True, help="A new folder for work files.")
    macos.set_defaults(make=make_macos)
    windows = systems.add_parser("windows", help="Build the Windows setup program.")
    windows.set_defaults(make=make_windows)
    for system in (deb, macos, windows):
        system.add_argument("--output", type=Path, required=True)
    check = systems.add_parser("check-setup", help="Install, start and remove the Windows setup program.")
    check.add_argument("--target", required=True, choices=WINDOWS_TARGETS)
    check.add_argument("--packages", type=Path, required=True)
    check.set_defaults(make=check_setup, output=None)
    for system in systems.choices.values():
        system.add_argument("--artifacts", type=Path, required=True)
        system.add_argument("--head", required=True)
    args = parser.parse_args(arguments)
    if args.system == "macos":
        # Before any other program starts.
        args.signing = signing_values(os.environ)
        args.scratch = args.scratch.resolve()
    elif args.system == "check-setup":
        args.packages = args.packages.resolve()
    args.artifacts = args.artifacts.resolve()
    desktop.source_head(args.head)
    if args.output is not None:
        args.output = args.output.resolve()
        require(not args.output.exists(), "package output folder already exists")
    record = args.make(args)
    print(json.dumps(dict(result="PASS", head=args.head, package=record["package"])))


if __name__ == "__main__":
    main()
