#!/usr/bin/env python3
"""Adds or removes the FileCast custom action in Thunar's uca.xml."""
import os
import sys
import xml.etree.ElementTree as ET
from pathlib import Path

ACTION_ID = "filecast-convert-action"
UCA_PATH = Path(os.environ.get("XDG_CONFIG_HOME", Path.home() / ".config")) / "Thunar" / "uca.xml"


def main() -> int:
    if len(sys.argv) < 2 or sys.argv[1] not in ("install", "remove"):
        print("usage: install_action.py <install|remove> [filecast_bin]", file=sys.stderr)
        return 1

    mode = sys.argv[1]
    bin_path = sys.argv[2] if len(sys.argv) >= 3 else str(Path.home() / ".local" / "bin" / "filecast")

    if UCA_PATH.exists():
        tree = ET.parse(UCA_PATH)
        root = tree.getroot()
    else:
        if mode == "remove":
            return 0
        root = ET.Element("actions")
        tree = ET.ElementTree(root)

    for act in list(root.findall("action")):
        uid = act.findtext("unique-id")
        if uid == ACTION_ID:
            root.remove(act)

    if mode == "install":
        action = ET.SubElement(root, "action")
        ET.SubElement(action, "icon").text = "transform-rotate"
        ET.SubElement(action, "name").text = "Convert with FileCast"
        ET.SubElement(action, "submenu").text = ""
        ET.SubElement(action, "unique-id").text = ACTION_ID
        ET.SubElement(action, "command").text = f'"{bin_path}" show %F'
        ET.SubElement(action, "description").text = "Open the FileCast radial converter menu"
        ET.SubElement(action, "range").text = "*"
        ET.SubElement(action, "patterns").text = "*"
        for tag in ("directories", "audio-files", "image-files", "other-files", "text-files", "video-files"):
            ET.SubElement(action, tag)

    UCA_PATH.parent.mkdir(parents=True, exist_ok=True)
    ET.indent(tree, space="  ")
    tree.write(UCA_PATH, encoding="utf-8", xml_declaration=True)
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
