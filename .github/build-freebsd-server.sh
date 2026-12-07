#!/usr/bin/env bash
# Cross-compile motorhead-server for FreeBSD from Linux (#7), and pack it as a tarball.
#
#   build-freebsd-server.sh [--arch amd64|arm64] [--release 14.4-RELEASE] [--tag vX.Y.Z] [--no-pack]
#
# The release workflow runs it too (the public tree holds it as .github/build-freebsd-server.sh, one level below
# the root like here). --tag names the tarball; without it: v and the version of Cargo.toml.
# Needs: rustup, clang, lld, bsdtar, curl, sha256sum. The FreeBSD sysroot (libc, crt files) comes from the release's
# base.txz, downloaded once into target/freebsd-sysroot/ and checked against the release MANIFEST. A binary linked
# against 14.x also runs on 15.x (FreeBSD keeps old libc symbol versions). Nothing is written to .cargo/config.toml:
# the linker settings are environment variables of this one cargo call, so host builds are untouched.
# A release that has reached its end of life is fetched from the FreeBSD archive.
set -euo pipefail
self=$(realpath "$0")
cd "$(dirname "$0")/.."
root=$PWD

arch=amd64
rel=14.4-RELEASE
pack=1
tag=
while [ $# -gt 0 ]; do
  case $1 in
    --arch) arch=$2; shift 2 ;;
    --release) rel=$2; shift 2 ;;
    --tag) tag=$2; shift 2 ;;
    --no-pack) pack=0; shift ;;
    -h|--help) sed -n 2,12p "$self"; exit 0 ;;
    *) echo "unknown argument: $1" >&2; exit 2 ;;
  esac
done
case $arch in
  amd64) triple=x86_64-unknown-freebsd; label=x86_64 ;;
  arm64) triple=aarch64-unknown-freebsd; label=aarch64 ;;
  *) echo "--arch is amd64 or arm64" >&2; exit 2 ;;
esac
major=${rel%%.*}

for tool in rustup clang ld.lld bsdtar curl sha256sum; do
  command -v "$tool" >/dev/null || { echo "missing tool: $tool" >&2; exit 1; }
done
rustup target list --installed | grep -qx "$triple" || rustup target add "$triple"

# 1. The sysroot, once.
sysroot=$root/target/freebsd-sysroot/$rel-$arch
if [ ! -f "$sysroot/usr/lib/libc.so" ] && [ ! -f "$sysroot/lib/libc.so.7" ]; then
  mirror=https://download.freebsd.org/releases/$arch/$rel
  curl -fsSI --retry 3 -o /dev/null "$mirror/MANIFEST" || mirror=https://archive.freebsd.org/old-releases/$arch/$rel
  tmp=$root/target/freebsd-sysroot/base-$rel-$arch.txz
  mkdir -p "$root/target/freebsd-sysroot"
  echo "sysroot: downloading $mirror/base.txz"
  curl -fL --retry 3 --progress-bar -o "$tmp" "$mirror/base.txz"
  want=$(curl -fsS "$mirror/MANIFEST" | awk '$1=="base.txz"{print $2}')
  got=$(sha256sum "$tmp" | cut -d' ' -f1)
  [ -n "$want" ] && [ "$want" = "$got" ] || { echo "sysroot: sha256 mismatch ($got, want '$want')" >&2; rm -f "$tmp"; exit 1; }
  rm -rf "$sysroot"; mkdir -p "$sysroot"
  # symlinks in the archive point to absolute /lib paths: bsdtar keeps them, the fix-up below makes them relative
  bsdtar -xf "$tmp" -C "$sysroot" ./lib ./usr/lib ./usr/include || true
  rm -f "$tmp"
  # absolute symlinks (usr/lib/libc.so -> /lib/libc.so.7) would escape the sysroot: point them inside it
  find "$sysroot" -type l | while read -r l; do
    t=$(readlink "$l")
    case $t in /*) ln -sfn "$(realpath -m --relative-to="$(dirname "$l")" "$sysroot$t")" "$l" ;; esac
  done
fi

# 2. Build.
tu=$(echo "$triple" | tr 'a-z-' 'A-Z_')
export "CARGO_TARGET_${tu}_LINKER=clang"
export "CARGO_TARGET_${tu}_RUSTFLAGS=-C link-arg=--target=${triple}${major} -C link-arg=--sysroot=$sysroot -C link-arg=-fuse-ld=lld"
cargo build --release --locked -p motor-net --bin motorhead-server --target "$triple"
bin=$root/target/$triple/release/motorhead-server
echo "built: $bin"

# 3. Pack.
if [ "$pack" = 1 ]; then
  ver=$(sed -n '/^\[workspace.package\]/,/^\[/{s/^version *= *"\(.*\)"/\1/p}' Cargo.toml | head -1)
  name=motorhead-server-${tag:-v$ver}-freebsd-$label
  # the public tree has LICENSE at its root; the dev tree keeps it in the publish overlay
  licence=LICENSE
  [ -f "$licence" ] || licence=scripts/publish/overlay/LICENSE
  stage=$root/target/freebsd/$name
  rm -rf "$stage"; mkdir -p "$stage"
  cp "$bin" "$licence" "$stage/"
  cp docs/server.md "$stage/README.md"
  cp docs/records-api.md docs/server/motorhead-server.cfg docs/server/motorhead_server.rc "$stage/"
  tar -C "$root/target/freebsd" -czf "$root/target/freebsd/$name.tar.gz" "$name"
  echo "packed: target/freebsd/$name.tar.gz"
fi
