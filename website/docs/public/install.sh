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

say_accent() {
    if _use_color; then
        printf '\033[1;33m%s\033[0m\n' "$1"
    else
        printf '%s\n' "$1"
    fi
}

show_stage() {
    if [ "$request_mode" = interactive ]; then
        say ""
        say_accent "  [$1]  $2"
        say ""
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

configure_path() {
    mkdir -p "$(dirname "$ENV_FILE")"

    cat > "$ENV_FILE" << 'ENVEOF'
# Mesh compiler
# This file is sourced by shell profiles to add mesh tools to PATH
export PATH="$HOME/.mesh/bin:$PATH"
ENVEOF

    for _profile in "$HOME/.bashrc" "$HOME/.bash_profile"; do
        if [ -f "$_profile" ]; then
            if ! grep -q "$MARKER" "$_profile" 2>/dev/null; then
                printf '\n%s\n. "%s"\n' "$MARKER" "$ENV_FILE" >> "$_profile"
            fi
            break
        fi
    done

    local _zshrc="$HOME/.zshrc"
    if [ -f "$_zshrc" ] || [ "$(basename "${SHELL:-}")" = "zsh" ]; then
        if ! grep -q "$MARKER" "$_zshrc" 2>/dev/null; then
            printf '\n%s\n. "%s"\n' "$MARKER" "$ENV_FILE" >> "$_zshrc"
        fi
    fi

    local _fish_config="$HOME/.config/fish/config.fish"
    if [ -f "$_fish_config" ] || command -v fish > /dev/null 2>&1; then
        mkdir -p "$(dirname "$_fish_config")"
        if ! grep -q "$MARKER" "$_fish_config" 2>/dev/null; then
            printf '\n%s\nfish_add_path %s/.mesh/bin\n' "$MARKER" "$HOME" >> "$_fish_config"
        fi
    fi
}

# --- Uninstall ---

uninstall() {
    say "Uninstalling meshc and meshpkg..."

    if [ -d "$HOME/.mesh" ]; then
        rm -rf "$HOME/.mesh"
    fi

    for _profile in "$HOME/.bashrc" "$HOME/.bash_profile"; do
        if [ -f "$_profile" ]; then
            local _tmp
            _tmp="$(mktemp)"
            sed "/$MARKER/,+1d" "$_profile" > "$_tmp"
            mv "$_tmp" "$_profile"
        fi
    done

    if [ -f "$HOME/.zshrc" ]; then
        local _tmp
        _tmp="$(mktemp)"
        sed "/$MARKER/,+1d" "$HOME/.zshrc" > "$_tmp"
        mv "$_tmp" "$HOME/.zshrc"
    fi

    local _fish_config="$HOME/.config/fish/config.fish"
    if [ -f "$_fish_config" ]; then
        local _tmp
        _tmp="$(mktemp)"
        sed "/$MARKER/,+1d" "$_fish_config" > "$_tmp"
        mv "$_tmp" "$_fish_config"
    fi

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

    say "Installing ${_bin_name}..."
    mkdir -p "$INSTALL_DIR"
    mv "$_tmpdir/${_bin_name}" "$INSTALL_DIR/${_bin_name}"
    chmod +x "$INSTALL_DIR/${_bin_name}"

    # meshc links programs against the runtime libraries shipped beside it.
    if [ "$_bin_name" = "meshc" ]; then
        say "Installing Mesh runtime libraries..."
        for _lib in libmesh_rt.a libmesh_test_rt.a; do
            if [ ! -f "$_tmpdir/$_lib" ]; then
                say_red "error: $_lib was not found after extracting ${_archive}."
                say_red "  archive: $_tmpdir/$_archive"
                return 1
            fi
            mkdir -p "$LIB_DIR"
            mv "$_tmpdir/$_lib" "$LIB_DIR/$_lib"
        done
    fi

    case "$(uname -s)" in
        Darwin)
            xattr -d com.apple.quarantine "$INSTALL_DIR/${_bin_name}" 2>/dev/null || true
            ;;
    esac
)

