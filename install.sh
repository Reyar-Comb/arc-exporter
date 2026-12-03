#!/bin/sh
# Install the latest macOS release from GitHub.
set -eu

install_exporter() (
    [ "$(uname -s)" = Darwin ] || { echo "arc-exporter requires macOS." >&2; exit 1; }
    case "$(uname -m)" in
        arm64) arch=arm64 ;;
        x86_64)
            arch=x86_64
            if [ "$(sysctl -n hw.optional.arm64 2>/dev/null || true)" = 1 ]; then arch=arm64; fi
            ;;
        *) echo "Unsupported architecture: $(uname -m)" >&2; exit 1 ;;
    esac

    base=https://github.com/YinMo19/arc-exporter/releases/latest/download
    archive="arc-exporter-macos-$arch.tar.gz"
    tmp=$(mktemp -d "${TMPDIR:-/tmp}/arc-install.XXXXXXXX")
    staged=
    trap 'rm -rf "$tmp"; if [ -n "$staged" ]; then rm -f "$staged"; fi' EXIT
    trap 'exit 1' HUP INT TERM

    fetch() {
        curl --proto '=https' --tlsv1.2 -fsSL --retry 3 "$base/$1" -o "$tmp/$1"
    }
    echo "Downloading arc-exporter for $arch..." >&2
    fetch "$archive.sha256"
    fetch "$archive"
    (cd "$tmp" && shasum -a 256 -c "$archive.sha256")
    tar -xzf "$tmp/$archive" -C "$tmp"
    codesign --verify --strict "$tmp/arc-exporter"

    brew_cmd=$(command -v brew || true)
    if [ -z "$brew_cmd" ]; then
        case "$arch" in arm64) candidate=/opt/homebrew/bin/brew ;; *) candidate=/usr/local/bin/brew ;; esac
        if [ -x "$candidate" ]; then brew_cmd=$candidate; fi
    fi
    if ! "$tmp/arc-exporter" --version >"$tmp/version" 2>"$tmp/error"; then
        if ! grep -Eq 'Library not loaded:.*lib(avcodec|avutil|avformat|avfilter|swresample|swscale)' "$tmp/error"; then
            cat "$tmp/error" >&2
            exit 1
        fi
        if [ -z "$brew_cmd" ]; then
            echo "Install FFmpeg 8 shared libraries or Homebrew (https://brew.sh), then rerun this command." >&2
            exit 1
        fi
        "$brew_cmd" install ffmpeg@8
        "$tmp/arc-exporter" --version >"$tmp/version"
    fi

    bin_dir=${ARC_EXPORTER_BIN_DIR:-"$HOME/.local/bin"}
    mkdir -p "$bin_dir"
    docs="${XDG_DATA_HOME:-$HOME/.local/share}/arc-exporter"
    mkdir -p "$docs"
    cp -R "$tmp/license" "$docs/"

    for name in arc-exporter arc-exporter-import; do
        staged=$(mktemp "$bin_dir/.arc-install.XXXXXXXX")
        install -m 755 "$tmp/$name" "$staged"
        mv -f "$staged" "$bin_dir/$name"
        staged=
    done
    printf 'Installed %s at %s/arc-exporter\n' "$(cat "$tmp/version")" "$bin_dir"
    case ":$PATH:" in
        *":$bin_dir:"*) ;;
        *) printf 'Add this directory to your PATH: export PATH="%s:$PATH"\n' "$bin_dir" ;;
    esac
    assets=${ARC_EXPORTER_ASSETS:-"$HOME/Library/Application Support/arc-exporter/assets"}
    app=${ARC_EXPORTER_ONE_APP:-/Applications/Arcade-One.app}
    if [ -f "$assets/.arc-exporter-pack-v1" ]; then
        printf 'Using imported assets at %s\n' "$assets"
    elif [ -d "$app" ]; then
        uv_cmd=$(command -v uv || true)
        if [ -z "$uv_cmd" ]; then
            if [ -z "$brew_cmd" ]; then
                echo "Install uv, then run arc-exporter-import --app \"$app\"." >&2
                exit 1
            fi
            "$brew_cmd" install uv
            uv_cmd=$("$brew_cmd" --prefix uv)/bin/uv
        fi
        "$uv_cmd" run --script "$bin_dir/arc-exporter-import" --app "$app" --output "$assets"
    else
        echo 'To import assets, install uv (brew install uv) and run arc-exporter-import --app "/path/to/Arcade-One.app".'
    fi
)

# Start only after the shell has read the complete installer.
install_exporter
