#!/bin/sh
# Reality (rlt) installer for Linux and macOS.
set -eu

DEFAULT_BASE_URL="https://github.com/otavioabreu27/reality"

error() {
    printf 'error: %s\n' "$*" >&2
    exit 1
}

usage() {
    cat <<'EOF'
Reality (rlt) installer

Usage:
  curl -fsSL https://otavioabreu27.github.io/reality/install.sh | sh
  sh install.sh [options]

Options:
  --dir <path>               Install rlt into <path> (default: ~/.local/bin)
  --version <version-or-tag> Install a specific release (for example 0.1.0 or v0.1.0)
  --base-url <url>           Override the release base URL
  -h, --help                 Show this help message

Release source:
  RLT_RELEASE_BASE_URL       Override the release base URL for mirrors or tests
                             (default: https://github.com/otavioabreu27/reality)

Supported targets:
  Linux x86_64, Linux aarch64 (static musl)
  macOS arm64, macOS x86_64
EOF
}

install_dir_arg=""
version_arg=""
base_url_arg=""
parse_args() {
    while [ $# -gt 0 ]; do
        case "$1" in
            -h | --help)
                usage
                exit 0
                ;;
            --dir)
                [ $# -ge 2 ] || error "missing value for --dir"
                install_dir_arg=$2
                [ -n "$install_dir_arg" ] || error "missing value for --dir"
                shift 2
                ;;
            --dir=*)
                install_dir_arg=${1#--dir=}
                [ -n "$install_dir_arg" ] || error "missing value for --dir"
                shift
                ;;
            --version)
                [ $# -ge 2 ] || error "missing value for --version"
                version_arg=$2
                [ -n "$version_arg" ] || error "missing value for --version"
                shift 2
                ;;
            --version=*)
                version_arg=${1#--version=}
                [ -n "$version_arg" ] || error "missing value for --version"
                shift
                ;;
            --base-url)
                [ $# -ge 2 ] || error "missing value for --base-url"
                base_url_arg=$2
                [ -n "$base_url_arg" ] || error "missing value for --base-url"
                shift 2
                ;;
            --base-url=*)
                base_url_arg=${1#--base-url=}
                [ -n "$base_url_arg" ] || error "missing value for --base-url"
                shift
                ;;
            -*)
                error "unknown option '$1' (run with --help for usage)"
                ;;
            *)
                error "unexpected argument '$1' (run with --help for usage)"
                ;;
        esac
    done
}

parse_args "$@"

base_url=${base_url_arg:-${RLT_RELEASE_BASE_URL:-${REALITY_RELEASE_BASE_URL:-$DEFAULT_BASE_URL}}}
while [ "$base_url" != "${base_url%/}" ]; do
    base_url=${base_url%/}
done

if [ -n "$install_dir_arg" ]; then
    install_dir=$install_dir_arg
else
    [ -n "${HOME:-}" ] || error "HOME is not set; pass --dir <path> to choose an install directory"
    install_dir=$HOME/.local/bin
fi

if [ -n "$version_arg" ]; then
    case "$version_arg" in
        v*) tag=$version_arg ;;
        *) tag="v$version_arg" ;;
    esac
    release_url="$base_url/releases/download/$tag"
else
    tag=""
    release_url="$base_url/releases/latest/download"
fi

TARGET=""
PLATFORM_OS=""
detect_platform() {
    PLATFORM_OS=$(uname -s 2>/dev/null) || error "failed to detect the operating system with 'uname -s'"
    machine=$(uname -m 2>/dev/null) || error "failed to detect the architecture with 'uname -m'"

    case "$PLATFORM_OS" in
        Linux)
            case "$machine" in
                x86_64 | amd64) TARGET="x86_64-unknown-linux-musl" ;;
                aarch64 | arm64) TARGET="aarch64-unknown-linux-musl" ;;
                *)
                    error "unsupported architecture '$machine' on Linux. Supported targets: Linux x86_64, Linux aarch64, macOS arm64, macOS x86_64."
                    ;;
            esac
            ;;
        Darwin)
            case "$machine" in
                arm64 | aarch64) TARGET="aarch64-apple-darwin" ;;
                x86_64 | amd64) TARGET="x86_64-apple-darwin" ;;
                *)
                    error "unsupported architecture '$machine' on macOS. Supported targets: Linux x86_64, Linux aarch64, macOS arm64, macOS x86_64."
                    ;;
            esac
            ;;
        *)
            error "unsupported operating system '$PLATFORM_OS'. Supported targets: Linux x86_64, Linux aarch64, macOS arm64, macOS x86_64."
            ;;
    esac
}

download_file() {
    download_url=$1
    download_destination=$2
    if command -v curl >/dev/null 2>&1; then
        curl -fsSL "$download_url" -o "$download_destination"
    elif command -v wget >/dev/null 2>&1; then
        wget -q -O "$download_destination" "$download_url"
    else
        error "curl or wget is required to download release files"
    fi
}

tmp_dir=""
tmp_binary=""
cleanup() {
    if [ -n "${tmp_binary:-}" ]; then
        rm -f "$tmp_binary" 2>/dev/null || true
    fi
    if [ -n "${tmp_dir:-}" ]; then
        rm -rf "$tmp_dir" 2>/dev/null || true
    fi
}
trap cleanup 0
trap 'exit 129' HUP
trap 'exit 130' INT
trap 'exit 143' TERM

detect_platform
archive="reality-$TARGET.tar.xz"
archive_url="$release_url/$archive"

