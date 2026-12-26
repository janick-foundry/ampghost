#!/usr/bin/env bash
# Builds AmpGhost for Windows in a container and packs it with its libraries:
# target/windows-build/AmpGhost.zip
set -euo pipefail
cd "$(dirname "$0")/../.."

root=$PWD
git_dir=$(realpath "$(git rev-parse --git-common-dir)")
work=$root/target/windows-build
image=localhost/ampghost-windows-build
rust=$(sed -n 's/^channel = "\(.*\)"$/\1/p' rust-toolchain.toml)

mkdir -p "$work/registry"
podman build -q -t "$image" --build-arg "TOOLCHAIN=$rust" build-aux/windows
podman run --rm --security-opt label=disable \
    -v "$root:$root:ro" -v "$git_dir:$git_dir:ro" -v "$work:/work" \
    -v "$work/registry:/usr/local/cargo/registry" -w "$root" \
    -e "RUSTUP_TOOLCHAIN=$rust" -e GIT_OPTIONAL_LOCKS=0 -e CARGO_TARGET_DIR=/work/cargo \
    -e CARGO_TARGET_X86_64_PC_WINDOWS_GNU_LINKER=x86_64-w64-mingw32-gcc \
    -e PKG_CONFIG_ALLOW_CROSS=1 -e PKG_CONFIG_SYSROOT_DIR=/work/root \
    -e PKG_CONFIG_LIBDIR=/work/root/ucrt64/lib/pkgconfig:/work/root/ucrt64/share/pkgconfig \
    -e MSYSTEM_PREFIX=/work/root/ucrt64 \
    "$image" sh -ec '
        python3 build-aux/windows/fetch-libraries.py /work
        cargo build --locked --release -p ampghost-gtk --features dev --target x86_64-pc-windows-gnu
        python3 build-aux/windows/package.py /work
    '
printf '%s\n' "$work/AmpGhost.zip"
