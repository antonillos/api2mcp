#!/bin/sh
set -eu

repo_dir=$(CDPATH= cd "$(dirname "$0")/.." && pwd -P)
helper="$repo_dir/install-opencode-skill.sh"
installer="$repo_dir/install.sh"
source_file="$repo_dir/skills/api2mcp-setup/SKILL.md"
tmp_root=$(mktemp -d "${TMPDIR:-/tmp}/api2mcp-install-tests.XXXXXX")
tmp_root=$(CDPATH= cd "$tmp_root" && pwd -P)
cleanup() { rm -rf "$tmp_root"; }
trap cleanup 0
trap "exit 1" HUP INT TERM

fail() { printf "FAIL: %s\n" "$*" >&2; exit 1; }
assert_same() {
    cmp -s "$1" "$2" || fail "Files differ: $1 and $2"
}

home_xdg="$tmp_root/home-xdg"
xdg_home="$tmp_root/xdg-home"
mkdir -p "$home_xdg" "$xdg_home"
out="$tmp_root/output.txt"

# Simulate a nonportable ln option that succeeds without publishing a link.
portable_bin="$tmp_root/portable-bin"
mkdir -p "$portable_bin"
cat > "$portable_bin/ln" <<'MOCK_LN'
#!/bin/sh
if [ "${1:-}" = -h ]; then exit 0; fi
exec /bin/ln "$@"
MOCK_LN
chmod 700 "$portable_bin/ln"

# The explicit XDG path is the global OpenCode skills root.
env PATH="$portable_bin:$PATH" HOME="$home_xdg" XDG_CONFIG_HOME="$xdg_home" API2MCP_UPDATE_OPENCODE_SKILL=0 sh "$helper" >"$out"
skill_root="$xdg_home/opencode/skills"
skill_dir="$skill_root/api2mcp-setup"
skill_file="$skill_dir/SKILL.md"
[ -f "$skill_file" ] || fail "XDG skill was not installed"
assert_same "$source_file" "$skill_file"
printf "preserve\n" > "$skill_dir/keep.txt"
output=$(env HOME="$home_xdg" XDG_CONFIG_HOME="$xdg_home" API2MCP_UPDATE_OPENCODE_SKILL=0 sh "$helper")
case "$output" in *"already current"*) ;; *) fail "Identical reinstall was not reported as a no-op" ;; esac
[ -f "$skill_dir/keep.txt" ] || fail "Idempotent reinstall replaced the skill directory"

# Adding a skill to an existing directory must also publish the file.
add_xdg="$tmp_root/add-xdg"
add_dir="$add_xdg/opencode/skills/api2mcp-setup"
mkdir -p "$add_dir"
env PATH="$portable_bin:$PATH" HOME="$home_xdg" XDG_CONFIG_HOME="$add_xdg" API2MCP_UPDATE_OPENCODE_SKILL=1 sh "$helper" >"$out"
assert_same "$source_file" "$add_dir/SKILL.md"

# An unset or relative XDG_CONFIG_HOME falls back to HOME/.config.
home_fallback="$tmp_root/home-fallback"
mkdir -p "$home_fallback"
(
    HOME="$home_fallback"
    unset XDG_CONFIG_HOME API2MCP_UPDATE_OPENCODE_SKILL
    export HOME
    sh "$helper" >"$out"
)
assert_same "$source_file" "$home_fallback/.config/opencode/skills/api2mcp-setup/SKILL.md"
home_relative="$tmp_root/home-relative"
mkdir -p "$home_relative"
env HOME="$home_relative" XDG_CONFIG_HOME="relative/config" API2MCP_UPDATE_OPENCODE_SKILL=0 sh "$helper" >"$out"
assert_same "$source_file" "$home_relative/.config/opencode/skills/api2mcp-setup/SKILL.md"

# A different existing skill conflicts by default and is left untouched.
home_conflict="$tmp_root/home-conflict"
xdg_conflict="$tmp_root/xdg-conflict"
conflict_dir="$xdg_conflict/opencode/skills/api2mcp-setup"
mkdir -p "$home_conflict" "$conflict_dir"
printf "user customization\n" > "$conflict_dir/SKILL.md"
cp "$conflict_dir/SKILL.md" "$tmp_root/custom-skill.md"
if output=$(env HOME="$home_conflict" XDG_CONFIG_HOME="$xdg_conflict" API2MCP_UPDATE_OPENCODE_SKILL=0 sh "$helper" 2>&1); then
    fail "Conflicting skill was overwritten without explicit update"
fi
case "$output" in *"API2MCP_UPDATE_OPENCODE_SKILL=1 ./install.sh"*) ;; *) fail "Conflict did not explain the explicit update step" ;; esac
assert_same "$tmp_root/custom-skill.md" "$conflict_dir/SKILL.md"

