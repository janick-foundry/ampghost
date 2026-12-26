"""Puts ampghost.exe, the libraries it loads, the settings schema and the icons into <work>/AmpGhost.zip."""

import re
import shutil
import subprocess
import sys
from pathlib import Path

DATA = Path("crates/ampghost-gtk/data")
SCHEMA = "io.github.janick_foundry.AmpGhost.gschema.xml"


def imported(file):
    listing = subprocess.run(
        ["x86_64-w64-mingw32-objdump", "-p", file], capture_output=True, text=True, check=True
    ).stdout
    return re.findall(r"DLL Name: (\S+)", listing)


def copy_libraries(executable, source, target):
    available = {file.name.lower(): file for file in source.glob("*.dll")}
    queue, copied = [executable], set()
    while queue:
        for name in imported(queue.pop()):
            library = available.get(name.lower())
            if library and library not in copied:
                copied.add(library)
                shutil.copy(library, target)
                queue.append(library)
    return len(copied)


def main():
    work = Path(sys.argv[1])
    prefix, target = work / "root/ucrt64", work / "AmpGhost"
    shutil.rmtree(target, ignore_errors=True)
    schemas, icons = target / "share/glib-2.0/schemas", target / "share/icons"
    schemas.mkdir(parents=True)

    executable = target / "ampghost.exe"
    shutil.copy(work / "cargo/x86_64-pc-windows-gnu/release/ampghost.exe", executable)
    subprocess.run(["x86_64-w64-mingw32-strip", executable], check=True)
    libraries = copy_libraries(executable, prefix / "bin", target)

    for schema in [DATA / SCHEMA, *(prefix / "share/glib-2.0/schemas").glob("org.gtk.gtk4*.xml")]:
        shutil.copy(schema, schemas)
    subprocess.run(["glib-compile-schemas", "--strict", schemas], check=True)

    shutil.copytree(
        prefix / "share/icons/Adwaita", icons / "Adwaita", ignore=shutil.ignore_patterns("cursors", "*.cur", "*.ani")
    )
    shutil.copytree(DATA / "icons/hicolor", icons / "hicolor")
    shutil.copy(prefix / "share/icons/hicolor/index.theme", icons / "hicolor")

    archive = work / "AmpGhost.zip"
    archive.unlink(missing_ok=True)
    subprocess.run(["zip", "-qr9", archive, target.name], cwd=work, check=True)
    print(f"{libraries} libraries, {archive.stat().st_size // 1_000_000} MB")


main()
