"""Downloads GTK, libadwaita and everything they need from MSYS2 into <work>/root."""

import concurrent.futures
import hashlib
import io
import re
import shutil
import subprocess
import sys
import tarfile
import urllib.request
from pathlib import Path

REPOSITORY = "https://mirror.msys2.org/mingw/ucrt64/"
PREFIX = "mingw-w64-ucrt-x86_64-"
WANTED = ["libadwaita", "gtk4", "adwaita-icon-theme", "gettext-runtime"]
BUILD_TOOLS = {PREFIX + name for name in ("python", "crt", "headers", "gcc", "binutils", "cc", "tcl", "tk")}


def download(name):
    request = urllib.request.Request(REPOSITORY + name, headers={"User-Agent": "curl/8"})
    with urllib.request.urlopen(request, timeout=60) as response:
        return response.read()


def bare(dependency):
    return re.split("[<>=]", dependency)[0]


def read_database(work):
    database = work / "ucrt64.db"
    database.write_bytes(download("ucrt64.db"))
    plain = subprocess.run(
        ["bsdtar", "-cf", "-", "--format=ustar", f"@{database}"], capture_output=True, check=True
    ).stdout
    packages, providers = {}, {}
    with tarfile.open(fileobj=io.BytesIO(plain)) as archive:
        for member in archive.getmembers():
            if not member.name.endswith("/desc"):
                continue
            fields = {}
            for block in archive.extractfile(member).read().decode().strip().split("\n\n"):
                key, *values = block.split("\n")
                fields[key.strip("%")] = values
            name = fields["NAME"][0]
            packages[name] = fields
            for provided in fields.get("PROVIDES", []):
                providers.setdefault(bare(provided), name)
    return packages, providers


def with_dependencies(packages, providers):
    queue, found = [PREFIX + name for name in WANTED], set()
    while queue:
        name = queue.pop()
        name = name if name in packages else providers.get(name, name)
        if name in found or name in BUILD_TOOLS:
            continue
        if name not in packages:
            sys.exit(f"MSYS2 has no package {name}")
        found.add(name)
        queue += [bare(dependency) for dependency in packages[name].get("DEPENDS", [])]
    return sorted(found)


def unpack(package, work):
    file = work / "packages" / package["FILENAME"][0]
    if not file.exists():
        content = download(file.name)
        if hashlib.sha256(content).hexdigest() != package["SHA256SUM"][0]:
            sys.exit(f"{file.name} does not match its checksum")
        file.write_bytes(content)
    subprocess.run(["bsdtar", "-xf", file, "-C", work / "root", "--exclude", ".*"], check=True)
    return f"{package['NAME'][0].removeprefix(PREFIX)} {package['VERSION'][0]}"


def main():
    work = Path(sys.argv[1])
    shutil.rmtree(work / "root", ignore_errors=True)
    (work / "root").mkdir()
    (work / "packages").mkdir(exist_ok=True)
    packages, providers = read_database(work)
    names = with_dependencies(packages, providers)
    with concurrent.futures.ThreadPoolExecutor(8) as pool:
        unpacked = list(pool.map(lambda name: unpack(packages[name], work), names))
    (work / "libraries.txt").write_text("\n".join(unpacked) + "\n")
    print(f"{len(unpacked)} packages from MSYS2")


main()
