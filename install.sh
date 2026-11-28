#!/usr/bin/env bash
# One-shot Victus Hub installer — fetch + run with:
#   curl -sL https://raw.githubusercontent.com/evident0/victus-hub/master/install.sh | sudo bash
#
# Keeps the release source tree; the app and DKMS sources are installed separately.
set -euo pipefail

RELEASE_API_URL="https://api.github.com/repos/evident0/victus-hub/releases/latest"
INSTALL_DIR="/opt/victus-hub"

# printf, not a heredoc: this file is executed as `curl | bash`, and a
# heredoc would read the rest of the script from that same stdin.
printf '\033[1;36m'
printf '%s\n' \
	'__     _____ ____ _____ _   _ ____    _   _ _   _ ____  ' \
	'\ \   / /_ _/ ___|_   _| | | / ___|  | | | | | | | __ ) ' \
	' \ \ / / | | |     | | | | | \___ \  | |_| | | | |  _ \ ' \
	'  \ V /  | | |___  | | | |_| |___) | |  _  | |_| | |_) |' \
	'   \_/  |___\____| |_|  \___/|____/  |_| |_|\___/|____/ '
printf '\033[0m\n'

echo '==> Downloading the latest victus-hub release source...'
for tool in curl python3 tar; do
	if ! command -v "$tool" >/dev/null 2>&1; then
		printf 'Missing %s. Install it yourself and rerun the installer.\n' "$tool" >&2
		exit 1
	fi
done
STAGING=$(mktemp -d /opt/victus-hub-download.XXXXXXXX)
trap 'rm -rf "$STAGING"' EXIT
RELEASE_URL=$(curl -fsSL "$RELEASE_API_URL" | python3 -c 'import json, sys; print(json.load(sys.stdin)["tarball_url"])')
curl -fsSL "$RELEASE_URL" -o "$STAGING/source.tar.gz"
mkdir "$STAGING/source"
tar -xzf "$STAGING/source.tar.gz" --strip-components=1 -C "$STAGING/source"
# Check requirements before replacing a legacy editable checkout.
source "$STAGING/source/scripts/preflight.sh"
preflight 0
# The old checkout can back an editable running GUI; stop it before deleting it.
python3 "$STAGING/source/scripts/stop-gui"
rm -rf "$INSTALL_DIR"
mv "$STAGING/source" "$INSTALL_DIR"

echo '==> Running installer...'
cd "$INSTALL_DIR"
# Banner already printed above; don't print it again from scripts/install.
VICTUS_HUB_BANNER_SHOWN=1 bash scripts/install
