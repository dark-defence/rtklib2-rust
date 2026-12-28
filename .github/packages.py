"""Make ready-to-start packages of the desktop program from the checked archives.

Python 3 standard library only. Nothing is compiled here."""

import argparse
import io
import json
import os
from pathlib import Path
import re
import subprocess
import tarfile
import tempfile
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


def main(arguments=None):
    parser = argparse.ArgumentParser(description=__doc__)
    systems = parser.add_subparsers(dest="system", required=True)
    deb = systems.add_parser("deb", help="Build and check the .deb of one CPU type.")
    deb.add_argument("--target", required=True, choices=DEB_CPU)
    deb.set_defaults(make=make_deb)
    for system in systems.choices.values():
        system.add_argument("--artifacts", type=Path, required=True)
        system.add_argument("--head", required=True)
        system.add_argument("--output", type=Path, required=True)
    args = parser.parse_args(arguments)
    args.artifacts, args.output = args.artifacts.resolve(), args.output.resolve()
    desktop.source_head(args.head)
    require(not args.output.exists(), "package output folder already exists")
    record = args.make(args)
    print(json.dumps(dict(result="PASS", head=args.head, package=record["package"])))


if __name__ == "__main__":
    main()
