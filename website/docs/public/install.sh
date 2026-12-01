#!/bin/sh
# Install script for meshc and meshpkg - the Mesh CLI tools
# Usage: sh -c 'script=$(curl -fsSL https://meshlang.dev/install.sh) && test -n "$script" && sh -c "$script" mesh-install "$@"' --
# Agent: sh -c 'script=$(curl -fsSL https://meshlang.dev/install.sh) && test -n "$script" && sh -c "$script" mesh-install --agent "$@"' --
set -eu

REPO="hyperpush-org/mesh-lang"
INSTALL_DIR="$HOME/.mesh/bin"
LIB_DIR="$HOME/.mesh/lib"
ENV_FILE="$HOME/.mesh/env"
VERSION_FILE="$HOME/.mesh/version"
MARKER="# Mesh compiler"
RELEASE_API_URL="${MESH_INSTALL_RELEASE_API_URL:-https://api.github.com/repos/${REPO}/releases/latest}"
RELEASE_BASE_URL="${MESH_INSTALL_RELEASE_BASE_URL:-https://github.com/${REPO}/releases/download}"
DOWNLOAD_TIMEOUT_SEC="${MESH_INSTALL_DOWNLOAD_TIMEOUT_SEC:-120}"
# A positive whole number of seconds, as install.ps1 accepts; else the default.
case "$DOWNLOAD_TIMEOUT_SEC" in
    '' | *[!0-9]* | 0*) DOWNLOAD_TIMEOUT_SEC=120 ;;
esac
STRICT_PROOF_MODE="${MESH_INSTALL_STRICT_PROOF:-0}"

# --- Color output ---

_use_color() {
    if [ "${request_mode:-unattended}" != interactive ] || [ -n "${NO_COLOR:-}" ] || [ "${TERM:-}" = dumb ]; then
        return 1
    fi
    if [ -t 1 ]; then
        return 0
    fi
    return 1
}

proof_mode_enabled() {
    case "$STRICT_PROOF_MODE" in
        1 | true | TRUE | yes | YES | on | ON)
            return 0
            ;;
        *)
            return 1
            ;;
    esac
}

say() {
    printf '%s\n' "$1"
}

say_green() {
    if _use_color; then
        printf '\033[32m%s\033[0m\n' "$1"
    else
        printf '%s\n' "$1"
    fi
}

say_red() {
    if _use_color; then
        printf '\033[31m%s\033[0m\n' "$1" >&2
    else
        printf '%s\n' "$1" >&2
    fi
}

# --- Download helper ---

_downloader=""

detect_downloader() {
    if command -v curl > /dev/null 2>&1; then
        _downloader="curl"
    elif command -v wget > /dev/null 2>&1; then
        _downloader="wget"
    else
        say_red "error: Need curl or wget to download Mesh tools."
        return 1
    fi
}

download() {
    local _url="$1"
    local _output="$2"

    if [ "$_downloader" = "curl" ]; then
        curl -sSfL --connect-timeout 10 --max-time "$DOWNLOAD_TIMEOUT_SEC" "$_url" -o "$_output"
    elif [ "$_downloader" = "wget" ]; then
        wget -q --timeout="$DOWNLOAD_TIMEOUT_SEC" -O "$_output" "$_url"
    fi
}

download_to_stdout() {
    local _url="$1"

    if [ "$_downloader" = "curl" ]; then
        curl -sSfL --connect-timeout 10 --max-time "$DOWNLOAD_TIMEOUT_SEC" "$_url"
    elif [ "$_downloader" = "wget" ]; then
        wget -q --timeout="$DOWNLOAD_TIMEOUT_SEC" -O- "$_url"
    fi
}

# --- Platform detection ---

detect_platform() {
    local _ostype _cputype

    _ostype="$(uname -s)"
    _cputype="$(uname -m)"

    case "$_ostype" in
        Linux)
            _ostype="unknown-linux-gnu"
            ;;
        Darwin)
            _ostype="apple-darwin"
            if [ "$_cputype" = "x86_64" ]; then
                if sysctl -n hw.optional.arm64 2>/dev/null | grep -q "1"; then
                    _cputype="aarch64"
                fi
            fi
            ;;
        MINGW* | MSYS* | CYGWIN*)
            say_red "error: Windows detected. Please use install.ps1 instead:"
            say_red "  powershell -ExecutionPolicy ByPass -c \"& ([scriptblock]::Create((irm -UseBasicParsing -ErrorAction Stop https://meshlang.dev/install.ps1)))\""
            return 1
            ;;
        *)
            say_red "error: Unsupported OS: $_ostype"
            return 1
            ;;
    esac

    case "$_cputype" in
        x86_64 | amd64)
            _cputype="x86_64"
            ;;
        aarch64 | arm64)
            _cputype="aarch64"
            ;;
        *)
            say_red "error: Unsupported architecture: $_cputype"
            return 1
            ;;
    esac

    echo "${_cputype}-${_ostype}"
}

# --- Version management ---