# Explicit update replaces only SKILL.md and retains the prior file as a backup.
output=$(env HOME="$home_conflict" XDG_CONFIG_HOME="$xdg_conflict" API2MCP_UPDATE_OPENCODE_SKILL=1 sh "$helper")
assert_same "$source_file" "$conflict_dir/SKILL.md"
case "$output" in *"backup"*) ;; *) fail "Explicit update did not report the retained backup" ;; esac
backup_found=0
for backup in "$xdg_conflict/opencode/skills"/.api2mcp-setup.backup.*; do
    [ -f "$backup" ] || continue
    if cmp -s "$tmp_root/custom-skill.md" "$backup"; then backup_found=1; fi
done
[ "$backup_found" -eq 1 ] || fail "Explicit update did not preserve the old skill"

# Refuse a linked skill directory and a linked SKILL.md without modifying their targets.
home_link="$tmp_root/home-link"
xdg_link="$tmp_root/xdg-link"
outside="$tmp_root/outside"
mkdir -p "$home_link" "$xdg_link/opencode/skills" "$outside"
printf "untouched\n" > "$outside/sentinel"
ln -s "$outside" "$xdg_link/opencode/skills/api2mcp-setup"
if env HOME="$home_link" XDG_CONFIG_HOME="$xdg_link" API2MCP_UPDATE_OPENCODE_SKILL=1 sh "$helper" >"$out" 2>&1; then
    fail "Symlinked skill directory was accepted"
fi
sentinel_value=
IFS= read -r sentinel_value < "$outside/sentinel"
[ "$sentinel_value" = "untouched" ] || fail "Symlink target was modified"
home_file_link="$tmp_root/home-file-link"
xdg_file_link="$tmp_root/xdg-file-link"
mkdir -p "$home_file_link" "$xdg_file_link/opencode/skills/api2mcp-setup"
ln -s "$outside/sentinel" "$xdg_file_link/opencode/skills/api2mcp-setup/SKILL.md"
if env HOME="$home_file_link" XDG_CONFIG_HOME="$xdg_file_link" API2MCP_UPDATE_OPENCODE_SKILL=1 sh "$helper" >"$out" 2>&1; then
    fail "Symlinked SKILL.md was accepted"
fi
sentinel_value=
IFS= read -r sentinel_value < "$outside/sentinel"
[ "$sentinel_value" = "untouched" ] || fail "Symlinked SKILL.md target was modified"

# Exercise install.sh end to end with fake Cargo/Rust tools; no compilation or network.
mock_bin="$tmp_root/mock-bin"
mkdir -p "$mock_bin"
cat > "$mock_bin/rustc" <<"MOCK_RUSTC"
#!/bin/sh
printf "host: test-target\n"
MOCK_RUSTC
cat > "$mock_bin/cargo" <<"MOCK_CARGO"
#!/bin/sh
set -eu
if [ -n "${CARGO_TEST_MARKER:-}" ]; then printf "called\n" > "$CARGO_TEST_MARKER"; fi
if [ "${CARGO_LATE_CONFLICT:-0}" = "1" ]; then
    mkdir -p "$XDG_CONFIG_HOME/opencode/skills/api2mcp-setup"
    printf "late conflict\n" > "$XDG_CONFIG_HOME/opencode/skills/api2mcp-setup/SKILL.md"
fi
target_dir=
target=
while [ "$#" -gt 0 ]; do
    case "$1" in
        --target-dir) target_dir=$2; shift 2 ;;
        --target) target=$2; shift 2 ;;
        *) shift ;;
    esac
done
[ -n "$target_dir" ] && [ -n "$target" ]
mkdir -p "$target_dir/$target/release"
printf "mock api2mcp binary\n" > "$target_dir/$target/release/api2mcp"
MOCK_CARGO
chmod 700 "$mock_bin/rustc" "$mock_bin/cargo"
cp "$portable_bin/ln" "$mock_bin/ln"

# A conflict is diagnosed before invoking the build tool or changing the binary.
install_home="$tmp_root/install-home"
install_xdg="$tmp_root/install-xdg"
install_dir="$tmp_root/install-bin"
build_dir="$tmp_root/build-output"
install_skill_dir="$install_xdg/opencode/skills/api2mcp-setup"
mkdir -p "$install_home" "$install_skill_dir"
printf "another skill\n" > "$install_skill_dir/SKILL.md"
marker="$tmp_root/cargo-was-called"
if env PATH="$mock_bin:/usr/bin:/bin" HOME="$install_home" XDG_CONFIG_HOME="$install_xdg" INSTALL_DIR="$install_dir" CARGO_TARGET_DIR="$build_dir" CARGO_TEST_MARKER="$marker" API2MCP_UPDATE_OPENCODE_SKILL=0 sh "$installer" >"$out" 2>&1; then
    fail "install.sh accepted a conflicting global skill"