configure_skills() {
    local _meshc="$INSTALL_DIR/meshc"
    local _output _status

    say "Refreshing existing Mesh skills..."
    if _output="$("$_meshc" skills refresh </dev/null 2>&1)"; then
        if [ -n "$_output" ]; then
            say "$_output"
        fi
    else
        _status=$?
        # Published compilers predating skills report this specific Clap error.
        if [ "$_status" -eq 2 ] && printf '%s\n' "$_output" | grep -Fxq "error: unrecognized subcommand 'skills'"; then
            return 0
        fi
        say_red "$_output"
        return "$_status"
    fi

    if [ "$request_skills" = setup ]; then
        "$_meshc" skills setup </dev/tty
    elif [ "$request_mode" = agent ]; then
        say "Optional: run 'meshc skills setup --yes --target <agent>' separately."
    else
        say "Optional: run 'meshc skills setup' to set up the Mesh skill for your coding tools."
    fi
}

# --- Install ---

install() {
    local _version="$1"
    local _platform="$2"

    show_stage "03/04" "Install toolchain"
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
    show_stage "04/04" "Mesh is ready"
    say "Current shell: export PATH=\"\$HOME/.mesh/bin:\$PATH\""
    say "Next: run 'meshc --version' and 'meshpkg --version' to verify."
}

# --- Install request ---

has_terminal() {
    [ -t 1 ] && [ "${TERM:-}" != dumb ] && [ -z "${CI:-}" ] && ( : </dev/tty ) 2>/dev/null || return 1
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

cancel() {
    say "Installation cancelled. No changes made."
    exit 0
}

ask() {
    printf '%s' "$1"
    IFS= read -r wizard_answer </dev/tty || cancel
}

choose() {
    while :; do
        ask "$1"
        case "$wizard_answer" in
            '') wizard_answer="$2"; return ;;
            1 | 2) return ;;
            0) cancel ;;
            *) say "Choose 1, 2, or 0 to cancel." ;;
        esac
    done
}

wizard() {
    say_accent "  +--------------------------------------+"
    say_accent "  |  M E S H   /   Toolchain installer   |"
    say_accent "  +--------------------------------------+"
    say "  Compiler, package manager, and runtime"
    say ""
    if [ "$request_action" = uninstall ]; then
        say "Remove $HOME/.mesh and its shell PATH integration."
        say "  1) Keep Mesh (default)   2) Uninstall   0) Cancel"
        choose "Select [1]: " 1
        [ "$wizard_answer" = 2 ] || cancel
        return
    fi

    show_stage "01/04" "Configure installation"
    say "  1) Install with requested defaults"
    say "  2) Customize installation"
    say "  0) Cancel"
    choose "Select [1]: " 1
    if [ "$wizard_answer" = 2 ]; then
        while :; do
            ask "Version (latest or a pinned version) [${request_version:-latest}]: "
            case "$wizard_answer" in
                '') break ;;
                latest) request_version=""; break ;;
                0) cancel ;;
                *)
                    if valid_version "$wizard_answer"; then
                        request_version="$wizard_answer"
                        break
                    fi
                    say "Enter a valid release version or latest."
                    ;;
            esac
        done
        if [ "$request_path" = modify ]; then
            say "  1) Add Mesh to shell PATH (default)   2) Skip   0) Cancel"
            choose "PATH [1]: " 1
            if [ "$wizard_answer" = 2 ]; then request_path=skip; fi
        fi
        say "  1) Refresh existing skills only (default)   2) Also open skill setup   0) Cancel"
        choose "Skills [1]: " 1
        if [ "$wizard_answer" = 2 ]; then request_skills=setup; fi
    fi
}

confirm_install() {
    show_stage "02/04" "Review installation"
    say "  Platform     $request_platform"
    say "  Version      v$request_version"
    say "  Destination  $INSTALL_DIR"
    say "  Runtime      $LIB_DIR"
    if [ "$request_path" = modify ]; then
        say "  Shell PATH   Configure"
    else
        say "  Shell PATH   Leave unchanged"
    fi
    if [ "$request_skills" = setup ]; then
        say "  Skills       Refresh and open optional setup"
    else
        say "  Skills       Refresh existing Mesh skills only"
    fi
    say ""
    say "  1) Install   2) Cancel (default)   0) Cancel"
    choose "Confirm [2]: " 2
    [ "$wizard_answer" = 1 ] || cancel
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
    say "The wizard requires a foreground terminal. Otherwise, use defaults."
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
    if [ "$request_mode" = interactive ]; then wizard; fi

    if [ "$request_action" = uninstall ]; then
        uninstall
        return
    fi

    case "$request_version" in
        v[0-9]*) request_version="${request_version#v}" ;;
    esac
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
    if [ "$request_mode" = interactive ]; then confirm_install; fi
    install "$request_version" "$request_platform"
}

main "$@"