get_latest_version() {
    local _response _version

    if ! _response="$(download_to_stdout "$RELEASE_API_URL")"; then
        say_red "error: Failed to fetch release metadata."
        say_red "  URL: $RELEASE_API_URL"
        return 1
    fi

    if command -v jq > /dev/null 2>&1; then
        _version="$(printf '%s\n' "$_response" | jq -r '.tag_name // empty' | sed 's/^v//')"
    else
        _version="$(printf '%s\n' "$_response" | grep '"tag_name"' | sed 's/.*"v\{0,1\}\([^"]*\)".*/\1/' | head -n 1)"
    fi

    if [ -z "$_version" ] || [ "$_version" = "null" ]; then
        say_red "error: Release metadata did not contain tag_name."
        say_red "  URL: $RELEASE_API_URL"
        return 1
    fi

    echo "$_version"
}

check_update_needed() {
    local _target_version="$1"

    if [ -f "$VERSION_FILE" ]; then
        local _current
        _current="$(cat "$VERSION_FILE")"
        if [ "$_current" = "$_target_version" ]; then
            say_green "meshc and meshpkg v${_target_version} are already installed and up-to-date."
            return 1
        fi
        say "Updating meshc and meshpkg from v${_current} to v${_target_version}..."
    fi
    return 0
}

# --- Checksum verification ---

extract_expected_checksum() {
    local _checksum_file="$1"
    local _archive="$2"
    local _hash

    _hash="$(awk -v archive="$_archive" '
        { sub(/\r$/, "") }
        NF == 2 && ($2 == archive || $2 == "./" archive) { print $1; exit }
    ' "$_checksum_file")"
    if [ -z "$_hash" ]; then
        return 1
    fi
    if [ "${#_hash}" -ne 64 ]; then
        return 2
    fi
    if ! printf '%s' "$_hash" | grep -Eq '^[0-9A-Fa-f]{64}$'; then
        return 2
    fi

    printf '%s\n' "$_hash" | tr 'A-F' 'a-f'
}

verify_checksum() {
    local _file="$1"
    local _expected="$2"
    local _actual

    if command -v sha256sum > /dev/null 2>&1; then
        _actual="$(sha256sum "$_file" | cut -d' ' -f1)"
    elif command -v shasum > /dev/null 2>&1; then
        _actual="$(shasum -a 256 "$_file" | cut -d' ' -f1)"
    else
        if proof_mode_enabled; then
            say_red "error: No SHA-256 tool found in staged-proof mode."
            return 1
        fi
        say "warning: No SHA-256 tool found, skipping checksum verification."
        return 0
    fi

    if [ "$_actual" != "$_expected" ]; then
        say_red "error: Checksum verification failed."
        say_red "  archive:  $_file"
        say_red "  expected: $_expected"
        say_red "  actual:   $_actual"
        return 1
    fi
    say_green "Verified SHA-256: $(basename "$_file")"
}

# --- PATH configuration ---

# Prints the shell startup files that load Mesh's PATH, one per line.
path_profiles() {
    for _profile in "$HOME/.bashrc" "$HOME/.bash_profile"; do
        if [ -f "$_profile" ]; then
            printf '%s\n' "$_profile"
            break
        fi
    done

    # zsh reads .zshenv for every shell, including the non-interactive shells
    # that editors and coding agents start, and before any .zshrc line runs.
    # A ~/.zshenv that sets ZDOTDIR is still the one new terminals read.
    local _zshenv="$HOME/.zshenv"
    if [ ! -f "$_zshenv" ] && [ -n "${ZDOTDIR:-}" ]; then
        _zshenv="$ZDOTDIR/.zshenv"
    fi
    if [ -f "$_zshenv" ] || [ -f "${ZDOTDIR:-$HOME}/.zshrc" ] || [ "$(basename "${SHELL:-}")" = "zsh" ]; then
        printf '%s\n' "$_zshenv"
    fi

    local _fish_config="$HOME/.config/fish/config.fish"
    if [ -f "$_fish_config" ] || command -v fish > /dev/null 2>&1; then
        printf '%s\n' "$_fish_config"
    fi
}

configure_path() {
    mkdir -p "$(dirname "$ENV_FILE")"

    # Profiles from earlier installers may also source this file, so adding
    # the directory twice must not grow PATH.
    cat > "$ENV_FILE" << 'ENVEOF'
# Mesh compiler
# This file is sourced by shell profiles to add mesh tools to PATH
case ":${PATH}:" in
    *:"$HOME/.mesh/bin":*) ;;
    *) export PATH="$HOME/.mesh/bin:$PATH" ;;
esac
ENVEOF

    path_profiles | while IFS= read -r _profile; do
        if grep -q "$MARKER" "$_profile" 2>/dev/null; then
            continue
        fi
        mkdir -p "$(dirname "$_profile")"
        case "$_profile" in
            *.fish) printf '\n%s\nfish_add_path %s/.mesh/bin\n' "$MARKER" "$HOME" >> "$_profile" ;;
            *) printf '\n%s\nif [ -f "%s" ]; then . "%s"; fi\n' "$MARKER" "$ENV_FILE" "$ENV_FILE" >> "$_profile" ;;
        esac
    done
}

# --- Uninstall ---

# Deletes the marker and the line after it. Writing back through the original
# file keeps symlinked and managed profiles in place.
remove_path_lines() {
    local _profile="$1" _tmp
    if [ -f "$_profile" ] && grep -q "$MARKER" "$_profile" 2>/dev/null; then
        _tmp="$(mktemp)"
        sed "/$MARKER/,+1d" "$_profile" > "$_tmp"
        cat "$_tmp" > "$_profile"
        rm -f "$_tmp"
    fi
}

uninstall() {
    say "Uninstalling meshc and meshpkg..."

    if [ -d "$HOME/.mesh" ]; then
        rm -rf "$HOME/.mesh"
    fi

    # Earlier installers wrote the zsh line to .zshrc.
    for _profile in "$HOME/.bashrc" "$HOME/.bash_profile" "$HOME/.zshrc" "$HOME/.zshenv" \
        "${ZDOTDIR:-$HOME}/.zshrc" "${ZDOTDIR:-$HOME}/.zshenv" "$HOME/.config/fish/config.fish"; do
        remove_path_lines "$_profile"
    done

    say_green "meshc and meshpkg have been uninstalled."
}

# --- Install binary helper ---

