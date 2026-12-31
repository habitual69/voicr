#!/bin/sh
# Installs or updates voicr on Linux and macOS:
#
#   curl -fsSL https://github.com/habitual69/voicr/releases/latest/download/install.sh | sh
#
# Optional settings, as environment variables:
#   VOICR_VERSION      a release tag such as v0.5.0 (default: the latest release)
#   VOICR_INSTALL_DIR  target folder (default: where voicr already is, otherwise
#                      ~/.local/bin)
set -eu

releases="https://github.com/habitual69/voicr/releases"

fail() {
    echo "error: $*" >&2
    exit 1
}

sha256() {
    if command -v sha256sum >/dev/null 2>&1; then
        sha256sum "$1" | cut -d ' ' -f 1
    else
        shasum -a 256 "$1" | cut -d ' ' -f 1
    fi
}

# Everything runs from a function, so an interrupted download of this script
# does nothing instead of running half of it.
main() {
    command -v curl >/dev/null 2>&1 || fail "curl is required"

    case "$(uname -s) $(uname -m)" in
        "Linux x86_64") asset=voicr-linux-x86_64 ;;
        "Darwin arm64") asset=voicr-macos-arm64 ;;
        "Darwin x86_64") asset=voicr-macos-x86_64 ;;
        *) fail "there is no ready-made voicr for $(uname -s) $(uname -m). Build it from source: https://github.com/habitual69/voicr#build-from-source" ;;
    esac

    url="$releases/latest/download"
    if [ -n "${VOICR_VERSION:-}" ]; then
        case "$VOICR_VERSION" in
            *[!0-9A-Za-z.-]*) fail "VOICR_VERSION must be a release tag such as v0.5.0" ;;
        esac
        url="$releases/download/$VOICR_VERSION"
    fi

    # Update an existing copy in place: a second one could be hidden behind it.
    existing=$(command -v voicr || true)
    if [ -n "${VOICR_INSTALL_DIR:-}" ]; then
        dir=$VOICR_INSTALL_DIR
    elif [ -x "$existing" ]; then
        dir=$(dirname "$existing")
    else
        dir=$HOME/.local/bin
    fi

    tmp=$(mktemp -d)
    trap 'rm -rf "$tmp"' EXIT
    trap 'exit 130' INT TERM

    echo "Downloading voicr to $dir ..."
    curl -fsSL --retry 3 -o "$tmp/SHA256SUMS" "$url/SHA256SUMS" ||
        fail "could not get the checksums from $url. Check your connection and that the release exists."
    expected=$(awk -v name="$asset" '$2 == name || $2 == "*" name { print $1; exit }' "$tmp/SHA256SUMS")
    [ -n "$expected" ] || fail "the release has no checksum for $asset. Nothing was installed."
    curl -fL --progress-bar --retry 3 -o "$tmp/voicr" "$url/$asset" ||
        fail "could not download $asset"
    [ "$(sha256 "$tmp/voicr")" = "$expected" ] ||
        fail "the download does not match its checksum. Nothing was installed. Please try again."
    chmod 755 "$tmp/voicr"

    # Before replacing anything, make sure the new version starts here.
    if ! version=$("$tmp/voicr" --version 2>"$tmp/error"); then
        cat "$tmp/error" >&2
        if [ "$(uname -s)" = Linux ]; then
            echo "voicr needs ALSA, XTest, OpenSSL 3 and glibc 2.34 or newer (Ubuntu 22.04, Debian 12, Fedora 36)." >&2
            echo "  Debian/Ubuntu: sudo apt-get install libasound2 libxtst6 libssl3   (libasound2t64 libxtst6 libssl3t64 on newer releases)" >&2
            echo "  Fedora:        sudo dnf install alsa-lib libXtst openssl-libs" >&2
            echo "  Arch:          sudo pacman -S alsa-lib libxtst openssl" >&2
        fi
        fail "voicr cannot start on this system. Nothing was installed."
    fi

    sudo=""
    if ! mkdir -p "$dir" 2>/dev/null || [ ! -w "$dir" ]; then
        command -v sudo >/dev/null 2>&1 || fail "$dir is not writable. Set VOICR_INSTALL_DIR to another folder."
        echo "$dir belongs to the system, so sudo may ask for your password."
        sudo=sudo
        $sudo mkdir -p "$dir"
    fi
    # Renaming replaces the file in one step, even while it is running.
    $sudo cp "$tmp/voicr" "$dir/.voicr.new"
    $sudo chmod 755 "$dir/.voicr.new"
    $sudo mv -f "$dir/.voicr.new" "$dir/voicr"
    echo "Installed $version"

    if "$dir/voicr" send status >/dev/null 2>&1; then
        echo "Restarting the running voicr ..."
        "$dir/voicr" send shutdown >/dev/null 2>&1 || true
        tries=0
        while "$dir/voicr" send status >/dev/null 2>&1 && [ "$tries" -lt 20 ]; do
            tries=$((tries + 1))
            sleep 0.5
        done
        "$dir/voicr" daemon </dev/null || fail "voicr is installed but did not restart. Run: voicr daemon"
    else
        echo "Run 'voicr' to set it up, or 'voicr daemon' to start it in the background."
    fi

    case ":$PATH:" in
        *":$dir:"*) ;;
        *)
            echo
            echo "$dir is not in your PATH. Add this line to your shell profile:"
            echo "  export PATH=\"$dir:\$PATH\""
            ;;
    esac
}

main
