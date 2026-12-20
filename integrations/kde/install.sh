#!/usr/bin/env bash
set -euo pipefail

REPO_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
BIN_DIR="${HOME}/.local/bin"
MENU_DIR="${XDG_DATA_HOME:-${HOME}/.local/share}/kio/servicemenus"
SYSTEMD_DIR="${XDG_CONFIG_HOME:-${HOME}/.config}/systemd/user"
KWIN_SCRIPT_DIR="${REPO_ROOT}/integrations/kde/kwin/filecast-donut"

uninstall() {
    echo "Removing FileCast KDE integration..."
    systemctl --user disable --now filecastd.service 2>/dev/null || true
    rm -f "${SYSTEMD_DIR}/filecastd.service"
    rm -f "${MENU_DIR}/filecast.desktop"
    rm -f "${BIN_DIR}/filecast" "${BIN_DIR}/filecast-donut" "${BIN_DIR}/filecastd"
    if command -v kpackagetool6 >/dev/null 2>&1; then
        kpackagetool6 --type=KWin/Script --remove filecast-donut 2>/dev/null || true
    fi
    if command -v kwriteconfig6 >/dev/null 2>&1; then
        kwriteconfig6 --file kwinrc --group Plugins --key filecast-donutEnabled --delete 2>/dev/null || true
    fi
    if command -v qdbus6 >/dev/null 2>&1; then
        qdbus6 org.kde.KWin /KWin reconfigure 2>/dev/null || true
    fi
    systemctl --user daemon-reload 2>/dev/null || true
    echo "Done."
}

if [[ "${1:-}" == "--uninstall" ]]; then
    uninstall
    exit 0
fi

for bin in filecast filecast-donut filecastd; do
    if [[ ! -x "${REPO_ROOT}/target/release/${bin}" ]]; then
        echo "Missing release binary: ${REPO_ROOT}/target/release/${bin}" >&2
        echo "Run: cargo build --release" >&2
        exit 1
    fi
done

mkdir -p "${BIN_DIR}" "${MENU_DIR}" "${SYSTEMD_DIR}"

install -m 755 "${REPO_ROOT}/target/release/filecast" "${BIN_DIR}/filecast"
install -m 755 "${REPO_ROOT}/target/release/filecast-donut" "${BIN_DIR}/filecast-donut"
install -m 755 "${REPO_ROOT}/target/release/filecastd" "${BIN_DIR}/filecastd"
# KDE Plasma 6 requires ServiceMenu .desktop files to be executable (0755) and prefers an absolute Exec path.
sed "s|^Exec=filecast |Exec=\"${BIN_DIR}/filecast\" |" "${REPO_ROOT}/integrations/kde/filecast.desktop" > "${MENU_DIR}/filecast.desktop"
chmod 755 "${MENU_DIR}/filecast.desktop"
install -m 644 "${REPO_ROOT}/integrations/systemd/filecastd.service" "${SYSTEMD_DIR}/filecastd.service"

if command -v kbuildsycoca6 >/dev/null 2>&1; then
    kbuildsycoca6 --noincremental >/dev/null 2>&1 || true
fi

if command -v kpackagetool6 >/dev/null 2>&1; then
    kpackagetool6 --type=KWin/Script --upgrade "${KWIN_SCRIPT_DIR}" 2>/dev/null \
        || kpackagetool6 --type=KWin/Script --install "${KWIN_SCRIPT_DIR}"
fi
if command -v kwriteconfig6 >/dev/null 2>&1; then
    kwriteconfig6 --file kwinrc --group Plugins --key filecast-donutEnabled true
fi
if command -v qdbus6 >/dev/null 2>&1; then
    qdbus6 org.kde.KWin /KWin reconfigure 2>/dev/null || true
fi

systemctl --user daemon-reload
systemctl --user enable --now filecastd.service

echo "FileCast installed!"
echo "  - Binaries:     ${BIN_DIR}/{filecast,filecast-donut,filecastd}"
echo "  - Dolphin menu: ${MENU_DIR}/filecast.desktop (right-click -> Convert with FileCast)"
echo "  - KWin script:  filecast-donut enabled (borderless + centered at cursor)"
echo "  - Daemon:       systemctl --user status filecastd"
