#!/bin/sh
# Builds the Linux release archive in a Debian 12 container, so the binary
# runs on distributions as old as Debian 12 and Ubuntu 22.04.
# Usage: packaging/linux.sh   (needs Docker; writes target/linux/Ondes-<version>-linux-x86_64.tar.gz)
set -eu
cd "$(dirname "$0")/.."
version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
name="Ondes-$version-linux-x86_64"
out=target/linux
mkdir -p "$out"
docker run --rm --platform linux/amd64 --user "$(id -u):$(id -g)" \
  -v "$PWD:/src" -w /src \
  -e CARGO_HOME=/src/$out/cargo -e CARGO_TARGET_DIR=/src/$out/build \
  rust:1-bookworm \
  sh -c "cargo build --locked --release && strip $out/build/release/ondes"
rm -rf "$out/$name"
mkdir "$out/$name"
cp "$out/build/release/ondes" LICENSE "$out/$name/"
tar -C "$out" -czf "$out/$name.tar.gz" "$name"
echo "$out/$name.tar.gz"
