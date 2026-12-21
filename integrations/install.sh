#!/usr/bin/env bash
set -euo pipefail

REPO_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
BIN_DIR="${HOME}/.local/bin"
DATA_HOME="${XDG_DATA_HOME:-${HOME}/.local/share}"
CONFIG_HOME="${XDG_CONFIG_HOME:-${HOME}/.config}"

KDE_MENU_DIR="${DATA_HOME}/kio/servicemenus"
NAUTILUS_DIR="${DATA_HOME}/nautilus/scripts"
CAJA_DIR="${DATA_HOME}/caja/scripts"
NEMO_DIR="${DATA_HOME}/nemo/actions"
PCMANFM_DIR="${DATA_HOME}/file-manager/actions"
YAZI_PLUGIN_DIR="${CONFIG_HOME}/yazi/plugins/filecast.yazi"
SYSTEMD_DIR="${CONFIG_HOME}/systemd/user"
KWIN_SCRIPT_DIR="${REPO_ROOT}/integrations/kde/kwin/filecast-donut"

INSTALL_ALL=0
UNINSTALL=0

for arg in "$@"; do
    case "${arg}" in
        --all) INSTALL_ALL=1 ;;
        --uninstall) UNINSTALL=1 ;;
        -h|--help)
            echo "Usage: ./integrations/install.sh [--all | --uninstall]"
            exit 0
            ;;
        *)
            echo "Unknown option: ${arg}" >&2
            exit 1
            ;;
    esac
done

uninstall() {
    echo "Removing FileCast Linux integrations..."
    systemctl --user disable --now filecastd.service 2>/dev/null || true
    rm -f "${SYSTEMD_DIR}/filecastd.service"
    rm -f "${KDE_MENU_DIR}/filecast.desktop"
    rm -f "${NAUTILUS_DIR}/Convert with FileCast"
    rm -f "${CAJA_DIR}/Convert with FileCast"
    rm -f "${NEMO_DIR}/filecast.nemo_action"
    rm -f "${PCMANFM_DIR}/filecast.desktop"
    rm -rf "${YAZI_PLUGIN_DIR}"
    if command -v python3 >/dev/null 2>&1; then
        python3 "${REPO_ROOT}/integrations/thunar/install_action.py" remove || true
    fi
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

if [[ "${UNINSTALL}" -eq 1 ]]; then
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

mkdir -p "${BIN_DIR}" "${SYSTEMD_DIR}"
install -m 755 "${REPO_ROOT}/target/release/filecast" "${BIN_DIR}/filecast"
install -m 755 "${REPO_ROOT}/target/release/filecast-donut" "${BIN_DIR}/filecast-donut"
install -m 755 "${REPO_ROOT}/target/release/filecastd" "${BIN_DIR}/filecastd"

INSTALLED_MENUS=()

should_install() {
    local cmd="$1"
    [[ "${INSTALL_ALL}" -eq 1 ]] || command -v "${cmd}" >/dev/null 2>&1
}

# KDE Dolphin + KWin 6 script
if should_install dolphin; then
    mkdir -p "${KDE_MENU_DIR}"
    sed "s|^Exec=filecast |Exec=\"${BIN_DIR}/filecast\" |" \
        "${REPO_ROOT}/integrations/kde/filecast.desktop" > "${KDE_MENU_DIR}/filecast.desktop"
    chmod 755 "${KDE_MENU_DIR}/filecast.desktop"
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
    INSTALLED_MENUS+=("Dolphin (+ KWin 6 script)")
fi

# GNOME Files (Nautilus)
if should_install nautilus; then
    mkdir -p "${NAUTILUS_DIR}"
    install -m 755 "${REPO_ROOT}/integrations/nautilus/Convert with FileCast" \
        "${NAUTILUS_DIR}/Convert with FileCast"
    INSTALLED_MENUS+=("Nautilus (Scripts -> Convert with FileCast)")
fi

# MATE Caja
if should_install caja; then
    mkdir -p "${CAJA_DIR}"
    install -m 755 "${REPO_ROOT}/integrations/caja/Convert with FileCast" \
        "${CAJA_DIR}/Convert with FileCast"
    INSTALLED_MENUS+=("Caja (Scripts -> Convert with FileCast)")
fi

# Cinnamon Nemo
if should_install nemo; then
    mkdir -p "${NEMO_DIR}"
    sed "s|__FILECAST_BIN__|\"${BIN_DIR}/filecast\"|" \
        "${REPO_ROOT}/integrations/nemo/filecast.nemo_action" > "${NEMO_DIR}/filecast.nemo_action"
    chmod 644 "${NEMO_DIR}/filecast.nemo_action"
    INSTALLED_MENUS+=("Nemo (Convert with FileCast)")
fi

# XFCE Thunar
if should_install thunar && command -v python3 >/dev/null 2>&1; then
    python3 "${REPO_ROOT}/integrations/thunar/install_action.py" install "${BIN_DIR}/filecast"
    INSTALLED_MENUS+=("Thunar (Convert with FileCast)")
fi

# PCManFM / PCManFM-Qt
if [[ "${INSTALL_ALL}" -eq 1 ]] || command -v pcmanfm >/dev/null 2>&1 || command -v pcmanfm-qt >/dev/null 2>&1; then
    mkdir -p "${PCMANFM_DIR}"
    sed "s|__FILECAST_BIN__|\"${BIN_DIR}/filecast\"|" \
        "${REPO_ROOT}/integrations/pcmanfm/filecast.desktop" > "${PCMANFM_DIR}/filecast.desktop"
    chmod 644 "${PCMANFM_DIR}/filecast.desktop"
    INSTALLED_MENUS+=("PCManFM / PCManFM-Qt (Convert with FileCast)")
fi

# Yazi terminal file manager
if should_install yazi; then
    mkdir -p "${YAZI_PLUGIN_DIR}"
    install -m 644 "${REPO_ROOT}/integrations/yazi/filecast.yazi/main.lua" \
        "${YAZI_PLUGIN_DIR}/main.lua"
    INSTALLED_MENUS+=("Yazi plugin (bind: run = \"plugin filecast\")")
fi

# systemd user service (started under graphical-session.target so WAYLAND_DISPLAY/DISPLAY exist)
install -m 644 "${REPO_ROOT}/integrations/systemd/filecastd.service" "${SYSTEMD_DIR}/filecastd.service"
systemctl --user daemon-reload
systemctl --user disable filecastd.service 2>/dev/null || true
systemctl --user enable filecastd.service
systemctl --user restart filecastd.service

echo "FileCast installed!"
echo "  - Binaries:     ${BIN_DIR}/{filecast,filecast-donut,filecastd}"
echo "  - Daemon:       enabled under graphical-session.target (active)"
if [[ ${#INSTALLED_MENUS[@]} -gt 0 ]]; then
    echo "  - File managers:"
    for fm in "${INSTALLED_MENUS[@]}"; do
        echo "      • ${fm}"
    done
else
    echo "  - File managers: none auto-detected (use --all to install all menus)"
fi