install_binary() (
    local _bin_name="$1"
    local _bin_version="$2"
    local _platform _archive _url _tmpdir _checksum_file _checksum_url _expected_hash _extract_status

    _platform="$3"

    say "Downloading ${_bin_name} v${_bin_version} (${_platform})..."

    _archive="${_bin_name}-v${_bin_version}-${_platform}.tar.gz"
    _url="${RELEASE_BASE_URL}/v${_bin_version}/${_archive}"
    _tmpdir="$(mktemp -d)"
    trap 'rm -rf "$_tmpdir"' EXIT

    if ! download "$_url" "$_tmpdir/$_archive"; then
        say_red "error: Failed to download ${_bin_name} v${_bin_version}."
        say_red "  URL: $_url"
        say_red "  timeout: ${DOWNLOAD_TIMEOUT_SEC}s"
        return 1
    fi

    _checksum_file="$_tmpdir/SHA256SUMS"
    _checksum_url="${RELEASE_BASE_URL}/v${_bin_version}/SHA256SUMS"
    if download "$_checksum_url" "$_checksum_file" 2>/dev/null; then
        if _expected_hash="$(extract_expected_checksum "$_checksum_file" "$_archive")"; then
            verify_checksum "$_tmpdir/$_archive" "$_expected_hash"
        else
            _extract_status=$?
            if proof_mode_enabled; then
                if [ "$_extract_status" -eq 1 ]; then
                    say_red "error: SHA256SUMS did not contain ${_archive}."
                else
                    say_red "error: SHA256SUMS contained a malformed checksum for ${_archive}."
                fi
                say_red "  checksum file: $_checksum_file"
                say_red "  checksum URL:  $_checksum_url"
                return 1
            fi

            if [ "$_extract_status" -eq 1 ]; then
                say "warning: Archive not found in SHA256SUMS, skipping verification."
            else
                say "warning: Malformed SHA256SUMS entry for ${_archive}, skipping verification."
            fi
        fi
    else
        if proof_mode_enabled; then
            say_red "error: Could not download SHA256SUMS in staged-proof mode."
            say_red "  URL: $_checksum_url"
            say_red "  timeout: ${DOWNLOAD_TIMEOUT_SEC}s"
            return 1
        fi
        say "warning: Could not download SHA256SUMS, skipping checksum verification."
    fi

    if ! tar xzf "$_tmpdir/$_archive" -C "$_tmpdir"; then
        say_red "error: Failed to extract ${_archive}."
        say_red "  archive: $_tmpdir/$_archive"
        return 1
    fi

    if [ ! -f "$_tmpdir/${_bin_name}" ]; then
        say_red "error: ${_bin_name} was not found after extracting ${_archive}."
        say_red "  archive: $_tmpdir/$_archive"
        return 1
    fi

    # meshc links programs against the runtime libraries shipped beside it.
    # Check the whole archive before replacing anything.
    if [ "$_bin_name" = "meshc" ]; then
        for _lib in libmesh_rt.a libmesh_test_rt.a; do
            if [ ! -f "$_tmpdir/$_lib" ]; then
                say_red "error: $_lib was not found after extracting ${_archive}."
                say_red "  archive: $_tmpdir/$_archive"
                return 1
            fi
        done
    fi

    say "Installing ${_bin_name}..."
    # Tell the guided installer that files are about to change.
    if [ -n "${ui_tmp:-}" ]; then
        : > "$ui_tmp/changed"
    fi
    mkdir -p "$INSTALL_DIR"
    mv "$_tmpdir/${_bin_name}" "$INSTALL_DIR/${_bin_name}"
    chmod +x "$INSTALL_DIR/${_bin_name}"

    if [ "$_bin_name" = "meshc" ]; then
        say "Installing Mesh runtime libraries..."
        mkdir -p "$LIB_DIR"
        for _lib in libmesh_rt.a libmesh_test_rt.a; do
            mv "$_tmpdir/$_lib" "$LIB_DIR/$_lib"
        done
    fi

    case "$(uname -s)" in
        Darwin)
            xattr -d com.apple.quarantine "$INSTALL_DIR/${_bin_name}" 2>/dev/null || true
            ;;
    esac
)

# Refreshes Mesh skills installed earlier. Sets skills_supported=0 for
# published compilers that predate the skills command.
refresh_skills() {
    local _output _status
    skills_supported=1
    if _output="$("$INSTALL_DIR/meshc" skills refresh </dev/null 2>&1)"; then
        if [ -n "$_output" ]; then
            say "$_output"
        fi
    else
        _status=$?
        # Published compilers predating skills report this specific Clap error.
        if [ "$_status" -eq 2 ] && printf '%s\n' "$_output" | grep -Fxq "error: unrecognized subcommand 'skills'"; then
            skills_supported=0
            return 0
        fi
        say_red "$_output"
        return "$_status"
    fi
}

configure_skills() {
    say "Refreshing existing Mesh skills..."
    refresh_skills
    if [ "$skills_supported" = 0 ]; then
        return 0
    fi

    if [ "$request_mode" = agent ]; then
        say "Optional: run 'meshc skills setup --yes --target <agent>' separately."
    else
        say "Optional: run 'meshc skills setup' to set up the Mesh skill for your coding tools."
    fi
}

# --- Install ---

install() {
    local _version="$1"
    local _platform="$2"

    if check_update_needed "$_version"; then
        install_binary "meshc" "$_version" "$_platform"
        install_binary "meshpkg" "$_version" "$_platform"

        mkdir -p "$(dirname "$VERSION_FILE")"
        printf '%s\n' "$_version" > "$VERSION_FILE"

        say_green "Installed meshc and meshpkg v${_version} to ~/.mesh/bin/"
    fi

    if [ "$request_path" = modify ]; then
        say "Configuring shell PATH..."
        configure_path
    else
        say "Skipping shell PATH changes."
    fi
    configure_skills
    say "Current shell: export PATH=\"\$HOME/.mesh/bin:\$PATH\""
    say "Next: run 'meshc --version' and 'meshpkg --version' to verify."
}

