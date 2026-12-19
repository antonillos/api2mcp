#!/bin/sh
set -eu
umask 077

script_dir=$(CDPATH= cd "$(dirname "$0")" && pwd -P)
source_file="$script_dir/skills/api2mcp-setup/SKILL.md"

fail() {
    printf "Error: %s\n" "$*" >&2
    exit 1
}

if [ -L "$source_file" ] || [ ! -f "$source_file" ] || [ ! -r "$source_file" ]; then
    fail "Canonical skill source is not a readable regular file: $source_file"
fi

update_setting=${API2MCP_UPDATE_OPENCODE_SKILL:-0}
case "$update_setting" in
    ""|0) update_requested=0 ;;
    1) update_requested=1 ;;
    *) fail "API2MCP_UPDATE_OPENCODE_SKILL must be 0 or 1" ;;
esac

mode=install
if [ "$#" -gt 1 ]; then
    fail "Usage: install-opencode-skill.sh [--check]"
elif [ "$#" -eq 1 ]; then
    [ "$1" = "--check" ] || fail "Usage: install-opencode-skill.sh [--check]"
    mode=check
fi

home=${HOME:-}
config_home=
if [ -n "${XDG_CONFIG_HOME:-}" ]; then
    case "$XDG_CONFIG_HOME" in
        /*) config_home=$XDG_CONFIG_HOME ;;
        *) config_home= ;;
    esac
fi
if [ -z "$config_home" ]; then
    case "$home" in
        /*) config_home="$home/.config" ;;
        *) fail "Set HOME to an absolute path or XDG_CONFIG_HOME to an absolute path" ;;
    esac
fi
while [ "$config_home" != "/" ] && [ "${config_home%/}" != "$config_home" ]; do
    config_home=${config_home%/}
done

skills_root="$config_home/opencode/skills"
skill_dir="$skills_root/api2mcp-setup"
skill_file="$skill_dir/SKILL.md"
lock_dir="$skills_root/.api2mcp-setup.lock"

check_directory_chain() {
    path=$1
    case "$path" in
        /*) ;;
        *) fail "OpenCode skill path must be absolute: $path" ;;
    esac
    remaining=${path#/}
    current=
    while [ -n "$remaining" ]; do
        component=${remaining%%/*}
        if [ "$component" = "$remaining" ]; then
            remaining=
        else
            remaining=${remaining#*/}
        fi
        [ -n "$component" ] || continue
        case "$component" in
            .|..) fail "Refusing an unsafe path component in $path" ;;
        esac
        current="$current/$component"
        if [ -L "$current" ]; then
            fail "Refusing symbolic link in OpenCode skill path: $current"
        fi
        if [ -e "$current" ] && [ ! -d "$current" ]; then
            fail "OpenCode skill path component is not a directory: $current"
        fi
    done
}