fi
[ ! -e "$marker" ] || fail "Cargo ran before skill conflict preflight"
[ ! -e "$install_dir/api2mcp" ] || fail "Binary changed despite skill conflict"
rm -f "$install_skill_dir/SKILL.md"
rmdir "$install_skill_dir"

# Default installation and identical reinstall use only the temporary HOME/XDG.
env PATH="$mock_bin:/usr/bin:/bin" HOME="$install_home" XDG_CONFIG_HOME="$install_xdg" INSTALL_DIR="$install_dir" CARGO_TARGET_DIR="$build_dir" CARGO_TEST_MARKER= API2MCP_UPDATE_OPENCODE_SKILL=0 sh "$installer" >"$out"
[ -f "$install_dir/api2mcp" ] || fail "Normal install did not place the binary"
assert_same "$source_file" "$install_skill_dir/SKILL.md"
cp "$install_dir/api2mcp" "$tmp_root/expected-binary"
env PATH="$mock_bin:/usr/bin:/bin" HOME="$install_home" XDG_CONFIG_HOME="$install_xdg" INSTALL_DIR="$install_dir" CARGO_TARGET_DIR="$build_dir" CARGO_TEST_MARKER= API2MCP_UPDATE_OPENCODE_SKILL=0 sh "$installer" >"$out"
assert_same "$source_file" "$install_skill_dir/SKILL.md"
assert_same "$tmp_root/expected-binary" "$install_dir/api2mcp"

# Identical content without execute permission is a conflict, not a successful install.
nonexec_dir="$tmp_root/nonexec-bin"
nonexec_xdg="$tmp_root/nonexec-xdg"
mkdir -p "$nonexec_dir"
cp "$tmp_root/expected-binary" "$nonexec_dir/api2mcp"
chmod 644 "$nonexec_dir/api2mcp"
if env PATH="$mock_bin:/usr/bin:/bin" HOME="$install_home" XDG_CONFIG_HOME="$nonexec_xdg" INSTALL_DIR="$nonexec_dir" CARGO_TARGET_DIR="$tmp_root/nonexec-build" API2MCP_UPDATE_OPENCODE_SKILL=0 sh "$installer" >"$out" 2>&1; then
    fail "Non-executable identical binary was accepted"
fi
case "$(cat "$out")" in *"not executable"*) ;; *) fail "Non-executable binary conflict was not reported" ;; esac
[ ! -x "$nonexec_dir/api2mcp" ] || fail "Installer changed binary permissions"
assert_same "$tmp_root/expected-binary" "$nonexec_dir/api2mcp"
[ ! -e "$nonexec_xdg/opencode/skills/api2mcp-setup/SKILL.md" ] || fail "Skill changed after binary permission conflict"

# A late conflict leaves the published binary and its backup for recovery.
late_home="$tmp_root/late-home"
late_xdg="$tmp_root/late-xdg"
late_install_dir="$tmp_root/late-bin"
late_build_dir="$tmp_root/late-build"
mkdir -p "$late_home" "$late_install_dir"
printf "previous binary\n" > "$late_install_dir/api2mcp"
cp "$late_install_dir/api2mcp" "$tmp_root/previous-binary"
if env PATH="$mock_bin:/usr/bin:/bin" HOME="$late_home" XDG_CONFIG_HOME="$late_xdg" INSTALL_DIR="$late_install_dir" CARGO_TARGET_DIR="$late_build_dir" CARGO_TEST_MARKER= CARGO_LATE_CONFLICT=1 API2MCP_UPDATE_OPENCODE_SKILL=0 sh "$installer" >"$out" 2>&1; then
    fail "install.sh accepted a conflict introduced after preflight"
fi
assert_same "$tmp_root/expected-binary" "$late_install_dir/api2mcp"
[ -f "$late_xdg/opencode/skills/api2mcp-setup/SKILL.md" ] || fail "Late conflict fixture was not created"
backup_found=0
for backup in "$late_install_dir"/.api2mcp.backup.*; do
    [ -f "$backup" ] || continue
    cmp -s "$tmp_root/previous-binary" "$backup" && backup_found=1
done
[ "$backup_found" -eq 1 ] || fail "Partial install lost binary backup"
case "$(cat "$out")" in *"Installation may be partial"*) ;; *) fail "Partial installation was not reported" ;; esac
# A retry must report the external skill conflict and not overwrite it.
if env PATH="$mock_bin:/usr/bin:/bin" HOME="$late_home" XDG_CONFIG_HOME="$late_xdg" INSTALL_DIR="$late_install_dir" CARGO_TARGET_DIR="$late_build_dir" API2MCP_UPDATE_OPENCODE_SKILL=0 sh "$installer" >"$out" 2>&1; then
    fail "Retry accepted external skill conflict"
