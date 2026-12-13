#!/bin/sh
# Installs natizap without a window, for a server (Ubuntu or Debian), as a
# service of the user running this script:
#
#   curl -fsSL https://raw.githubusercontent.com/Murilinho145SG/natizap/main/packaging/linux/install-headless.sh | sh
#
# It unpacks the newest release's Linux archive into ~/.local/lib/natizap,
# where natizap updates itself, and starts `natizap headless` as a systemd
# user service that runs from boot, without anyone logged in. Running it
# again reinstalls the newest release and keeps natizap's data.
set -eu

repo=Murilinho145SG/natizap
home_dir="${HOME:?}"
install_dir="$home_dir/.local/lib/natizap"
unit_dir="${XDG_CONFIG_HOME:-$home_dir/.config}/systemd/user"

say() { printf '\033[1m%s\033[0m\n' "$*"; }
fail() { printf 'YAYAChats: %s\n' "$*" >&2; exit 1; }

case "$(uname -m)" in
    x86_64 | amd64) arch=x86_64 ;;
    aarch64 | arm64) arch=aarch64 ;;
    *) fail "no YAYAChats builds for $(uname -m)" ;;
esac
[ "$(id -u)" -ne 0 ] || fail "run this as the user YAYAChats should run as, not as root"
command -v curl > /dev/null || fail "curl is needed"
command -v systemctl > /dev/null || fail "systemd is needed"

# Libraries the binary links, without a desktop: the names changed in
# Ubuntu 24.04 (t64), so the older ones are tried after.
if command -v apt-get > /dev/null; then
    say "Installing the libraries YAYAChats needs (asks for your password)"
    sudo apt-get update -qq
    sudo apt-get install -y -qq libasound2t64 libpipewire-0.3-0t64 libxcb1 libxkbcommon0 libxkbcommon-x11-0 2> /dev/null \
        || sudo apt-get install -y -qq libasound2 libpipewire-0.3-0 libxcb1 libxkbcommon0 libxkbcommon-x11-0
fi

say "Finding the newest release"
release="$(curl -fsSL -H 'Accept: application/vnd.github+json' "https://api.github.com/repos/$repo/releases/latest")"
url() { printf '%s\n' "$release" | grep -o "\"browser_download_url\": *\"[^\"]*$1\"" | sed 's/.*"\(https[^"]*\)"/\1/' | head -1; }
archive_url="$(url "-$arch-linux.tar.gz")"
sums_url="$(url SHA256SUMS)"
[ -n "$archive_url" ] && [ -n "$sums_url" ] || fail "the newest release has no Linux archive for $arch"
archive_name="${archive_url##*/}"

work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT
say "Downloading $archive_name"
curl -fsSL -o "$work/$archive_name" "$archive_url"
curl -fsSL -o "$work/SHA256SUMS" "$sums_url"
(cd "$work" && grep " \*\?$archive_name\$" SHA256SUMS | sha256sum -c --quiet -) \
    || fail "$archive_name does not match its checksum"

systemctl --user stop natizap.service 2> /dev/null || true
mkdir -p "$install_dir"
tar -xzf "$work/$archive_name" -C "$install_dir" --strip-components=1
[ -x "$install_dir/natizap" ] || fail "the archive holds no YAYAChats"

mkdir -p "$unit_dir"
cat > "$unit_dir/natizap.service" << EOF
[Unit]
Description=YAYAChats, WhatsApp without a window
Wants=network-online.target
After=network-online.target

[Service]
ExecStart=$install_dir/natizap headless
# natizap quits after installing an update: starting it again runs the
# new version.
Restart=always
RestartSec=5

[Install]
WantedBy=default.target
EOF

# Keeps the user's services running from boot, logged in or not.
sudo loginctl enable-linger "$(id -un)"
systemctl --user daemon-reload
systemctl --user enable --now natizap.service

say "YAYAChats is running."
cat << EOF

Link it to your phone: watch its log and scan the code it prints
(WhatsApp, Settings, Linked devices, Link a device):

    journalctl --user -u natizap -f -o cat

Let AI agents in (they can then read and send messages):

    echo agents=on > ~/.local/share/natizap/mcp.conf
    systemctl --user restart natizap

and give agents this command as an MCP server, on this machine, or
through ssh from another:

    $install_dir/natizap mcp
    ssh $(id -un)@$(hostname) $install_dir/natizap mcp

YAYAChats updates itself; see what it does with the journalctl line above.
EOF