ensure_directory_chain() {
    path=$1
    check_directory_chain "$path"
    remaining=${path#/}
    current=
    while [ -n "$remaining" ]; do
        component=${remaining%%/*}
        if [ "$component" = "$remaining" ]; then
            remaining=
        else
            remaining=${remaining#*/}
        fi
        [ -n "$component" ] || continue
        current="$current/$component"
        if [ -L "$current" ]; then
            fail "Refusing symbolic link in OpenCode skill path: $current"
        fi
        if [ -d "$current" ]; then
            continue
        fi
        if [ -e "$current" ]; then
            fail "OpenCode skill path component is not a directory: $current"
        fi
        if ! mkdir "$current" 2>/dev/null; then
            if [ -L "$current" ] || [ ! -d "$current" ]; then
                fail "Cannot safely create OpenCode skill directory: $current"
            fi
        fi
    done
}

check_lock_available() {
    if [ -L "$lock_dir" ] || [ -e "$lock_dir" ]; then
        fail "Installer lock exists at $lock_dir. Verify no api2mcp installer is running; remove a stale lock only after that check, then retry."
    fi
}

inspect_target() {
    check_directory_chain "$skill_dir"
    if [ -L "$skill_file" ]; then
        fail "Refusing symbolic link at $skill_file"
    fi
    if [ ! -f "$skill_file" ] || ! cmp -s "$source_file" "$skill_file"; then
        for recovery in "$skills_root"/.api2mcp-setup.pending.*; do
            if [ -e "$recovery" ] || [ -L "$recovery" ]; then
                fail "Previous skill installation may be partial; inspect $skill_dir and recovery marker $recovery. Do not remove the directory without reviewing its contents; resolve the marker and directory before retrying."
            fi
        done
    fi
    if [ -e "$skill_file" ]; then
        [ -f "$skill_file" ] || fail "Existing skill entry is not a regular file: $skill_file"
        [ -r "$skill_file" ] || fail "Cannot read existing skill entry: $skill_file"
        if cmp -s "$source_file" "$skill_file"; then
            skill_state=identical
        else
            compare_status=$?
            [ "$compare_status" -eq 1 ] || fail "Cannot compare existing skill entry: $skill_file"
            if [ "$update_requested" -eq 1 ]; then
                skill_state=update
            else
                fail "A different OpenCode skill already exists at $skill_file. It was left unchanged. Review it against $source_file and back it up, then rerun with API2MCP_UPDATE_OPENCODE_SKILL=1 ./install.sh to replace it; the installer retains the previous SKILL.md as a backup."
            fi
        fi
    elif [ -d "$skill_dir" ]; then
        if [ "$update_requested" -eq 1 ]; then
            skill_state=add
        else
            fail "The skill directory exists without SKILL.md: $skill_dir. Review it, then use API2MCP_UPDATE_OPENCODE_SKILL=1 ./install.sh only if it is safe to add the canonical file."
        fi
    else
        skill_state=install
    fi
}

check_writable_parent() {
    candidate=$skills_root
    while [ ! -e "$candidate" ] && [ ! -L "$candidate" ]; do
        parent=${candidate%/*}
        [ -n "$parent" ] || parent=/
        [ "$parent" != "$candidate" ] || break
        candidate=$parent
    done
    [ -d "$candidate" ] || fail "No existing parent directory for OpenCode skill path: $candidate"
    [ -w "$candidate" ] || fail "OpenCode skill parent is not writable: $candidate"
    if [ -d "$skills_root" ] && [ ! -w "$skills_root" ]; then
        fail "OpenCode skills directory is not writable: $skills_root"
    fi
    if [ -d "$skill_dir" ] && [ "$skill_state" != identical ] && [ ! -w "$skill_dir" ]; then
        fail "OpenCode skill directory is not writable: $skill_dir"
    fi
}

check_directory_chain "$skills_root"
check_lock_available
inspect_target
if [ "$mode" = check ]; then
    if [ "$skill_state" = identical ]; then
        printf "OpenCode skill is already current: %s\n" "$skill_file"
    else
        check_writable_parent
        printf "OpenCode skill installation preflight passed: %s\n" "$skill_file"
    fi
    exit 0
fi

if [ "$skill_state" = identical ]; then
    printf "OpenCode skill is already current: %s\n" "$skill_file"
    exit 0
fi

ensure_directory_chain "$skills_root"
check_lock_available
if ! mkdir "$lock_dir" 2>/dev/null; then
    fail "Cannot acquire OpenCode skill installer lock: $lock_dir"
fi
lock_owned=1
stage_dir=
stage_file=
backup_file=
recovery_marker=
keep_backup=0

cleanup() {
    cleanup_status=$?
    trap - 0 HUP INT TERM
    if [ -n "$stage_file" ]; then
        rm -f "$stage_file" 2>/dev/null || :
    fi
    if [ -n "$stage_dir" ]; then
        rm -f "$stage_dir/SKILL.md" 2>/dev/null || :
        rmdir "$stage_dir" 2>/dev/null || :
    fi
    if [ -n "$backup_file" ]; then
        if [ "$keep_backup" -eq 0 ]; then
            rm -f "$backup_file" 2>/dev/null || :
        elif [ "$cleanup_status" -ne 0 ]; then
            printf "Skill update may be partial; inspect %s. Previous SKILL.md backup retained at %s\n" "$skill_file" "$backup_file" >&2
        fi
    fi
    if [ -n "$recovery_marker" ]; then
        if [ "$cleanup_status" -eq 0 ]; then
            rm -f "$recovery_marker" 2>/dev/null || :
        else
            printf "Skill recovery marker retained at %s; inspect %s before retrying.\n" "$recovery_marker" "$skill_file" >&2
        fi
    fi
    if [ "$lock_owned" -eq 1 ]; then
        rmdir "$lock_dir" 2>/dev/null || :
    fi
    exit "$cleanup_status"
}
trap cleanup 0
trap "exit 1" HUP INT TERM

check_directory_chain "$skills_root"
inspect_target
if [ "$skill_state" = identical ]; then
    printf "OpenCode skill is already current: %s\n" "$skill_file"
    exit 0
fi
check_writable_parent

case "$skill_state" in
    install)
        stage_dir=$(mktemp -d "$skills_root/.api2mcp-setup.stage.XXXXXX") || fail "Cannot stage the OpenCode skill under $skills_root"
        stage_file="$stage_dir/SKILL.md"
        install -m 600 "$source_file" "$stage_file" || fail "Cannot stage canonical OpenCode skill"
        cmp -s "$source_file" "$stage_file" || fail "Staged OpenCode skill does not match the canonical source"
        check_directory_chain "$skill_dir"
        if [ -e "$skill_dir" ] || [ -L "$skill_dir" ]; then
            fail "OpenCode skill destination changed during installation: $skill_dir"
        fi
        recovery_marker=$(mktemp "$skills_root/.api2mcp-setup.pending.XXXXXX") || fail "Cannot create skill recovery marker"
        if ! mkdir "$skill_dir" 2>/dev/null; then
            fail "Cannot create OpenCode skill directory: $skill_dir"
        fi
        check_directory_chain "$skill_dir"
        if ! ln -h "$stage_file" "$skill_file"; then
            fail "Cannot publish canonical OpenCode skill without overwriting an existing file: $skill_file"
        fi
        rm -f "$stage_file" 2>/dev/null || :
        rmdir "$stage_dir" 2>/dev/null || :
        stage_file=
        stage_dir=
        printf "Installed OpenCode skill: %s\n" "$skill_file" || :
        ;;
    add)
        stage_file=$(mktemp "$skill_dir/.api2mcp-setup.new.XXXXXX") || fail "Cannot stage OpenCode skill under $skill_dir"
        install -m 600 "$source_file" "$stage_file" || fail "Cannot stage canonical OpenCode skill"
        cmp -s "$source_file" "$stage_file" || fail "Staged OpenCode skill does not match the canonical source"
        check_directory_chain "$skill_dir"
        if [ -L "$skill_file" ] || [ -e "$skill_file" ]; then
            fail "OpenCode skill destination changed during installation: $skill_file"
        fi
        recovery_marker=$(mktemp "$skills_root/.api2mcp-setup.pending.XXXXXX") || fail "Cannot create skill recovery marker"
        if ! ln -h "$stage_file" "$skill_file"; then
            fail "Cannot publish canonical OpenCode skill without overwriting an existing file: $skill_file"
        fi
        rm -f "$stage_file" 2>/dev/null || :
        stage_file=
        printf "Installed canonical OpenCode skill in existing directory: %s\n" "$skill_file" || :
        ;;
    update)
        backup_file=$(mktemp "$skills_root/.api2mcp-setup.backup.XXXXXX") || fail "Cannot create an OpenCode skill backup under $skills_root"
        cat "$skill_file" > "$backup_file" || fail "Cannot back up the existing OpenCode skill: $skill_file"
        stage_file=$(mktemp "$skill_dir/.api2mcp-setup.new.XXXXXX") || fail "Cannot stage OpenCode skill under $skill_dir"
        install -m 600 "$source_file" "$stage_file" || fail "Cannot stage canonical OpenCode skill"
        cmp -s "$source_file" "$stage_file" || fail "Staged OpenCode skill does not match the canonical source"
        check_directory_chain "$skill_dir"
        if [ -L "$skill_file" ] || [ ! -f "$skill_file" ]; then
            keep_backup=1
            fail "Existing OpenCode skill changed during update: $skill_file. Backup retained at $backup_file"
        fi
        if ! cmp -s "$backup_file" "$skill_file"; then
            keep_backup=1
            fail "Existing OpenCode skill changed during update; no replacement was made. Backup retained at $backup_file"
        fi
        recovery_marker=$(mktemp "$skills_root/.api2mcp-setup.pending.XXXXXX") || fail "Cannot create skill recovery marker"
        keep_backup=1
        if ! mv -f "$stage_file" "$skill_file"; then
            fail "Cannot atomically update OpenCode skill: $skill_file"
        fi
        stage_file=
        printf "Updated OpenCode skill: %s\nPrevious SKILL.md backup: %s\n" "$skill_file" "$backup_file" || :
        ;;
    *)
        fail "Internal error: unknown OpenCode skill installation state"
        ;;
esac
