#!/bin/sh
set -eu
cd "$(dirname "$0")/.."
dest="${1:?请传入主应用根目录}/src-tauri/vendor/pikafolio-sync"
test -f "$1/src-tauri/src/lib.rs"
mkdir -p "$dest/src" "$dest/web"
cp crates/pikafolio-sync/src/*.rs "$dest/src/"
cp crates/pikafolio-sync/Cargo.toml "$dest/"
cp crates/pikafolio-sync/web/index.html "$dest/web/"
