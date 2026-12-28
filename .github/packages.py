"""Make ready-to-start packages of the desktop program from the checked archives.

Python 3 standard library only. Nothing is compiled here."""

import argparse
import io
import json
import os
from pathlib import Path
import plistlib
import re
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
    desktop.executable_header(files[PROGRAM], target)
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
    programs = {PROGRAM: sha256(source["files"][PROGRAM])}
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


def make_macos(args):
    sources = [read_source(args.artifacts, target, args.head) for target in MAC_TARGETS]
    args.scratch.mkdir()
    args.output.mkdir()
    stage = args.scratch / "image"
    stage.mkdir()
    app = build_app(sources, stage, args.scratch)
    sign_ad_hoc(app)
    check_app(app)
    programs = signed_sums(app)
    image = args.output / image_name(signed=False)
    build_image(stage, image)
    check_image(image, app, args.scratch)
    print("No signing values: the disk image has no certificate and no check by Apple.", flush=True)
    tool = desktop.command(["sw_vers", "-productVersion"]).stdout.decode().strip()
    return write_record(args.output, "macos", args.head, image, sources, signed=False,
                        program_sha256_after_signing=programs, tools=[f"macOS {tool}"], checks=MAC_CHECKS)


def main(arguments=None):
    parser = argparse.ArgumentParser(description=__doc__)
    systems = parser.add_subparsers(dest="system", required=True)
    deb = systems.add_parser("deb", help="Build and check the .deb of one CPU type.")
    deb.add_argument("--target", required=True, choices=DEB_CPU)
    deb.set_defaults(make=make_deb)
    macos = systems.add_parser("macos", help="Build and check the universal disk image.")
    macos.add_argument("--scratch", type=Path, required=True, help="A new folder for work files.")
    macos.set_defaults(make=make_macos)
    for system in systems.choices.values():
        system.add_argument("--artifacts", type=Path, required=True)
        system.add_argument("--head", required=True)
        system.add_argument("--output", type=Path, required=True)
    args = parser.parse_args(arguments)
    args.artifacts, args.output = args.artifacts.resolve(), args.output.resolve()
    desktop.source_head(args.head)
    require(not args.output.exists(), "package output folder already exists")
    if args.system == "macos":
        args.scratch = args.scratch.resolve()
    record = args.make(args)
    print(json.dumps(dict(result="PASS", head=args.head, package=record["package"])))


if __name__ == "__main__":
    main()
