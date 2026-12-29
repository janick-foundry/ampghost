"""Puts AmpGhost, the libraries it loads, the settings schema and the icons into <work>/AmpGhost.zip."""

import plistlib
import shutil
import subprocess
import sys
import tomllib
from pathlib import Path

APP_ID = "io.github.janick_foundry.AmpGhost"
DATA = Path("crates/ampghost-gtk/data")
SYSTEM = ("/usr/lib/", "/System/")
BUNDLED = "@executable_path/../Frameworks/"
ICON_SIZES = (16, 32, 128, 256, 512)
MINIMUM_MACOS = "15.0"


def run(*command):
    return subprocess.run([str(part) for part in command], capture_output=True, text=True, check=True).stdout


def references(file):
    lines = run("otool", "-L", file).splitlines()[1:]
    found = [line.strip().split(" (")[0] for line in lines]
    return [name for name in found if not name.startswith(SYSTEM)]


def locate(reference, origin, prefix):
    if not reference.startswith("@"):
        return Path(reference)
    name = reference.split("/", 1)[1]
    for folder in (origin.parent, prefix / "lib"):
        if (folder / name).exists():
            return folder / name
    sys.exit(f"{origin} needs {reference}, which was not found")


def copy_libraries(executable, source, prefix, frameworks):
    queue, copied = [(executable, source)], {}
    while queue:
        file, origin = queue.pop()
        changes = []
        for reference in references(file):
            library = locate(reference, origin, prefix).resolve()
            if library == origin:
                continue
            if library not in copied:
                target = frameworks / Path(reference).name
                if target.exists():
                    sys.exit(f"two libraries are called {target.name}")
                shutil.copy(library, target)
                target.chmod(0o755)
                copied[library] = target
                queue.append((target, library))
            changes += ["-change", reference, BUNDLED + copied[library].name]
        if file != executable:
            changes += ["-id", BUNDLED + file.name]
        if changes:
            run("install_name_tool", *changes, file)
        run("codesign", "--force", "--sign", "-", file)
    return copied.values()


def make_icon(work, target):
    iconset = work / "AmpGhost.iconset"
    shutil.rmtree(iconset, ignore_errors=True)
    iconset.mkdir()
    drawing = DATA / f"icons/hicolor/scalable/apps/{APP_ID}.svg"
    for size in ICON_SIZES:
        for scale, suffix in ((1, ""), (2, "@2x")):
            pixels = size * scale
            run("rsvg-convert", "-w", pixels, "-h", pixels, "-o", iconset / f"icon_{size}x{size}{suffix}.png", drawing)
    run("iconutil", "-c", "icns", "-o", target, iconset)


def write_info(target):
    version = tomllib.loads(Path("Cargo.toml").read_text())["workspace"]["package"]["version"]
    info = {
        "CFBundleDevelopmentRegion": "en",
        "CFBundleExecutable": "AmpGhost",
        "CFBundleIconFile": "AmpGhost",
        "CFBundleIdentifier": APP_ID,
        "CFBundleInfoDictionaryVersion": "6.0",
        "CFBundleName": "AmpGhost",
        "CFBundlePackageType": "APPL",
        "CFBundleShortVersionString": version,
        "CFBundleVersion": version,
        "LSApplicationCategoryType": "public.app-category.music",
        "LSArchitecturePriority": ["arm64"],
        "LSMinimumSystemVersion": MINIMUM_MACOS,
        "NSHighResolutionCapable": True,
    }
    target.write_bytes(plistlib.dumps(info))


def main():
    work, built, prefix = Path(sys.argv[1]).resolve(), Path(sys.argv[2]).resolve(), Path(sys.argv[3]).resolve()
    app = work / "AmpGhost.app"
    shutil.rmtree(app, ignore_errors=True)
    macos, frameworks = app / "Contents/MacOS", app / "Contents/Frameworks"
    share = app / "Contents/Resources/share"
    schemas, icons = share / "glib-2.0/schemas", share / "icons"
    for folder in (macos, frameworks, schemas):
        folder.mkdir(parents=True)

    executable = macos / "ampghost-bin"
    shutil.copy(built, executable)
    libraries = copy_libraries(executable, built, prefix, frameworks)
    shutil.copy(Path(__file__).with_name("launcher.sh"), macos / "AmpGhost")
    (macos / "AmpGhost").chmod(0o755)

    for schema in [DATA / f"{APP_ID}.gschema.xml", *(prefix / "share/glib-2.0/schemas").glob("org.gtk.gtk4*.xml")]:
        shutil.copy(schema, schemas)
    run("glib-compile-schemas", "--strict", schemas)

    shutil.copytree(prefix / "share/icons/Adwaita", icons / "Adwaita", ignore=shutil.ignore_patterns("cursors"))
    shutil.copytree(DATA / "icons/hicolor", icons / "hicolor")
    shutil.copy(prefix / "share/icons/hicolor/index.theme", icons / "hicolor")

    make_icon(work, app / "Contents/Resources/AmpGhost.icns")
    write_info(app / "Contents/Info.plist")
    run("codesign", "--force", "--sign", "-", app)
    run("codesign", "--verify", "--deep", "--strict", app)

    archive = work / "AmpGhost.zip"
    archive.unlink(missing_ok=True)
    run("ditto", "-c", "-k", "--sequesterRsrc", "--keepParent", app, archive)
    print(f"{len(libraries)} libraries, {archive.stat().st_size // 1_000_000} MB")


main()
