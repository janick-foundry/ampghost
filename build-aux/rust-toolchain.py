import json
import re
import subprocess
import sys
import tomllib
import urllib.request
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
TOOLCHAIN_FILE = ROOT / "rust-toolchain.toml"
CARGO_MANIFEST = ROOT / "Cargo.toml"
FLATPAK_MANIFEST = ROOT / "build-aux/flatpak/io.github.janick_foundry.AmpGhost.json"
FLATPAK_MODULE = "ampghost"
STABLE_CHANNEL_URL = "https://static.rust-lang.org/dist/channel-rust-stable.toml"
TARGET = "x86_64-unknown-linux-gnu"
ARCHIVE_DEST = "toolchain-dist"
COMPONENTS = ("rustc", "cargo", "rust-std")
TOOLCHAIN_TEMPLATE = """[toolchain]
channel = "{channel}"
profile = "minimal"
components = ["clippy", "rustfmt", "rust-src", "rust-analyzer"]
"""
MINIMUM_LINE = re.compile(r'^rust-version = ".*"$', re.MULTILINE)
USAGE = "usage: rust-toolchain.py check|update"


def minimum_for(channel):
    return ".".join(channel.split(".")[:2])


def archive_name(component, channel):
    return f"{component}-{channel}-{TARGET}.tar.xz"


def archive_sources(manifest):
    modules = [module for module in manifest["modules"] if module["name"] == FLATPAK_MODULE]
    if len(modules) != 1:
        sys.exit(f"{FLATPAK_MANIFEST.name} must have exactly one module named {FLATPAK_MODULE}")
    found = {}
    for source in modules[0]["sources"]:
        if isinstance(source, dict) and source.get("type") == "archive":
            dest = Path(source.get("dest", ""))
            if dest.parent == Path(ARCHIVE_DEST):
                found[dest.name] = source
    if sorted(found) != sorted(COMPONENTS):
        sys.exit(
            f"{FLATPAK_MANIFEST.name} must have one archive source under {ARCHIVE_DEST}/ "
            f"for each of {', '.join(COMPONENTS)}, found {', '.join(sorted(found)) or 'none'}"
        )
    return found


def check():
    toolchain_file = TOOLCHAIN_FILE.read_text()
    channel = tomllib.loads(toolchain_file)["toolchain"]["channel"]
    problems = []
    if toolchain_file != TOOLCHAIN_TEMPLATE.format(channel=channel):
        problems.append(f"{TOOLCHAIN_FILE.name} is not what this script writes")
    minimum = tomllib.loads(CARGO_MANIFEST.read_text())["workspace"]["package"]["rust-version"]
    if minimum != minimum_for(channel):
        problems.append(
            f"{CARGO_MANIFEST.name} has rust-version {minimum}, expected {minimum_for(channel)}"
        )
    sources = archive_sources(json.loads(FLATPAK_MANIFEST.read_text()))
    for component in COMPONENTS:
        name = Path(sources[component]["url"]).name
        if name != archive_name(component, channel):
            problems.append(
                f"{FLATPAK_MANIFEST.name} downloads {name}, expected {archive_name(component, channel)}"
            )
    if problems:
        print(f"{TOOLCHAIN_FILE.name} declares Rust {channel}, but:", file=sys.stderr)
        for problem in problems:
            print(f"  {problem}", file=sys.stderr)
        print("run python3 build-aux/rust-toolchain.py update", file=sys.stderr)
        sys.exit(1)
    try:
        version = subprocess.run(
            ["rustc", "--version"], cwd=ROOT, stdout=subprocess.PIPE, text=True, check=True
        )
    except (FileNotFoundError, subprocess.CalledProcessError):
        sys.exit(f"rustc did not run; rustup installs the one {TOOLCHAIN_FILE.name} declares")
    running = version.stdout.split()[1]
    if running != channel:
        sys.exit(
            f"rustc {running} is running, {TOOLCHAIN_FILE.name} declares {channel}; "
            "rustup installs the declared one"
        )


def update():
    with urllib.request.urlopen(STABLE_CHANNEL_URL) as response:
        stable = tomllib.loads(response.read().decode())
    channel = stable["pkg"]["rust"]["version"].split()[0]

    manifest = json.loads(FLATPAK_MANIFEST.read_text())
    sources = archive_sources(manifest)
    for component in COMPONENTS:
        archive = stable["pkg"][component]["target"][TARGET]
        if not archive["available"] or Path(archive["xz_url"]).name != archive_name(component, channel):
            sys.exit(f"the stable channel has no {archive_name(component, channel)}")
        sources[component]["url"] = archive["xz_url"]
        sources[component]["sha256"] = archive["xz_hash"]

    cargo_manifest, replaced = MINIMUM_LINE.subn(
        f'rust-version = "{minimum_for(channel)}"', CARGO_MANIFEST.read_text()
    )
    if replaced != 1:
        sys.exit(f"{CARGO_MANIFEST.name} must have exactly one rust-version line, found {replaced}")

    TOOLCHAIN_FILE.write_text(TOOLCHAIN_TEMPLATE.format(channel=channel))
    CARGO_MANIFEST.write_text(cargo_manifest)
    FLATPAK_MANIFEST.write_text(json.dumps(manifest, indent=2, ensure_ascii=False) + "\n")
    print(f"Rust {channel} is declared everywhere; run ./check.sh")


COMMANDS = {"check": check, "update": update}

if len(sys.argv) != 2 or sys.argv[1] not in COMMANDS:
    sys.exit(USAGE)
COMMANDS[sys.argv[1]]()