# --- Guided installer ---
# A foreground terminal gets arrow-key prompts. Agent and unattended runs never
# reach this code and keep the plain, line-oriented output above.

ui_setup() {
    ESC="$(printf '\033')"
    NL='
'
    ui_frame=''
    ui_rows=0
    ui_prev=0
    ui_prompt=''
    ui_step=''
    ui_spin_pid=''
    ui_latest=''
    ui_state=none
    ui_done=0
    ui_tty="$(stty -g </dev/tty)"
    ui_tmp="$(mktemp -d)"
    ui_log="$ui_tmp/log"

    case "${LC_ALL:-${LC_CTYPE:-${LANG:-}}}" in
        *[Uu][Tt][Ff]-8* | *[Uu][Tt][Ff]8*)
            S_BAR="$(printf '\342\224\202')"
            S_START="$(printf '\342\224\214')"
            S_END="$(printf '\342\224\224')"
            S_ACTIVE="$(printf '\342\227\206')"
            S_DONE="$(printf '\342\227\207')"
            S_CANCEL="$(printf '\342\226\240')"
            S_WARN="$(printf '\342\226\262')"
            S_ON="$(printf '\342\227\217')"
            S_OFF="$(printf '\342\227\213')"
            S_SPIN="$(printf '\342\227\222 \342\227\220 \342\227\223 \342\227\221')"
            ;;
        *)
            S_BAR='|'
            S_START='+'
            S_END='+'
            S_ACTIVE='*'
            S_DONE='o'
            S_CANCEL='x'
            S_WARN='!'
            S_ON='>'
            S_OFF=' '
            S_SPIN="| / - \\"
            ;;
    esac

    C_RESET=''
    C_GRAY=''
    C_GREEN=''
    C_RED=''
    C_YELLOW=''
    C_STRIKE=''
    C_ACCENT=''
    C_BADGE=''
    if _use_color; then
        C_RESET="${ESC}[0m"
        C_GRAY="${ESC}[90m"
        C_GREEN="${ESC}[32m"
        C_RED="${ESC}[31m"
        C_YELLOW="${ESC}[33m"
        C_STRIKE="${ESC}[9m"
        # Mesh vermilion (#ff5a1f), with ink text on the badge.
        case "${COLORTERM:-}" in
            truecolor | 24bit)
                C_ACCENT="${ESC}[38;2;255;90;31m"
                C_BADGE="${ESC}[1;38;2;24;24;24;48;2;255;90;31m"
                ;;
            *)
                case "${TERM:-}" in
                    *256color*)
                        C_ACCENT="${ESC}[38;5;202m"
                        C_BADGE="${ESC}[1;38;5;234;48;5;202m"
                        ;;
                    *)
                        C_ACCENT="${ESC}[31m"
                        C_BADGE="${ESC}[1;30;41m"
                        ;;
                esac
                ;;
        esac
    fi

    # Keep the terminal's stdout and stderr. bash runs traps with the
    # redirections of a failing ui_task still in place.
    exec 3>&1 4>&2
    trap 'ui_exit' EXIT
    trap 'ui_interrupt' INT TERM HUP
    ui_keys
}

# Reads single keys without echo and hides the cursor. Ctrl-C arrives as a key
# here, so a prompt can cancel itself; ui_spin turns signals back on.
ui_keys() {
    stty -icanon -echo -isig min 1 time 0 </dev/tty
    printf '%s[?25l' "$ESC"
}

# Restores line input with echo and shows the cursor.
ui_lines() {
    stty "$ui_tty" </dev/tty
    printf '%s[?25h' "$ESC"
}

ui_exit() {
    local _status=$?
    # Finish cleaning up even if the terminal has already gone away.
    set +e
    exec 1>&3 2>&4
    trap - EXIT INT TERM HUP
    if [ -n "$ui_spin_pid" ]; then
        ui_spin_stop
        if [ "$_status" -ne 0 ]; then
            printf '%s%s  %s%s\n' "$C_RED" "$S_CANCEL" "$ui_step" "$C_RESET"
            while IFS= read -r _line; do
                printf '%s%s%s  %s\n' "$C_GRAY" "$S_BAR" "$C_RESET" "$_line"
            done < "$ui_log"
        fi
    fi
    stty "$ui_tty" </dev/tty 2>/dev/null || :
    printf '%s[?25h' "$ESC"
    if [ "$_status" -ne 0 ] && [ "$ui_done" = 0 ]; then
        ui_bar
        case "$(ui_outcome)" in
            installed) printf '%s%s  Skill setup failed. Mesh v%s is installed.%s\n\n' "$C_RED" "$S_END" "$request_version" "$C_RESET" ;;
            partial) printf '%s%s  %s did not finish. Run the installer again.%s\n\n' "$C_RED" "$S_END" "$ui_noun" "$C_RESET" ;;
            *) printf '%s%s  %s failed. No changes made.%s\n\n' "$C_RED" "$S_END" "$ui_noun" "$C_RESET" ;;
        esac
    fi
    rm -rf "$ui_tmp"
    exit "$_status"
}

