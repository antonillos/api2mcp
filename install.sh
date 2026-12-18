#!/bin/sh
set -eu

if ! command -v cargo >/dev/null 2>&1; then
    printf '%s\n' 'Cargo is required to build api2mcp.' >&2
    exit 1
fi

repo_dir=$(CDPATH= cd "$(dirname "$0")" && pwd -P)
invocation_dir=$(pwd -P)
target_dir=${CARGO_TARGET_DIR:-"$repo_dir/target"}
install_dir=${INSTALL_DIR:-"$HOME/.local/bin"}

case "$target_dir" in
    /*) ;;
    *) target_dir="$invocation_dir/$target_dir" ;;
esac
case "$install_dir" in
    /*) ;;
    *) install_dir="$invocation_dir/$install_dir" ;;
esac

host_target=$(rustc -vV | awk '/^host: / { print $2 }')
if [ -z "$host_target" ]; then
    printf '%s\n' 'Could not determine the Rust host target.' >&2
    exit 1
fi

printf '%s\n' 'Building api2mcp in release mode…'
(
    cd "$repo_dir"
    cargo build --locked --release --bin api2mcp --target-dir "$target_dir" --target "$host_target"
)

mkdir -p "$install_dir"
install -m 755 "$target_dir/$host_target/release/api2mcp" "$install_dir/api2mcp"
printf 'Installed api2mcp at %s\n' "$install_dir/api2mcp"