tmp_dir=$(mktemp -d "${TMPDIR:-/tmp}/rlt-install.XXXXXX") || error "failed to create a temporary directory"
archive_path="$tmp_dir/$archive"

if ! download_file "$archive_url" "$archive_path"; then
    if [ -n "$tag" ]; then
        error "failed to download release asset '$archive' for version '$tag' from $archive_url"
    fi
    error "failed to download release asset '$archive' from $archive_url"
fi

checksum_url="$archive_url.sha256"
checksum_path="$tmp_dir/$archive.sha256"
expected=""
if download_file "$checksum_url" "$checksum_path" 2>/dev/null; then
    expected=$(awk 'NF >= 1 { print $1; exit }' "$checksum_path")
fi
if [ -z "$expected" ]; then
    sum_url="$release_url/sha256.sum"
    sum_path="$tmp_dir/sha256.sum"
    if download_file "$sum_url" "$sum_path" 2>/dev/null; then
        expected=$(awk -v asset="$archive" '
            {
                name = $2
                sub(/^\*/, "", name)
                if (name == asset) {
                    print $1
                    exit
                }
            }
        ' "$sum_path")
    fi
fi
if [ -z "$expected" ]; then
    error "failed to download a SHA-256 checksum for '$archive' from $release_url"
fi
case "$expected" in
    *[!0-9a-fA-F]*) error "invalid SHA-256 checksum for '$archive' in release checksum files" ;;
esac
[ "${#expected}" -eq 64 ] || error "invalid SHA-256 checksum for '$archive' in release checksum files"
expected=$(printf '%s' "$expected" | tr 'A-F' 'a-f')

if command -v sha256sum >/dev/null 2>&1; then
    hash_output=$(sha256sum "$archive_path") || error "failed to compute SHA-256 checksum for '$archive'"
    actual=$(printf '%s\n' "$hash_output" | awk '{ print $1 }')
elif command -v shasum >/dev/null 2>&1; then
    hash_output=$(shasum -a 256 "$archive_path") || error "failed to compute SHA-256 checksum for '$archive'"
    actual=$(printf '%s\n' "$hash_output" | awk '{ print $1 }')
elif command -v openssl >/dev/null 2>&1; then
    hash_output=$(openssl dgst -sha256 "$archive_path") || error "failed to compute SHA-256 checksum for '$archive'"
    actual=$(printf '%s\n' "$hash_output" | awk '{ print $NF }')
else
    error "SHA-256 verification requires sha256sum, shasum, or openssl"
fi
actual=$(printf '%s' "$actual" | tr 'A-F' 'a-f')

if [ "$actual" != "$expected" ]; then
    error "SHA-256 checksum mismatch for '$archive': expected $expected, got $actual"
fi

extract_dir="$tmp_dir/extract"
mkdir -p "$extract_dir" || error "failed to create extraction directory"
if ! tar -xJf "$archive_path" -C "$extract_dir"; then
    error "failed to extract archive '$archive'"
fi

binary="$extract_dir/reality-$TARGET/rlt"
if [ ! -f "$binary" ]; then
    binary=$(find "$extract_dir" -type f -name rlt -print | head -n 1)
fi
[ -n "$binary" ] && [ -f "$binary" ] || error "archive '$archive' does not contain the rlt binary"

mkdir -p "$install_dir" || error "failed to create install directory '$install_dir'"
install_dir=$(cd "$install_dir" && pwd) || error "failed to resolve install directory"
physical_install_dir=$(cd "$install_dir" && pwd -P) || error "failed to resolve install directory"
destination="$install_dir/rlt"
tmp_binary="$install_dir/.rlt.tmp.$$"
if ! cp "$binary" "$tmp_binary"; then
    error "failed to copy rlt into '$install_dir'"
fi
if ! chmod 755 "$tmp_binary"; then
    error "failed to make '$destination' executable"
fi
if ! mv -f "$tmp_binary" "$destination"; then
    error "failed to install rlt to '$destination'"
fi
tmp_binary=""

if [ "$PLATFORM_OS" = "Darwin" ]; then
    if command -v xattr >/dev/null 2>&1; then
        xattr -d com.apple.quarantine "$destination" >/dev/null 2>&1 || true
    fi
fi

path_contains_dir() {
    search_path=$1
    needle=$2
    while [ "$needle" != "/" ] && [ "${needle%/}" != "$needle" ]; do
        needle=${needle%/}
    done
    [ -n "$search_path" ] || return 1
    old_ifs=${IFS-}
    set -f
    IFS=:
    for entry in $search_path; do
        while [ "$entry" != "/" ] && [ "${entry%/}" != "$entry" ]; do
            entry=${entry%/}
        done
        if [ -n "$entry" ] && [ "$entry" = "$needle" ]; then
            IFS=$old_ifs
            set +f
            return 0
        fi
    done
    IFS=$old_ifs
    set +f
    return 1
}

printf 'Installed rlt to %s\n' "$destination"
if ! path_contains_dir "${PATH:-}" "$install_dir" &&
    ! path_contains_dir "${PATH:-}" "$physical_install_dir"; then
    printf '\n'
    printf 'rlt was installed to %s, which is not on your PATH.\n' "$install_dir"
    printf 'Add it to your PATH by adding this line to your shell profile:\n\n'
    printf '    export PATH="%s:$PATH"\n\n' "$install_dir"
    printf 'Then restart your shell and run: rlt --help\n'
fi