ui_interrupt() {
    set +e
    exec 1>&3 2>&4
    trap - INT TERM HUP
    if [ -n "$ui_spin_pid" ]; then
        ui_spin_stop
    elif [ -n "$ui_prompt" ]; then
        if [ "$ui_prev" -gt 0 ]; then
            printf '\r%s[%sA' "$ESC" "$ui_prev"
        fi
        printf '\r%s[J' "$ESC"
        ui_bar
        printf '%s%s%s  %s\n' "$C_RED" "$S_CANCEL" "$C_RESET" "$ui_prompt"
    else
        printf '\n'
    fi
    ui_cancelled
    exit 130
}

# Prints none, partial, or installed. A signal can arrive after a step has
# changed files but before the step returns, so the step's own mark counts too.
ui_outcome() {
    if [ "$ui_state" = none ] && [ -f "$ui_tmp/changed" ]; then
        printf partial
    else
        printf '%s' "$ui_state"
    fi
}

ui_cancelled() {
    ui_done=1
    ui_bar
    case "$(ui_outcome)" in
        installed) printf '%s%s%s  Skill setup stopped. Mesh v%s is installed.\n\n' "$C_GRAY" "$S_END" "$C_RESET" "$request_version" ;;
        partial) printf '%s%s%s  %s stopped. Run the installer again to finish.\n\n' "$C_GRAY" "$S_END" "$C_RESET" "$ui_noun" ;;
        *) printf '%s%s%s  %s cancelled. No changes made.\n\n' "$C_GRAY" "$S_END" "$C_RESET" "$ui_noun" ;;
    esac
}

ui_bar() {
    printf '%s%s%s\n' "$C_GRAY" "$S_BAR" "$C_RESET"
}

ui_ok() {
    if [ -n "${2:-}" ]; then
        printf '%s%s%s  %s  %s%s%s\n' "$C_GREEN" "$S_DONE" "$C_RESET" "$1" "$C_GRAY" "$2" "$C_RESET"
    else
        printf '%s%s%s  %s\n' "$C_GREEN" "$S_DONE" "$C_RESET" "$1"
    fi
}