fi
[ "$(cat "$late_xdg/opencode/skills/api2mcp-setup/SKILL.md")" = 'late conflict' ] || fail "Retry changed external skill"
# If the binary changed after the partial install, the retained backup blocks replacement.
rm "$late_xdg/opencode/skills/api2mcp-setup/SKILL.md"
rmdir "$late_xdg/opencode/skills/api2mcp-setup"
printf 'external binary\n' > "$late_install_dir/api2mcp"
if env PATH="$mock_bin:/usr/bin:/bin" HOME="$late_home" XDG_CONFIG_HOME="$late_xdg" INSTALL_DIR="$late_install_dir" CARGO_TARGET_DIR="$late_build_dir" API2MCP_UPDATE_OPENCODE_SKILL=0 sh "$installer" >"$out" 2>&1; then
    fail "Retry overwrote externally changed binary"
fi
[ "$(cat "$late_install_dir/api2mcp")" = 'external binary' ] || fail "External binary changed on retry"

# A first install interrupted by a late conflict retains a recovery marker.
first_xdg="$tmp_root/first-late-xdg"
first_dir="$tmp_root/first-late-bin"
if env PATH="$mock_bin:/usr/bin:/bin" HOME="$late_home" XDG_CONFIG_HOME="$first_xdg" INSTALL_DIR="$first_dir" CARGO_TARGET_DIR="$tmp_root/first-late-build" CARGO_LATE_CONFLICT=1 API2MCP_UPDATE_OPENCODE_SKILL=0 sh "$installer" >"$out" 2>&1; then
    fail "First install accepted late conflict"
fi
assert_same "$tmp_root/expected-binary" "$first_dir/api2mcp"
marker_found=0
for marker in "$first_dir"/.api2mcp.pending.*; do
    [ -f "$marker" ] && marker_found=1
done
[ "$marker_found" -eq 1 ] || fail "First-install recovery marker was not retained"
rm "$first_xdg/opencode/skills/api2mcp-setup/SKILL.md"
rmdir "$first_xdg/opencode/skills/api2mcp-setup"
printf 'external binary\n' > "$first_dir/api2mcp"
if env PATH="$mock_bin:/usr/bin:/bin" HOME="$late_home" XDG_CONFIG_HOME="$first_xdg" INSTALL_DIR="$first_dir" CARGO_TARGET_DIR="$tmp_root/first-late-build" API2MCP_UPDATE_OPENCODE_SKILL=0 sh "$installer" >"$out" 2>&1; then
    fail "First-install retry overwrote external binary"
fi
[ "$(cat "$first_dir/api2mcp")" = 'external binary' ] || fail "External first-install binary was changed"

# Explicit integrated update also retains a backup and leaves JSON configuration alone.
printf "old installed skill\n" > "$install_skill_dir/SKILL.md"
cp "$install_skill_dir/SKILL.md" "$tmp_root/old-installed-skill.md"
env PATH="$mock_bin:/usr/bin:/bin" HOME="$install_home" XDG_CONFIG_HOME="$install_xdg" INSTALL_DIR="$install_dir" CARGO_TARGET_DIR="$build_dir" CARGO_TEST_MARKER= API2MCP_UPDATE_OPENCODE_SKILL=1 sh "$installer" >"$out"
assert_same "$source_file" "$install_skill_dir/SKILL.md"
backup_found=0
for backup in "$install_xdg/opencode/skills"/.api2mcp-setup.backup.*; do
    [ -f "$backup" ] || continue
    if cmp -s "$tmp_root/old-installed-skill.md" "$backup"; then backup_found=1; fi
done
[ "$backup_found" -eq 1 ] || fail "install.sh update did not retain the old skill"
[ ! -e "$install_xdg/opencode/opencode.json" ] || fail "Skill installation modified OpenCode JSON configuration"
[ ! -e "$install_xdg/opencode/opencode.jsonc" ] || fail "Skill installation modified OpenCode JSONC configuration"

# A wrapper changes the target exactly when the backup is compared and verifies
# the backup is already private while its content is copied.
race_bin="$tmp_root/race-bin"
mkdir -p "$race_bin"
cat > "$race_bin/cat" <<'MOCK_CAT'
#!/bin/sh
for backup in "$XDG_CONFIG_HOME"/opencode/skills/.api2mcp-setup.backup.*; do
    [ -f "$backup" ] || continue
    mode=$(stat -f %Lp "$backup" 2>/dev/null) || mode=$(stat -c %a "$backup")
    [ "$mode" = 600 ] || exit 99
    printf 'checked\n' > "$PERMISSION_MARKER"
done
exec /bin/cat "$@"
MOCK_CAT
cat > "$race_bin/cmp" <<'MOCK_CMP'
#!/bin/sh
case "$2" in
    */.api2mcp-setup.backup.*)
        printf 'concurrent edit\n' > "$3" ;;
