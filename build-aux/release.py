import datetime
import re
import subprocess
import sys
import tomllib
import xml.etree.ElementTree as ElementTree
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
CARGO_MANIFEST = ROOT / "Cargo.toml"
CARGO_LOCK = ROOT / "Cargo.lock"
METAINFO = ROOT / "crates/ampghost-gtk/data/io.github.janick_foundry.AmpGhost.metainfo.xml"
VERSIONED_FILES = (CARGO_MANIFEST, CARGO_LOCK)
RELEASE_BRANCH = "main"
TAG_PREFIX = "v"
VERSION = re.compile(r"\d+\.\d+\.\d+")
VERSION_LINE = re.compile(r'^version = ".*"$', re.MULTILINE)
NOTES_TEMPLATE = """{changes}

Download `ampghost-{version}-x86_64.flatpak` below and install it:

```sh
flatpak install --user ampghost-{version}-x86_64.flatpak
```

To update from an earlier version, install the new bundle over it. Your presets and backups are kept:

```sh
flatpak install --user --reinstall ampghost-{version}-x86_64.flatpak
```

More details, including how to uninstall, are in the [README]({repository}#installation).
"""
USAGE = "usage: release.py prepare | release.py notes <tag>"


def git(*arguments):
    command = ["git", *arguments]
    return subprocess.run(command, cwd=ROOT, stdout=subprocess.PIPE, text=True, check=True).stdout


def run(*command):
    if subprocess.run(command, cwd=ROOT).returncode != 0:
        git("checkout", "HEAD", "--", *VERSIONED_FILES)
        names = " and ".join(path.name for path in VERSIONED_FILES)
        sys.exit(f"{command[0]} failed; nothing was committed and {names} are back as they were")


def numbers(version):
    return tuple(int(part) for part in version.split("."))


def package():
    return tomllib.loads(CARGO_MANIFEST.read_text())["workspace"]["package"]


def declared_release():
    release = ElementTree.parse(METAINFO).getroot().find("releases/release")
    if release is None or not VERSION.fullmatch(release.get("version", "")):
        sys.exit(f"the first release in {METAINFO.name} must have a version like 1.2.3")
    return release


def text_of(element):
    return " ".join("".join(element.itertext()).split())


def changes(release):
    blocks = []
    for block in release.findall("description/*"):
        if block.tag == "p":
            blocks.append(text_of(block))
        elif block.tag == "ul":
            blocks.append("\n".join(f"- {text_of(item)}" for item in block))
        else:
            sys.exit(f"a release description in {METAINFO.name} holds <p> and <ul> only, found <{block.tag}>")
    if not blocks:
        sys.exit(f"the first release in {METAINFO.name} has no description")
    return "\n\n".join(blocks)


def notes_for(release):
    return NOTES_TEMPLATE.format(
        changes=changes(release),
        version=release.get("version"),
        repository=package()["repository"],
    )


def notes(tag):
    release = declared_release()
    version = release.get("version")
    built = package()["version"]
    if tag != TAG_PREFIX + version or built != version:
        sys.exit(
            f"tag {tag}, version {built} in {CARGO_MANIFEST.name} and release {version} "
            f"in {METAINFO.name} do not name one version"
        )
    print(notes_for(release), end="")


def prepare():
    branch = git("branch", "--show-current").strip()
    if branch != RELEASE_BRANCH:
        sys.exit(f"a release is prepared on {RELEASE_BRANCH}, this is {branch}")
    metainfo_path = str(METAINFO.relative_to(ROOT))
    changed = {line[3:] for line in git("status", "--porcelain", "--untracked-files=no").splitlines()}
    changed.discard(metainfo_path)
    if changed:
        sys.exit(f"commit or drop these changes first: {', '.join(sorted(changed))}")

    release = declared_release()
    version = release.get("version")
    tag = TAG_PREFIX + version
    names = (name.removeprefix(TAG_PREFIX) for name in git("tag", "--list", TAG_PREFIX + "*").split())
    tagged = [numbers(name) for name in names if VERSION.fullmatch(name)]
    if tagged and numbers(version) <= max(tagged):
        newest = ".".join(str(number) for number in max(tagged))
        sys.exit(f"{METAINFO.name} declares {version}, which is not above the newest tag {TAG_PREFIX}{newest}")
    release_notes = notes_for(release)

    today = datetime.date.today().isoformat()
    metainfo, dated = re.subn(
        rf'(<release version="{re.escape(version)}" date=")[^"]*(")',
        rf"\g<1>{today}\g<2>",
        METAINFO.read_text(),
    )
    if dated != 1:
        sys.exit(f'{METAINFO.name} must have exactly one <release version="{version}" date="...">')
    cargo_manifest, versioned = VERSION_LINE.subn(f'version = "{version}"', CARGO_MANIFEST.read_text())
    if versioned != 1:
        sys.exit(f"{CARGO_MANIFEST.name} must have exactly one version line, found {versioned}")

    METAINFO.write_text(metainfo)
    CARGO_MANIFEST.write_text(cargo_manifest)
    run("cargo", "update", "--workspace", "--offline")
    run("./check.sh")
    git("add", "--", METAINFO, *VERSIONED_FILES)
    git("commit", "--quiet", "--message", f"Release {version}")
    git("tag", "--annotate", tag, "--message", f"AmpGhost {version}")

    print(f"\n{release_notes}")
    print(f"Release {version} is committed and tagged, not pushed: git push --atomic origin {RELEASE_BRANCH} {tag}")


if sys.argv[1:] == ["prepare"]:
    prepare()
elif len(sys.argv) == 3 and sys.argv[1] == "notes":
    notes(sys.argv[2])
else:
    sys.exit(USAGE)