ui_tilde() {
    case "$1" in
        "$HOME"/*) printf '~%s' "${1#"$HOME"}" ;;
        *) printf '%s' "$1" ;;
    esac
}

ui_profiles() {
    local _list
    _list="$(path_profiles | while IFS= read -r _profile; do printf '%s, ' "$(ui_tilde "$_profile")"; done)"
    printf '%s' "${_list%, }"
}

# Adds a line to the next frame. ui_flush draws the frame over the previous one.
ui_add() {
    ui_frame="$ui_frame$1$NL"
    ui_rows=$((ui_rows + 1))
}

ui_flush() {
    if [ "$ui_prev" -gt 0 ]; then
        printf '\r%s[%sA%s[J' "$ESC" "$ui_prev" "$ESC"
    fi
    printf '%s' "$ui_frame"
    ui_prev=$ui_rows
    ui_frame=''
    ui_rows=0
}

ui_byte() {
    dd bs=1 count=1 2>/dev/null </dev/tty | od -An -tx1 | tr -d ' \n'
}

ui_read_key() {
    local _byte
    _byte="$(ui_byte)"
    case "$_byte" in
        0a | 0d) ui_key=enter ;;
        1b)
            # A lone Escape cancels; arrow keys arrive as ESC [ A or ESC O A.
            stty min 0 time 1 </dev/tty
            _byte="$(ui_byte)"
            case "$_byte" in
                5b | 4f) _byte="$(ui_byte)" ;;
                '') _byte=escape ;;
            esac
            stty min 1 time 0 </dev/tty
            case "$_byte" in
                41) ui_key=up ;;
                42) ui_key=down ;;
                escape) ui_key=cancel ;;
                *) ui_key=other ;;
            esac
            ;;
        6b) ui_key=up ;;
        6a) ui_key=down ;;
        03) ui_key=interrupt ;;
        '' | 04) ui_key=cancel ;;
        *) ui_key=other ;;
    esac
}

ui_draw_select() {
    local _state="$1" _index=0 _label _hint _bar _symbol
    shift
    case "$_state" in
        active)
            _symbol="$C_ACCENT$S_ACTIVE$C_RESET"
            _bar="$C_ACCENT$S_BAR$C_RESET"
            ;;
        submit)
            _symbol="$C_GREEN$S_DONE$C_RESET"
            _bar="$C_GRAY$S_BAR$C_RESET"
            ;;
        *)
            _symbol="$C_RED$S_CANCEL$C_RESET"
            _bar="$C_GRAY$S_BAR$C_RESET"
            ;;
    esac
    ui_add "$C_GRAY$S_BAR$C_RESET"
    ui_add "$_symbol  $ui_prompt"
    for _option in "$@"; do
        _index=$((_index + 1))
        _label="${_option%%'|'*}"
        _hint=''
        case "$_option" in
            *'|'*) _hint="${_option#*'|'}" ;;
        esac
        if [ "$_state" = active ]; then
            if [ "$_index" = "$ui_choice" ]; then
                if [ -n "$_hint" ]; then
                    _hint=" $C_GRAY($_hint)$C_RESET"
                fi
                ui_add "$_bar  $C_ACCENT$S_ON$C_RESET $_label$_hint"
            else
                ui_add "$_bar  $C_GRAY$S_OFF $_label$C_RESET"
            fi
        elif [ "$_index" = "$ui_choice" ]; then
            if [ "$_state" = submit ]; then
                ui_add "$_bar  $C_GRAY$_label$C_RESET"
            else
                ui_add "$_bar  $C_GRAY$C_STRIKE$_label$C_RESET"
            fi
        fi
    done
    if [ "$_state" = active ]; then
        ui_add "$C_ACCENT$S_END$C_RESET"
    fi
    ui_flush
}

# ui_select TITLE DEFAULT OPTION...  Each OPTION is "label" or "label|hint".
# Sets ui_choice to the position of the chosen option.
ui_select() {
    ui_prompt="$1"
    ui_choice="$2"
    shift 2
    while :; do
        ui_draw_select active "$@"
        ui_read_key
        case "$ui_key" in
            up)
                if [ "$ui_choice" -gt 1 ]; then ui_choice=$((ui_choice - 1)); else ui_choice=$#; fi
                ;;
            down)
                if [ "$ui_choice" -lt $# ]; then ui_choice=$((ui_choice + 1)); else ui_choice=1; fi
                ;;
            enter)
                break
                ;;
            cancel | interrupt)
                ui_draw_select cancel "$@"
                ui_prompt=''
                ui_cancelled
                if [ "$ui_key" = interrupt ]; then
                    exit 130
                fi
                exit 0
                ;;
        esac
    done
    ui_draw_select submit "$@"
    ui_prompt=''
    ui_prev=0
}

ui_draw_text() {
    local _state="$1" _hint="${2:-}"
    ui_add "$C_GRAY$S_BAR$C_RESET"
    case "$_state" in
        active)
            ui_add "$C_ACCENT$S_ACTIVE$C_RESET  $ui_prompt"
            ui_add "$C_ACCENT$S_BAR$C_RESET  "
            ui_add "$C_ACCENT$S_END$C_RESET  $C_GRAY$_hint$C_RESET"
            ;;
        error)
            ui_add "$C_YELLOW$S_WARN$C_RESET  $ui_prompt"
            ui_add "$C_YELLOW$S_BAR$C_RESET  "
            ui_add "$C_YELLOW$S_END  $_hint$C_RESET"
            ;;
        submit)
            ui_add "$C_GREEN$S_DONE$C_RESET  $ui_prompt"
            ui_add "$C_GRAY$S_BAR$C_RESET  $C_GRAY$_hint$C_RESET"
            ;;
        *)
            ui_add "$C_RED$S_CANCEL$C_RESET  $ui_prompt"
            ;;
    esac
    ui_flush
}

# ui_text TITLE HINT CHECK  Reads a line into ui_answer. CHECK sets ui_error to
# reject the answer, or ui_shown to the text that replaces it once accepted.
ui_text() {
    local _hint="$2" _check="$3"
    ui_prompt="$1"
    ui_error=''
    while :; do
        ui_lines
        if [ -n "$ui_error" ]; then
            ui_draw_text error "$ui_error"
        else
            ui_draw_text active "$_hint"
        fi
        # Type on the input line, between the title and the hint.
        printf '%s[2A\r%s[3C' "$ESC" "$ESC"
        ui_prev=2
        if ! IFS= read -r ui_answer </dev/tty; then
            ui_keys
            ui_draw_text cancel
            ui_prompt=''
            ui_cancelled
            exit 0
        fi
        ui_keys
        ui_prev=3
        ui_error=''
        ui_shown="$ui_answer"
        "$_check"
        if [ -z "$ui_error" ]; then
            break
        fi
    done
    ui_draw_text submit "$ui_shown"
    ui_prompt=''
    ui_prev=0
}

ui_spin() {
    ui_step="$1"
    stty isig </dev/tty 2>/dev/null || :
    : > "$ui_tmp/spin"
    (
        trap - EXIT
        # shellcheck disable=SC2086 # split the frames on spaces
        set -- $S_SPIN
        while [ -f "$ui_tmp/spin" ] && kill -0 "$$" 2>/dev/null; do
            for _frame in "$@"; do
                if [ ! -f "$ui_tmp/spin" ]; then
                    break
                fi
                printf '\r%s[K%s%s%s  %s' "$ESC" "$C_ACCENT" "$_frame" "$C_RESET" "$ui_step"
                sleep 0.08 2>/dev/null || sleep 1
            done
        done
    ) &
    ui_spin_pid=$!
}

ui_spin_stop() {
    if [ -n "$ui_spin_pid" ]; then
        rm -f "$ui_tmp/spin"
        wait "$ui_spin_pid" 2>/dev/null || :
        ui_spin_pid=''
        printf '\r%s[K' "$ESC"
        stty -isig </dev/tty 2>/dev/null || :
    fi
}

# Runs a command behind a spinner and keeps its output in $ui_log. A failure
# exits through ui_exit, which names the step and shows that output.
ui_task() {
    ui_spin "$1"
    shift
    "$@" > "$ui_log" 2>&1
    ui_spin_stop
    ui_step=''
}

ui_warnings() {
    while IFS= read -r _line; do
        case "$_line" in
            warning:*) printf '%s%s  %s%s\n' "$C_YELLOW" "$S_WARN" "${_line#warning: }" "$C_RESET" ;;
        esac
    done < "$ui_log"
}

ui_details() {
    while IFS= read -r _line; do
        if [ -n "$_line" ]; then
            printf '%s%s  %s%s\n' "$C_GRAY" "$S_BAR" "$_line" "$C_RESET"
        fi
    done < "$ui_log"
}

ui_row() {
    printf '%s%s%s  %s%-12s%s%s\n' "$C_GRAY" "$S_BAR" "$C_RESET" "$C_GRAY" "$1" "$C_RESET" "$2"
}

ui_command() {
    printf '%s%s%s  %-38s%s%s%s\n' "$C_GRAY" "$S_BAR" "$C_RESET" "$1" "$C_GRAY" "$2" "$C_RESET"
}

ui_find_latest() {
    ui_bar
    ui_spin "Finding the latest Mesh release"
    ui_latest="$(get_latest_version 2> "$ui_log")"
    ui_spin_stop
    ui_step=''
    printf '%s[1A\r%s[J' "$ESC" "$ESC"
}

ui_check_version() {
    local _version="$ui_answer"
    case "$_version" in
        '')
            ui_shown="v$request_version"
            return 0
            ;;
        latest) return 0 ;;
        v[0-9]*) _version="${_version#v}" ;;
    esac
    if valid_version "$_version"; then
        ui_shown="v$_version"
    else
        ui_error="Enter a release version like 0.1.12, or latest"
    fi
}

ui_plan() {
    local _installed='' _notes='' _path _skills
    if [ -f "$VERSION_FILE" ]; then
        _installed="$(cat "$VERSION_FILE")"
    fi
    if [ "$request_version" = "$ui_latest" ]; then
        _notes="latest"
    fi
    if [ "$_installed" = "$request_version" ]; then
        _notes="${_notes:+$_notes, }already installed"
    elif [ -n "$_installed" ]; then
        _notes="${_notes:+$_notes, }replaces v$_installed"
    fi
    if [ -n "$_notes" ]; then
        _notes="  $C_GRAY$_notes$C_RESET"
    fi

    if [ "$request_path" = skip ]; then
        _path="Leave unchanged"
    elif [ -n "$(ui_profiles)" ]; then
        _path="Add to $(ui_profiles)"
    else
        _path="Write ~/.mesh/env"
    fi
    if [ "$request_skills" = setup ]; then
        _skills="Refresh, then run meshc skills setup"
    else
        _skills="Refresh existing Mesh skills"
    fi

    ui_bar
    printf '%s%s%s  %s\n' "$C_GRAY" "$S_DONE" "$C_RESET" "Install plan"
    ui_row "Version" "v$request_version$_notes"
    ui_row "Platform" "$request_platform"
    ui_row "Location" "$(ui_tilde "$INSTALL_DIR"), $(ui_tilde "$LIB_DIR")"
    ui_row "Shell PATH" "$_path"
    ui_row "Skills" "$_skills"
}

ui_customize() {
    ui_text "Version" "Enter keeps v$request_version. Type latest or a release like 0.1.12." ui_check_version
    case "$ui_answer" in
        '') ;;
        latest)
            if [ -z "$ui_latest" ]; then
                ui_find_latest
            fi
            request_version="$ui_latest"
            ;;
        v[0-9]*) request_version="${ui_answer#v}" ;;
        *) request_version="$ui_answer" ;;
    esac

    if [ "$path_locked" = 0 ]; then
        local _profiles
        _profiles="$(ui_profiles)"
        if [ "$request_path" = modify ]; then ui_choice=1; else ui_choice=2; fi
        ui_select "Add Mesh to your shell PATH?" "$ui_choice" \
            "Yes|${_profiles:+adds it in }${_profiles:-writes ~/.mesh/env}" "No|you will add ~/.mesh/bin yourself"
        if [ "$ui_choice" = 1 ]; then request_path=modify; else request_path=skip; fi
    fi

    if [ "$request_skills" = setup ]; then ui_choice=2; else ui_choice=1; fi
    ui_select "Set up the Mesh skill for your coding agents?" "$ui_choice" \
        "Not now|refresh skills you already have" "Yes|run meshc skills setup after installing"
    if [ "$ui_choice" = 2 ]; then request_skills=setup; else request_skills=refresh; fi
}

guided_uninstall() {
    ui_noun=Uninstall
    ui_select "Remove Mesh from this computer?" 2 \
        "Remove|deletes ~/.mesh and its shell PATH lines" "Keep Mesh"
    if [ "$ui_choice" != 1 ]; then
        ui_cancelled
        exit 0
    fi
    ui_state=partial
    ui_bar
    ui_task "Removing Mesh" uninstall
    ui_ok "Removed ~/.mesh and its shell PATH lines"
    ui_bar
    printf '%s%s%s  Mesh has been uninstalled.\n\n' "$C_GRAY" "$S_END" "$C_RESET"
    ui_done=1
}

guided_install() {
    local _installed='' _bin _verified
    ui_bar
    if [ -f "$VERSION_FILE" ]; then
        _installed="$(cat "$VERSION_FILE")"
    fi
    if [ "$_installed" = "$request_version" ]; then
        ui_ok "Mesh v$request_version is already installed"
    else
        for _bin in meshc meshpkg; do
            ui_task "Downloading $_bin v$request_version" install_binary "$_bin" "$request_version" "$request_platform"
            _verified=''
            if grep -q '^Verified SHA-256:' "$ui_log"; then
                _verified='SHA-256 verified'
            fi
            ui_ok "Installed $_bin v$request_version" "$_verified"
            ui_warnings
        done
        mkdir -p "$(dirname "$VERSION_FILE")"
        printf '%s\n' "$request_version" > "$VERSION_FILE"
    fi

    if [ "$request_path" = modify ]; then
        ui_state=partial
        ui_task "Adding Mesh to your shell PATH" configure_path
        ui_ok "Added ~/.mesh/bin to PATH" "$(ui_profiles)"
    fi

    ui_task "Refreshing Mesh skills" refresh_skills
    if [ "$skills_supported" = 1 ]; then
        ui_ok "Refreshed Mesh skills"
        ui_details
    else
        ui_ok "Skipped Mesh skills" "this compiler has no skills command"
    fi

    ui_state=installed
    if [ "$request_skills" = setup ] && [ "$skills_supported" = 1 ]; then
        ui_bar
        printf '%s%s%s  Mesh skill setup\n' "$C_ACCENT" "$S_ACTIVE" "$C_RESET"
        ui_lines
        "$INSTALL_DIR/meshc" skills setup </dev/tty
        ui_keys
    fi

    ui_bar
    printf '%s%s%s  Next steps\n' "$C_GRAY" "$S_DONE" "$C_RESET"
    # shellcheck disable=SC2016 # print the command, not its expansion
    case ":$PATH:" in
        *:"$INSTALL_DIR":*) ;;
        *)
            if [ "$request_path" = modify ]; then
                ui_command 'export PATH="$HOME/.mesh/bin:$PATH"' "needed in this terminal only"
            else
                ui_command 'export PATH="$HOME/.mesh/bin:$PATH"' "add this to your shell profile"
            fi
            ;;
    esac
    ui_command "meshc --version" "check the install"
    if [ "$request_skills" != setup ] && [ "$skills_supported" = 1 ]; then
        ui_command "meshc skills setup" "add the Mesh skill to coding agents"
    fi
    ui_bar
    printf '%s%s%s  Mesh v%s is ready.\n\n' "$C_GRAY" "$S_END" "$C_RESET" "$request_version"
    ui_done=1
}

guided() {
    ui_noun=Installation
    ui_setup
    printf '\n%s%s%s  %s Mesh %s  Toolchain installer\n' "$C_GRAY" "$S_START" "$C_RESET" "$C_BADGE" "$C_RESET"
    if [ "$request_action" = uninstall ]; then
        guided_uninstall
        return
    fi

    request_platform="$(detect_platform)"
    detect_downloader
    if [ -z "$request_version" ] || [ "$request_version" = latest ]; then
        ui_find_latest
        request_version="$ui_latest"
    fi
    if ! valid_version "$request_version"; then
        say_red "error: Invalid release version: $request_version"
        return 1
    fi

    while :; do
        ui_plan
        ui_select "Install Mesh v$request_version?" 1 "Install" "Customize|version, PATH, skills" "Cancel"
        case "$ui_choice" in
            1) break ;;
            2) ui_customize ;;
            *)
                ui_cancelled
                exit 0
                ;;
        esac
    done
    guided_install
}

# --- Install request ---

has_terminal() {
    [ -t 1 ] && [ "${TERM:-}" != dumb ] && [ -z "${CI:-}" ] && ( stty -g </dev/tty ) >/dev/null 2>&1 || return 1
    case "$(ps -o stat= -p $$ 2>/dev/null)" in
        *+*) return 0 ;;
        *) return 1 ;;
    esac
}

valid_version() {
    case "$1" in
        '' | [!a-zA-Z0-9]* | *[!a-zA-Z0-9.+_-]*) return 1 ;;
    esac
}

usage() {
    say "Mesh installer"
    say ""
    say "Usage: install.sh [OPTIONS]"
    say ""
    say "Options:"
    say "  --version VERSION  Install a specific version (default: latest)"
    say "  --uninstall        Remove meshc and meshpkg and clean up PATH changes"
    say "  --yes, -y          Accept defaults and skip interactive prompts"
    say "  --agent            Same defaults as --yes; plain output, no prompts"
    say "  --no-modify-path   Install without changing shell PATH configuration"
    say "  --help             Show this help message"
    say ""
    say "In a foreground terminal, choose options with the arrow keys and Enter."
    say "Otherwise, the installer uses defaults."
    say ""
    cat <<'COMMANDSEOF'
Guided: sh -c 'script=$(curl -fsSL https://meshlang.dev/install.sh) && test -n "$script" && sh -c "$script" mesh-install "$@"' --
Agent: sh -c 'script=$(curl -fsSL https://meshlang.dev/install.sh) && test -n "$script" && sh -c "$script" mesh-install --agent "$@"' --
COMMANDSEOF
}

main() {
    request_action=install
    request_version=""
    request_mode=auto
    request_path=modify
    request_skills=refresh
    path_locked=0

    while [ $# -gt 0 ]; do
        case "$1" in
            --version)
                if [ $# -lt 2 ]; then
                    say_red "error: --version requires a value"
                    return 1
                fi
                if [ -n "$2" ] && ! valid_version "$2"; then
                    say_red "error: --version requires a valid release version"
                    return 1
                fi
                request_version="$2"
                shift 2
                ;;
            --uninstall)
                request_action=uninstall
                shift
                ;;
            --yes | -y)
                if [ "$request_mode" != agent ]; then request_mode=unattended; fi
                shift
                ;;
            --agent)
                request_mode=agent
                shift
                ;;
            --no-modify-path)
                request_path=skip
                path_locked=1
                shift
                ;;
            --help | -h)
                usage
                return 0
                ;;
            *)
                say_red "error: Unknown option: $1"
                usage
                return 1
                ;;
        esac
    done

    if [ "$request_mode" = agent ]; then
        export NO_COLOR=1
        trap '_status=$?; trap - EXIT; if [ "$_status" -eq 0 ]; then say "result: success"; else say_red "result: failed"; exit 1; fi' EXIT
    elif [ "$request_mode" = auto ]; then
        if has_terminal; then request_mode=interactive; else request_mode=unattended; fi
    fi

    if [ "$request_action" = uninstall ] && [ "$request_path" = skip ]; then
        say_red "error: --no-modify-path applies only to installation"
        return 1
    fi
    case "$request_version" in
        v[0-9]*) request_version="${request_version#v}" ;;
    esac
    if [ "$request_mode" = interactive ]; then
        guided
        return
    fi

    if [ "$request_action" = uninstall ]; then
        uninstall
        return
    fi

    request_platform="$(detect_platform)"
    say "Platform: $request_platform"
    detect_downloader
    if [ -z "$request_version" ] || [ "$request_version" = latest ]; then
        say "Fetching latest version..."
        request_version="$(get_latest_version)"
    fi
    if ! valid_version "$request_version"; then
        say_red "error: Invalid release version: $request_version"
        return 1
    fi
    say "Version: v$request_version"
    install "$request_version" "$request_platform"
}

main "$@"