esac
exec /usr/bin/cmp "$@"
MOCK_CMP
chmod 700 "$race_bin/cat" "$race_bin/cmp"
race_xdg="$tmp_root/race-xdg"
race_dir="$race_xdg/opencode/skills/api2mcp-setup"
mkdir -p "$race_dir"
printf 'original content\n' > "$race_dir/SKILL.md"
chmod 644 "$race_dir/SKILL.md"
if output=$(env PATH="$race_bin:/usr/bin:/bin" HOME="$install_home" XDG_CONFIG_HOME="$race_xdg" PERMISSION_MARKER="$tmp_root/permission-marker" API2MCP_UPDATE_OPENCODE_SKILL=1 sh "$helper" 2>&1); then
    fail "Concurrent skill update succeeded"
fi
case "$output" in *"Backup retained at"*) ;; *) fail "Concurrent update did not report retained backup" ;; esac
[ -f "$tmp_root/permission-marker" ] || fail "Backup mode was not checked during copy"
[ "$(cat "$race_dir/SKILL.md")" = 'concurrent edit' ] || fail "Concurrent change was overwritten"
backup_found=0
for backup in "$race_xdg/opencode/skills"/.api2mcp-setup.backup.*; do
    [ -f "$backup" ] || continue
    [ "$(cat "$backup")" = 'original content' ] && backup_found=1
done
[ "$backup_found" -eq 1 ] || fail "Concurrent update backup was deleted"

# Signal the installer immediately after publishing the binary, before helper.
signal_bin="$tmp_root/signal-bin"
mkdir -p "$signal_bin"
cp "$mock_bin/rustc" "$mock_bin/cargo" "$signal_bin/"
cat > "$signal_bin/mv" <<'MOCK_MV'
#!/bin/sh
case "$2" in
    */.api2mcp.stage.*)
        /bin/mv "$@" || exit $?
        if [ "${TEST_CHANGE:-}" = change ]; then printf 'concurrent binary\n' > "$3"; fi
        kill -s "$TEST_SIGNAL" "$PPID"
        exit 0 ;;
    */.api2mcp.backup.*)
        [ "${TEST_RESTORE_FAIL:-0}" = 0 ] || exit 1 ;;
esac
exec /bin/mv "$@"
MOCK_MV
chmod 700 "$signal_bin/mv"
for signal in HUP INT TERM; do
    signal_xdg="$tmp_root/signal-xdg-$signal"
    signal_dir="$tmp_root/signal-install-$signal"
    mkdir -p "$signal_dir"
    printf 'previous binary\n' > "$signal_dir/api2mcp"
    if env PATH="$signal_bin:/usr/bin:/bin" HOME="$install_home" XDG_CONFIG_HOME="$signal_xdg" INSTALL_DIR="$signal_dir" CARGO_TARGET_DIR="$tmp_root/signal-build-$signal" TEST_SIGNAL="$signal" API2MCP_UPDATE_OPENCODE_SKILL=0 sh "$installer" >"$out" 2>&1; then
        fail "Installer accepted $signal"
    fi
    assert_same "$tmp_root/expected-binary" "$signal_dir/api2mcp"
    backup_found=0
    for backup in "$signal_dir"/.api2mcp.backup.*; do
        [ -f "$backup" ] || continue
        cmp -s "$tmp_root/previous-binary" "$backup" && backup_found=1
    done
    [ "$backup_found" -eq 1 ] || fail "Signal lost the previous binary backup"
done

# A concurrent binary edit is not rolled back; the backup is preserved.
for scenario in change; do
    signal_dir="$tmp_root/signal-install-$scenario"
    mkdir -p "$signal_dir"
    printf 'previous binary\n' > "$signal_dir/api2mcp"
    change=
    restore_fail=0
    [ "$scenario" != change ] || change=change
    [ "$scenario" != restore ] || restore_fail=1
    if env PATH="$signal_bin:/usr/bin:/bin" HOME="$install_home" XDG_CONFIG_HOME="$tmp_root/signal-xdg-$scenario" INSTALL_DIR="$signal_dir" CARGO_TARGET_DIR="$tmp_root/signal-build-$scenario" TEST_SIGNAL=TERM TEST_CHANGE="$change" TEST_RESTORE_FAIL="$restore_fail" API2MCP_UPDATE_OPENCODE_SKILL=0 sh "$installer" >"$out" 2>&1; then
        fail "Interrupted installation unexpectedly succeeded"
    fi
    backup_found=0
    for backup in "$signal_dir"/.api2mcp.backup.*; do
        [ -f "$backup" ] || continue
        cmp -s "$tmp_root/previous-binary" "$backup" && backup_found=1
    done
    [ "$backup_found" -eq 1 ] || fail "Partial install did not retain the previous binary"
    if [ "$scenario" = change ]; then
        [ "$(cat "$signal_dir/api2mcp")" = 'concurrent binary' ] || fail "Rollback overwrote a concurrent binary edit"
    fi
