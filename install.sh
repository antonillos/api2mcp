#!/bin/sh
set -eu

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

binary_path="$install_dir/api2mcp"
recovery_exists=0
for recovery in "$install_dir"/.api2mcp.backup.* "$install_dir"/.api2mcp.pending.*; do
    if [ -e "$recovery" ] || [ -L "$recovery" ]; then
        recovery_exists=1
        break
    fi
done
# A previous partial install must not reuse update consent for a changed skill.
if [ "$recovery_exists" -eq 1 ]; then
    printf "Previous recovery file exists at %s; a different skill will not be replaced until recovery is resolved.\n" "$recovery" >&2
    API2MCP_UPDATE_OPENCODE_SKILL=0 sh "$repo_dir/install-opencode-skill.sh" --check
else
    sh "$repo_dir/install-opencode-skill.sh" --check
fi

if ! command -v cargo >/dev/null 2>&1; then
    printf "%s\n" "Cargo is required to build api2mcp." >&2
    exit 1
fi
if [ -L "$binary_path" ]; then
    printf "Refusing symbolic link at binary destination: %s\n" "$binary_path" >&2
    exit 1
fi
if [ -e "$binary_path" ] && [ ! -f "$binary_path" ]; then
    printf "Binary destination is not a regular file: %s\n" "$binary_path" >&2
    exit 1
fi

host_target=$(cd "$repo_dir" && rustc -vV | awk '/^host: / { print $2 }')
if [ -z "$host_target" ]; then
    printf "%s\n" "Could not determine the Rust host target." >&2
    exit 1
fi

printf "%s\n" "Building api2mcp in release mode…"
(
    cd "$repo_dir"
    cargo build --locked --release --bin api2mcp --target-dir "$target_dir" --target "$host_target"
)

mkdir -p "$install_dir"
staged_binary=
binary_backup=
first_install_marker=
backup_ready=0
publish_pending=0
install_complete=0
cleanup() {
    cleanup_status=$?
    trap - 0 HUP INT TERM
    if [ "$install_complete" -eq 0 ] && [ "$publish_pending" -eq 1 ]; then
        printf "Installation may be partial; binary: %s. Inspect the OpenCode skill destination under XDG_CONFIG_HOME or HOME/.config.\n" "$binary_path" >&2
        printf "%s\n" "No automatic rollback was attempted. Wait for any installer to finish, inspect both destinations and backups, resolve conflicts, then retry. An identical skill is left unchanged." >&2
    fi
    if [ -n "$binary_backup" ]; then
        if [ "$backup_ready" -eq 1 ] && [ "$install_complete" -eq 0 ]; then
            printf "Previous binary backup retained at %s\n" "$binary_backup" >&2
        else
            rm -f "$binary_backup" 2>/dev/null || :
        fi
    fi
    if [ -n "$first_install_marker" ]; then
        if [ "$install_complete" -eq 1 ]; then
            rm -f "$first_install_marker" 2>/dev/null || :
        else
            printf "Installation recovery marker retained at %s\n" "$first_install_marker" >&2
        fi
    fi
    if [ -n "$staged_binary" ]; then
        rm -f "$staged_binary" 2>/dev/null || :
    fi
    exit "$cleanup_status"
}
trap cleanup 0
trap "exit 1" HUP INT TERM

built_binary="$target_dir/$host_target/release/api2mcp"
[ -f "$built_binary" ] || { printf "Cargo did not produce the expected binary: %s\n" "$built_binary" >&2; exit 1; }
staged_binary=$(mktemp "$install_dir/.api2mcp.stage.XXXXXX")
install -m 755 "$built_binary" "$staged_binary"

if [ -L "$binary_path" ]; then
    printf "Refusing symbolic link at binary destination: %s\n" "$binary_path" >&2
    exit 1
fi
if [ -e "$binary_path" ]; then
    [ -f "$binary_path" ] || { printf "Binary destination is not a regular file: %s\n" "$binary_path" >&2; exit 1; }
    if cmp -s "$staged_binary" "$binary_path"; then
        if [ ! -x "$binary_path" ]; then
            printf "Existing binary matches but is not executable: %s. Review and correct its permissions before retrying; it was left unchanged.\n" "$binary_path" >&2
            exit 1
        fi
        printf "Binary is already current: %s\n" "$binary_path"
    else
        for existing_backup in "$install_dir"/.api2mcp.backup.* "$install_dir"/.api2mcp.pending.*; do
            if [ -e "$existing_backup" ] || [ -L "$existing_backup" ]; then
                printf "Previous recovery file exists at %s; inspect the current binary and recovery file, then resolve it before retrying.\n" "$existing_backup" >&2
                exit 1
            fi
        done
        binary_backup=$(mktemp "$install_dir/.api2mcp.backup.XXXXXX")
        cp -p "$binary_path" "$binary_backup"
        backup_ready=1
        if [ -L "$binary_path" ] || [ ! -f "$binary_path" ] || ! cmp -s "$binary_backup" "$binary_path"; then
            printf "Binary destination changed during installation; no replacement made: %s\n" "$binary_path" >&2
            exit 1
        fi
        publish_pending=1
        if ! mv -f "$staged_binary" "$binary_path"; then
            printf "Cannot publish api2mcp binary at %s\n" "$binary_path" >&2
            exit 1
        fi
    fi
else
    for existing_backup in "$install_dir"/.api2mcp.backup.* "$install_dir"/.api2mcp.pending.*; do
        if [ -e "$existing_backup" ] || [ -L "$existing_backup" ]; then
            printf "Previous recovery file exists at %s; inspect and resolve it before retrying.\n" "$existing_backup" >&2
            exit 1
        fi
    done
    first_install_marker=$(mktemp "$install_dir/.api2mcp.pending.XXXXXX")
    publish_pending=1
    if ! ln -n "$staged_binary" "$binary_path"; then
        printf "Binary destination changed or cannot be created: %s\n" "$binary_path" >&2
        exit 1
    fi
fi

# Retain a marker if a signal arrives after an already-current binary or helper.
if [ -z "$binary_backup" ] && [ -z "$first_install_marker" ]; then
    first_install_marker=$(mktemp "$install_dir/.api2mcp.pending.XXXXXX")
fi
# The helper may have published its skill even if its status is interrupted.
publish_pending=1
if [ "$recovery_exists" -eq 1 ]; then
    if ! API2MCP_UPDATE_OPENCODE_SKILL=0 sh "$repo_dir/install-opencode-skill.sh"; then
        printf "%s\n" "OpenCode skill installation failed or was interrupted." >&2
        exit 1
    fi
elif ! sh "$repo_dir/install-opencode-skill.sh"; then
    printf "%s\n" "OpenCode skill installation failed or was interrupted." >&2
    exit 1
fi
install_complete=1

printf "Installed api2mcp at %s\n" "$binary_path" || :
