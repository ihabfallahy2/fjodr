import Quickshell
import Quickshell.Hyprland
import Quickshell.Wayland
import QtQuick
import qs.Commons
import qs.Commons as Commons
import qs.Ui

Item {
  id: root

  property var shell: null
  property var manifest: null
  property bool opened: false

  GlobalShortcut {
    appid: "fjodr"
    name: "toggle"
    description: "Toggle fjodr"
    onPressed: root.toggle()
  }

  function open(payloadJson) {
    root.opened = true
    card.onOpened()
  }

  function close() {
    root.opened = false
  }

  function dismiss() {
    root.opened = false
    if (root.shell && typeof root.shell.hide === "function") {
      root.shell.hide((root.manifest && root.manifest.id) || "asirem.fjodr")
    }
  }

  function toggle() {
    if (root.opened) root.dismiss()
    else root.open("{}")
  }

  OverlayWindow {
    id: panel
    shown: root.opened
    WlrLayershell.namespace: "asirem-fjodr"

    Rectangle {
      anchors.fill: parent
      color: Commons.Color.menu.scrim
    }

    MouseArea {
      anchors.fill: parent
      onClicked: root.dismiss()
    }

    FjodrCard {
      id: card
      opened: root.opened
      maxCardWidth: Math.min(Style.space(660), Math.max(Style.space(320), panel.width - Style.gapsOut * 2))
      maxCardHeight: Math.max(Style.space(200), panel.height - Style.gapsOut * 2)
      anchors.horizontalCenter: parent.horizontalCenter
      y: Math.max(Style.gapsOut, Math.min(panel.height - height - Style.gapsOut, Math.round(panel.height * 0.16)))
      onDismissRequested: root.dismiss()
    }
  }
}