done

# Interrupt immediately after mkdir, before the helper can record its success.
mkdir_signal_bin="$tmp_root/mkdir-signal-bin"
mkdir -p "$mkdir_signal_bin"
cat > "$mkdir_signal_bin/mkdir" <<'MOCK_MKDIR'
#!/bin/sh
if [ "$#" -eq 1 ] && [ "$1" = "${TEST_MKDIR_TARGET:-}" ]; then
    /bin/mkdir "$@" || exit $?
    if [ "${TEST_MKDIR_EXTERNAL:-0}" = 1 ]; then printf 'external content\n' > "$1/external.txt"; fi
    kill -s TERM "$PPID"
    exit 0
fi
exec /bin/mkdir "$@"
MOCK_MKDIR
chmod 700 "$mkdir_signal_bin/mkdir"
for injected in 0 1; do
    mkdir_xdg="$tmp_root/mkdir-signal-xdg-$injected"
    mkdir_root="$mkdir_xdg/opencode/skills"
    mkdir_target="$mkdir_root/api2mcp-setup"
    mkdir -p "$mkdir_root"
    if env PATH="$mkdir_signal_bin:/usr/bin:/bin" HOME="$install_home" XDG_CONFIG_HOME="$mkdir_xdg" TEST_MKDIR_TARGET="$mkdir_target" TEST_MKDIR_EXTERNAL="$injected" API2MCP_UPDATE_OPENCODE_SKILL=0 /bin/sh "$helper" >"$out" 2>&1; then
        fail "Interrupted mkdir unexpectedly succeeded"
    fi
    [ -d "$mkdir_target" ] || fail "Interrupted target directory was deleted"
    found=0
    for marker in "$mkdir_root"/.api2mcp-setup.pending.*; do
        [ -f "$marker" ] && found=1
    done
    [ "$found" -eq 1 ] || fail "Missing marker after interrupted mkdir"
    case "$(cat "$out")" in *"recovery marker retained"*) ;; *) fail "Missing recovery instructions after mkdir" ;; esac
    for update in 0 1; do
        if output=$(env HOME="$install_home" XDG_CONFIG_HOME="$mkdir_xdg" API2MCP_UPDATE_OPENCODE_SKILL="$update" /bin/sh "$helper" 2>&1); then
            fail "Retry bypassed recovery marker"
        fi
        case "$output" in *"recovery marker"*) ;; *) fail "Retry omitted recovery marker" ;; esac
    done
    if [ "$injected" -eq 1 ]; then
        [ "$(cat "$mkdir_target/external.txt")" = 'external content' ] || fail "Concurrent directory content was removed"
    else
        # Simulate reviewed recovery: remove only the known empty directory and marker.
        rmdir "$mkdir_target"
        rm "$mkdir_root"/.api2mcp-setup.pending.*
        env HOME="$install_home" XDG_CONFIG_HOME="$mkdir_xdg" API2MCP_UPDATE_OPENCODE_SKILL=0 /bin/sh "$helper" >"$out" || fail "Retry after reviewed recovery failed"
        assert_same "$source_file" "$mkdir_target/SKILL.md"
    fi
done

# A signal immediately after lock mkdir can leave a stale lock before traps exist.
lock_xdg="$tmp_root/lock-signal-xdg"
lock_root="$lock_xdg/opencode/skills"
lock_target="$lock_root/.api2mcp-setup.lock"
mkdir -p "$lock_root"
if env PATH="$mkdir_signal_bin:/usr/bin:/bin" HOME="$install_home" XDG_CONFIG_HOME="$lock_xdg" TEST_MKDIR_TARGET="$lock_target" API2MCP_UPDATE_OPENCODE_SKILL=0 /bin/sh "$helper" >"$out" 2>&1; then
    fail "Interrupted lock creation unexpectedly succeeded"
fi
[ -d "$lock_target" ] || fail "Signal did not leave the pre-trap lock"
[ ! -e "$lock_root/api2mcp-setup/SKILL.md" ] || fail "Interrupted lock creation installed a skill"
if output=$(env HOME="$install_home" XDG_CONFIG_HOME="$lock_xdg" API2MCP_UPDATE_OPENCODE_SKILL=0 /bin/sh "$helper" 2>&1); then
    fail "Retry accepted the stale lock"
fi
case "$output" in *"Verify no api2mcp installer is running"*"remove a stale lock only after that check"*) ;; *) fail "Lock diagnostic omitted the active-installer safety check" ;; esac
[ -d "$lock_target" ] || fail "Retry automatically removed the lock"
# The foreground helper has exited, and this isolated XDG has no other installer.
# Only after establishing that fixture condition, remove its known stale lock.
rmdir "$lock_target"
env HOME="$install_home" XDG_CONFIG_HOME="$lock_xdg" API2MCP_UPDATE_OPENCODE_SKILL=0 /bin/sh "$helper" >"$out" || fail "Retry after verified stale lock removal failed"
assert_same "$source_file" "$lock_root/api2mcp-setup/SKILL.md"

# Inject a signal immediately after the skill rename or into its waiting parent.
skill_signal_bin="$tmp_root/skill-signal-bin"
mkdir -p "$skill_signal_bin"
cp "$mock_bin/rustc" "$mock_bin/cargo" "$skill_signal_bin/"
cat > "$skill_signal_bin/mv" <<'MOCK_SKILL_MV'
#!/bin/sh
case "$2" in
    */.api2mcp-setup.new.*)
        if [ "${TEST_SKILL_SIGNAL:-}" = fail ]; then exit 1; fi
        /bin/mv "$@" || exit $?
        if [ "${TEST_SKILL_SIGNAL:-}" = parent ]; then
            parent=$(ps -o ppid= -p "$PPID")
            kill -s TERM "$parent"
        else
            kill -s TERM "$PPID"
        fi
        exit 0 ;;
esac
exec /bin/mv "$@"
MOCK_SKILL_MV
chmod 700 "$skill_signal_bin/mv"
for mode in helper parent fail; do
    sx="$tmp_root/skill-signal-$mode"
    sd="$sx/opencode/skills/api2mcp-setup"
    bd="$tmp_root/skill-signal-binary-$mode"
    mkdir -p "$sd" "$bd"
    printf 'old skill\n' > "$sd/SKILL.md"
    printf 'previous binary\n' > "$bd/api2mcp"
    if env PATH="$skill_signal_bin:/usr/bin:/bin" HOME="$install_home" XDG_CONFIG_HOME="$sx" INSTALL_DIR="$bd" CARGO_TARGET_DIR="$tmp_root/skill-build-$mode" TEST_SKILL_SIGNAL="$mode" API2MCP_UPDATE_OPENCODE_SKILL=1 /bin/sh "$installer" >"$out" 2>&1; then
        fail "Skill signal/failure unexpectedly succeeded: $mode"
    fi
    assert_same "$tmp_root/expected-binary" "$bd/api2mcp"
    if [ "$mode" = fail ]; then
        [ "$(cat "$sd/SKILL.md")" = 'old skill' ] || fail "Failed publication changed skill"
    else
        assert_same "$source_file" "$sd/SKILL.md"
    fi
    found=0
    for backup in "$sx/opencode/skills"/.api2mcp-setup.backup.*; do
        [ -f "$backup" ] || continue
        [ "$(cat "$backup")" = 'old skill' ] && found=1
    done
    [ "$found" -eq 1 ] || fail "Skill backup lost on $mode"
    found=0
    for backup in "$bd"/.api2mcp.backup.*; do
        [ -f "$backup" ] || continue
        cmp -s "$tmp_root/previous-binary" "$backup" && found=1
    done
    [ "$found" -eq 1 ] || fail "Binary backup lost on $mode"
    case "$(cat "$out")" in *"Installation may be partial"*) ;; *) fail "Missing partial-state report: $mode" ;; esac
    if [ "$mode" != fail ]; then
        # No update flag: the already published skill must be a no-op on retry.
        env PATH="$mock_bin:/usr/bin:/bin" HOME="$install_home" XDG_CONFIG_HOME="$sx" INSTALL_DIR="$bd" CARGO_TARGET_DIR="$tmp_root/skill-build-$mode" API2MCP_UPDATE_OPENCODE_SKILL=0 /bin/sh "$installer" >"$out" 2>&1 || fail "Identical skill retry failed: $mode"
        assert_same "$source_file" "$sd/SKILL.md"
        printf 'external skill change\n' > "$sd/SKILL.md"
        if env PATH="$mock_bin:/usr/bin:/bin" HOME="$install_home" XDG_CONFIG_HOME="$sx" INSTALL_DIR="$bd" CARGO_TARGET_DIR="$tmp_root/skill-build-$mode" API2MCP_UPDATE_OPENCODE_SKILL=1 /bin/sh "$installer" >"$out" 2>&1; then
            fail "Recovery retry overwrote externally changed skill: $mode"
        fi
        [ "$(cat "$sd/SKILL.md")" = 'external skill change' ] || fail "External skill change was overwritten"
    fi
done

# Signal the parent after the helper has returned successfully.
after_bin="$tmp_root/after-helper-bin"
mkdir -p "$after_bin"
cp "$mock_bin/rustc" "$mock_bin/cargo" "$after_bin/"
cat > "$after_bin/sh" <<'MOCK_SH'
#!/bin/sh
case "$1:$#" in
    */install-opencode-skill.sh:1)
        /bin/sh "$@" || exit $?
        kill -s TERM "$PPID"
        exit 0 ;;
esac
exec /bin/sh "$@"
MOCK_SH
chmod 700 "$after_bin/sh"
after_xdg="$tmp_root/after-helper-xdg"
after_dir="$tmp_root/after-helper-install"
mkdir -p "$after_dir"
printf 'previous binary\n' > "$after_dir/api2mcp"
if env PATH="$after_bin:/usr/bin:/bin" HOME="$install_home" XDG_CONFIG_HOME="$after_xdg" INSTALL_DIR="$after_dir" CARGO_TARGET_DIR="$tmp_root/after-helper-build" API2MCP_UPDATE_OPENCODE_SKILL=0 /bin/sh "$installer" >"$out" 2>&1; then
    fail "Signal after helper unexpectedly succeeded"
fi
assert_same "$tmp_root/expected-binary" "$after_dir/api2mcp"
assert_same "$source_file" "$after_xdg/opencode/skills/api2mcp-setup/SKILL.md"
case "$(cat "$out")" in *"Installation may be partial"*) ;; *) fail "Missing post-helper partial report" ;; esac
printf 'external skill after helper\n' > "$after_xdg/opencode/skills/api2mcp-setup/SKILL.md"
if env PATH="$mock_bin:/usr/bin:/bin" HOME="$install_home" XDG_CONFIG_HOME="$after_xdg" INSTALL_DIR="$after_dir" CARGO_TARGET_DIR="$tmp_root/after-helper-build" API2MCP_UPDATE_OPENCODE_SKILL=1 /bin/sh "$installer" >"$out" 2>&1; then
    fail "Post-helper retry overwrote an externally changed skill"
fi
[ "$(cat "$after_xdg/opencode/skills/api2mcp-setup/SKILL.md")" = 'external skill after helper' ] || fail "External skill was changed on retry"

# A previously current binary also leaves a marker if the helper is interrupted.
current_dir="$tmp_root/current-binary-signal"
current_xdg="$tmp_root/current-binary-xdg"
mkdir -p "$current_dir"
cp "$tmp_root/expected-binary" "$current_dir/api2mcp"
if env PATH="$after_bin:/usr/bin:/bin" HOME="$install_home" XDG_CONFIG_HOME="$current_xdg" INSTALL_DIR="$current_dir" CARGO_TARGET_DIR="$tmp_root/current-binary-build" API2MCP_UPDATE_OPENCODE_SKILL=0 /bin/sh "$installer" >"$out" 2>&1; then
    fail "Signal with current binary unexpectedly succeeded"
fi
found=0
for marker in "$current_dir"/.api2mcp.pending.*; do
    [ -f "$marker" ] && found=1
done
[ "$found" -eq 1 ] || fail "Signal with current binary lost recovery marker"
printf 'external current skill\n' > "$current_xdg/opencode/skills/api2mcp-setup/SKILL.md"
if env PATH="$mock_bin:/usr/bin:/bin" HOME="$install_home" XDG_CONFIG_HOME="$current_xdg" INSTALL_DIR="$current_dir" CARGO_TARGET_DIR="$tmp_root/current-binary-build" API2MCP_UPDATE_OPENCODE_SKILL=1 /bin/sh "$installer" >"$out" 2>&1; then
    fail "Current-binary retry accepted changed skill"
fi
[ "$(cat "$current_xdg/opencode/skills/api2mcp-setup/SKILL.md")" = 'external current skill' ] || fail "Current-binary retry changed external skill"

# Rust toolchain detection uses the repository, not the invocation directory.
cat > "$mock_bin/rustc" <<'MOCK_RUSTC_CONTEXT'
#!/bin/sh
[ "$(pwd -P)" = "$EXPECTED_REPO" ] || exit 1
printf 'host: repository-target\n'
MOCK_RUSTC_CONTEXT
chmod 700 "$mock_bin/rustc"
mkdir -p "$tmp_root/invocation"
(
    cd "$tmp_root/invocation"
    env PATH="$mock_bin:/usr/bin:/bin" HOME="$install_home" XDG_CONFIG_HOME="$tmp_root/context-xdg" INSTALL_DIR="$tmp_root/context-bin" CARGO_TARGET_DIR="$tmp_root/context-build" EXPECTED_REPO="$repo_dir" API2MCP_UPDATE_OPENCODE_SKILL=0 sh "$installer" >"$out"
)
[ -f "$tmp_root/context-build/repository-target/release/api2mcp" ] || fail "Wrong rustc context"

printf "%s\n" "PASS: OpenCode skill installation and regression tests"
