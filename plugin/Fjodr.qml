import Quickshell
import Quickshell.Io
import Quickshell.Hyprland
import Quickshell.Wayland
import QtQuick
import QtQuick.Controls
import qs.Commons
import qs.Commons as Commons
import qs.Ui
import "FjodrLogic.js" as Logic

Item {
  id: root

  property var shell: null
  property var manifest: null

  property bool opened: false
  property string mode: "search" // "search" | "ai"

  // Menu surface theme tokens
  property color background: Commons.Color.menu.background
  property color foreground: Commons.Color.menu.text
  property color border: Commons.Color.menu.border
  property var borderSpec: Border.surfaceSpec("menu", "border", border, Math.max(1, Style.space(2)))
  property color scrim: Commons.Color.menu.scrim
  property color selectedBackground: Commons.Color.menu.selectedBackground
  property color selectedText: Commons.Color.menu.selectedText
  property color accent: Commons.Color.accent
  property color urgent: Commons.Color.urgent
  property color muted: Commons.Color.muted
  readonly property int cornerRadius: Style.cornerRadius
  property string fontFamily: Style.font.menuFamily
  property int contentMargin: Style.spacing.panelPadding
  property int cardWidth: Math.min(Style.space(660), Math.max(Style.space(320), panel.width - Style.gapsOut * 2))

  // Socket & service state
  readonly property string socketPath: {
    var env = Quickshell.env("FJODR_SOCKET")
    if (env && env.length > 0) return env
    var xdg = Quickshell.env("XDG_RUNTIME_DIR")
    return xdg ? (xdg + "/fjodr.sock") : ""
  }
  property bool serviceConnected: false
  property int reconnectAttempt: 0

  // Search state
  property int queryId: 0
  property int lastReceivedQueryId: -1
  property int actId: 0
  property var currentItems: []
  property bool hasReceivedResults: false
  property bool indexing: false
  property int selectedIndex: 0
  property bool userMovedSelection: false
  property string actionError: ""

  // AI & Confirmation state
  property var agents: []
  property string currentAgent: ""
  property string aiState: "idle" // idle | starting | ready | working | waiting | failed
  property string aiError: ""
  property var aiEntries: []
  property var pendingConfirms: []
  property var attachedFile: null
  property bool aiOpenedOnService: false

  readonly property var activeConfirm: pendingConfirms.length > 0 ? pendingConfirms[0] : null
  readonly property bool hasUnfinishedAi: aiState === "working" || aiState === "waiting" || aiState === "starting" || pendingConfirms.length > 0

  Commons.Translations {
    id: strings
    directory: Qt.resolvedUrl("i18n")
  }

  GlobalShortcut {
    appid: "fjodr"
    name: "toggle"
    description: "Toggle fjodr"
    onPressed: root.toggle()
  }

  function open(payloadJson) {
    root.opened = true
    root.actionError = ""
    if (root.hasUnfinishedAi) {
      root.mode = "ai"
      Qt.callLater(function() {
        if (root.activeConfirm) confirmPanel.forceActiveFocus()
        else aiConv.focusInput()
      })
    } else {
      root.mode = "search"
      root.userMovedSelection = false
      root.selectedIndex = 0
      if (root.serviceConnected) root.sendQuery(searchInput.text)
      Qt.callLater(function() {
        searchInput.forceActiveFocus()
        searchInput.selectAll()
      })
    }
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

  function sendJson(obj) {
    if (!socket.connected) return false
    socket.write(JSON.stringify(obj) + "\n")
    socket.flush()
    return true
  }

  function sendQuery(text) {
    if (!root.opened || !root.serviceConnected) return
    root.queryId += 1
    sendJson({ op: "query", id: root.queryId, q: String(text || ""), limit: 12 })
  }

  function agentDisplayName(agent) {
    if (!agent) return strings.t("search.askGeneric")
    return agent.charAt(0).toUpperCase() + agent.slice(1)
  }

  function resolveAppIcon(icon) {
    var val = String(icon || "")
    if (!val) return ""
    if (val.charAt(0) === "/") return Util.fileUrl(val)
    return Quickshell.iconPath(val, true)
  }

  function formatDate(unixSeconds) {
    if (unixSeconds === null || unixSeconds === undefined) return ""
    var d = new Date(Number(unixSeconds) * 1000)
    if (isNaN(d.getTime())) return ""
    return d.toLocaleDateString(Qt.locale(Commons.I18n.formatLocale), Locale.ShortFormat)
  }

  function rebuildRowsModel() {
    var rows = []
    var q = String(searchInput.text || "").replace(/^\s+|\s+$/g, "")
    for (var i = 0; i < root.currentItems.length; i++) {
      var it = root.currentItems[i]
      rows.push({
        rowType: "item",
        itemId: it.id,
        kind: it.kind,
        title: it.title,
        subtitle: it.subtitle,
        icon: it.icon,
        matchesJson: JSON.stringify(it.matches || []),
        actionsJson: JSON.stringify(it.actions || []),
        modified: it.modified !== null && it.modified !== undefined ? it.modified : -1,
        drive: it.drive || ""
      })
    }
    if (q.length > 0) {
      rows.push({
        rowType: "ask",
        itemId: "",
        kind: "ask",
        title: strings.t("search.askRow").arg(agentDisplayName(root.currentAgent)).arg(q),
        subtitle: "",
        icon: "",
        matchesJson: "[]",
        actionsJson: "[]",
        modified: -1,
        drive: ""
      })
    }

    // Update ListModel in place so delegates are reused without flicker
    var common = Math.min(resultsModel.count, rows.length)
    for (var k = 0; k < common; k++) {
      resultsModel.set(k, rows[k])
    }
    if (resultsModel.count > rows.length) {
      resultsModel.remove(rows.length, resultsModel.count - rows.length)
    } else {
      for (var m = common; m < rows.length; m++) {
        resultsModel.append(rows[m])
      }
    }

    if (resultsModel.count === 0) {
      root.selectedIndex = 0
    } else if (root.selectedIndex >= resultsModel.count) {
      root.selectedIndex = resultsModel.count - 1
    } else if (root.selectedIndex < 0) {
      root.selectedIndex = 0
    }
  }

  function moveSelection(delta) {
    var count = resultsModel.count
    if (count === 0) return
    pointerGate.reset()
    root.userMovedSelection = true
    var next = root.selectedIndex + delta
    if (next < 0) next = 0
    if (next >= count) next = count - 1
    root.selectedIndex = next
    resultsList.positionViewAtIndex(next, ListView.Contain)
  }

  function activateRow(index, actionOverride) {
    if (index < 0 || index >= resultsModel.count) return
    var row = resultsModel.get(index)
    if (!row) return

    if (row.rowType === "ask") {
      var q = String(searchInput.text || "").replace(/^\s+|\s+$/g, "")
      root.enterAiMode(q, true, null)
      return
    }

    var actions = []
    try { actions = JSON.parse(row.actionsJson || "[]") } catch (e) { actions = [] }
    var action = actionOverride || (actions.length > 0 ? actions[0] : "open")
    if (actions.length > 0 && actions.indexOf(action) === -1 && !actionOverride) {
      action = actions[0]
    }
    root.actId += 1
    root.actionError = ""
    sendJson({ op: "act", id: root.actId, item: row.itemId, action: action })
  }

  function enterAiMode(initialText, sendNow, fileToAttach) {
    root.mode = "ai"
    root.actionError = ""
    root.attachedFile = fileToAttach || null

    if (!root.aiOpenedOnService && root.serviceConnected) {
      root.aiOpenedOnService = true
      sendJson({ op: "ai.open", agent: root.currentAgent || null })
    }

    if (sendNow && initialText && initialText.length > 0) {
      sendAiMessage(initialText)
      aiConv.setDraftText("")
    } else if (initialText && initialText.length > 0) {
      aiConv.setDraftText(initialText)
    }

    Qt.callLater(function() {
      if (root.activeConfirm) confirmPanel.forceActiveFocus()
      else aiConv.focusInput()
    })
  }

  function handleTabToAi() {
    var q = String(searchInput.text || "").replace(/^\s+|\s+$/g, "")
    var fileToAttach = null
    if (root.userMovedSelection && root.selectedIndex >= 0 && root.selectedIndex < resultsModel.count) {
      var row = resultsModel.get(root.selectedIndex)
      if (row && row.rowType === "item" && (row.kind === "file" || row.kind === "folder")) {
        fileToAttach = { id: row.itemId, title: row.title, subtitle: row.subtitle }
      }
    }
    root.enterAiMode(q, false, fileToAttach)
  }

  function sendAiMessage(text) {
    var clean = String(text || "").replace(/^\s+|\s+$/g, "")
    if (!clean) return
    if (!root.aiOpenedOnService && root.serviceConnected) {
      root.aiOpenedOnService = true
      sendJson({ op: "ai.open", agent: root.currentAgent || null })
    }
    var ctx = root.attachedFile ? [root.attachedFile.id] : []
    var nextEntries = root.aiEntries.slice()
    nextEntries.push({ type: "user", text: clean })
    root.aiEntries = nextEntries
    root.attachedFile = null
    sendJson({ op: "ai.send", text: clean, context: ctx })
  }

  function switchAgent() {
    if (root.agents.length < 2) return
    var idx = root.agents.indexOf(root.currentAgent)
    var nextAgent = root.agents[(idx + 1) % root.agents.length]
    root.currentAgent = nextAgent
    root.aiEntries = []
    root.pendingConfirms = []
    root.aiError = ""
    root.aiOpenedOnService = true
    sendJson({ op: "ai.open", agent: nextAgent })
  }

  function appendAssistantDelta(delta) {
    if (!delta) return
    var next = root.aiEntries.slice()
    if (next.length > 0 && next[next.length - 1].type === "assistant") {
      var last = next[next.length - 1]
      next[next.length - 1] = { type: "assistant", text: last.text + delta }
    } else {
      next.push({ type: "assistant", text: delta })
    }
    root.aiEntries = next
  }

  function upsertStep(step) {
    var next = root.aiEntries.slice()
    for (var i = next.length - 1; i >= 0; i--) {
      if (next[i].type === "step" && next[i].id === step.id) {
        next[i] = { type: "step", id: step.id, kind: step.kind, detail: step.detail, status: step.status }
        root.aiEntries = next
        return
      }
    }
    next.push({ type: "step", id: step.id, kind: step.kind, detail: step.detail, status: step.status })
    root.aiEntries = next
  }

  function handleServerLine(line) {
    var ev = Logic.parseServerEvent(line)
    if (!ev) return

    if (ev.ev === "hello") {
      root.agents = ev.agents
      if (ev.agent) root.currentAgent = ev.agent
      else if (ev.agents.length > 0) root.currentAgent = ev.agents[0]
      if (root.opened && root.mode === "search") {
        root.sendQuery(searchInput.text)
      }
    } else if (ev.ev === "results") {
      if (ev.id < root.lastReceivedQueryId) return
      root.lastReceivedQueryId = ev.id
      root.hasReceivedResults = true
      root.indexing = ev.indexing
      root.currentItems = ev.items
      root.selectedIndex = 0
      root.userMovedSelection = false
      root.rebuildRowsModel()
    } else if (ev.ev === "acted") {
      if (ev.ok) {
        root.actionError = ""
        root.dismiss()
      } else {
        root.actionError = ev.error || "Action failed"
      }
    } else if (ev.ev === "error") {
      root.actionError = ev.message
    } else if (ev.ev === "ai.state") {
      root.aiState = ev.state
      if (ev.agent) root.currentAgent = ev.agent
      root.aiError = ev.error || ""
    } else if (ev.ev === "ai.snapshot") {
      if (ev.agent) root.currentAgent = ev.agent
      root.aiState = ev.state
      root.aiEntries = ev.entries
      root.pendingConfirms = ev.pending
      root.aiOpenedOnService = true
    } else if (ev.ev === "ai.text") {
      root.appendAssistantDelta(ev.delta)
    } else if (ev.ev === "ai.step") {
      root.upsertStep(ev)
    } else if (ev.ev === "ai.confirm") {
      var nextPending = root.pendingConfirms.slice()
      nextPending.push(ev)
      root.pendingConfirms = nextPending
      if (root.opened && root.mode === "ai") {
        Qt.callLater(function() { confirmPanel.forceActiveFocus() })
      }
    } else if (ev.ev === "ai.resolved") {
      var filtered = []
      for (var i = 0; i < root.pendingConfirms.length; i++) {
        if (root.pendingConfirms[i].request !== ev.request) filtered.push(root.pendingConfirms[i])
      }
      root.pendingConfirms = filtered
      if (root.opened && root.mode === "ai" && filtered.length === 0) {
        Qt.callLater(function() { aiConv.focusInput() })
      }
    } else if (ev.ev === "ai.done") {
      root.aiState = "ready"
    }
  }

  Socket {
    id: socket
    path: root.socketPath

    onConnectionStateChanged: {
      if (connected) {
        root.serviceConnected = true
        root.reconnectAttempt = 0
        reconnectTimer.stop()
        root.sendJson({ op: "hello", v: Logic.PROTO_VERSION })
      } else {
        root.serviceConnected = false
        root.aiOpenedOnService = false
        reconnectTimer.interval = Logic.nextBackoffMs(root.reconnectAttempt)
        root.reconnectAttempt += 1
        reconnectTimer.restart()
      }
    }

    parser: SplitParser {
      onRead: function(line) {
        root.handleServerLine(line)
      }
    }
  }

  Timer {
    id: reconnectTimer
    repeat: false
    onTriggered: {
      if (!socket.connected && root.socketPath) {
        socket.connected = true
      }
    }
  }

  Component.onCompleted: {
    if (root.socketPath) socket.connected = true
  }

  ListModel { id: resultsModel }

  PointerMoveGate {
    id: pointerGate
    referenceItem: card
  }

  OverlayWindow {
    id: panel
    shown: root.opened
    WlrLayershell.namespace: "asirem-fjodr"

    Rectangle {
      anchors.fill: parent
      color: root.scrim
    }

    MouseArea {
      anchors.fill: parent
      onClicked: root.dismiss()
    }

    BorderSurface {
      id: card
      width: root.cardWidth
      height: Math.min(
        panel.height - Style.gapsOut * 2,
        mainColumn.implicitHeight + card.contentTopInset + card.contentBottomInset
      )
      anchors.horizontalCenter: parent.horizontalCenter
      y: Math.max(Style.gapsOut, Math.min(panel.height - height - Style.gapsOut, Math.round(panel.height * 0.16)))
      radius: root.cornerRadius
      color: root.background
      borderSpec: root.borderSpec
      padding: root.contentMargin
      clip: true

      Behavior on height {
        NumberAnimation {
          duration: root.opened ? Style.duration(150) : 0
          easing.type: Easing.Bezier
          easing.bezierCurve: Style.easeOut
        }
      }

      MouseArea { anchors.fill: parent; onClicked: {} }

      Column {
        id: mainColumn
        anchors.left: parent.left
        anchors.right: parent.right
        anchors.top: parent.top
        anchors.topMargin: card.contentTopInset
        anchors.leftMargin: card.contentLeftInset
        anchors.rightMargin: card.contentRightInset
        spacing: Style.spacing.md

        // Service disconnected banner
        Rectangle {
          visible: !root.serviceConnected
          width: parent.width
          height: disconnectedCol.implicitHeight + Style.spacing.sm * 2
          color: Util.alpha(root.urgent, 0.14)
          border.color: Util.alpha(root.urgent, 0.5)
          border.width: 1
          radius: Math.min(Style.cornerRadius, Style.space(6))

          Column {
            id: disconnectedCol
            anchors.left: parent.left
            anchors.right: parent.right
            anchors.verticalCenter: parent.verticalCenter
            anchors.margins: Style.spacing.sm
            spacing: Style.spacing.xxs

            Text {
              textFormat: Text.PlainText
              text: strings.t("service.disconnected")
              color: root.urgent
              font.family: root.fontFamily
              font.pixelSize: Style.font.body
              font.bold: true
            }
            Text {
              textFormat: Text.PlainText
              text: strings.t("service.retrying")
              color: root.foreground
              opacity: 0.75
              font.family: root.fontFamily
              font.pixelSize: Style.font.caption
            }
          }
        }

        // SEARCH MODE
        Column {
          id: searchModeCol
          visible: root.mode === "search"
          width: parent.width
          spacing: Style.spacing.md

          // Search Input Row
          Row {
            width: parent.width
            spacing: Style.spacing.md

            Feather {
              width: Style.space(20)
              height: Style.space(20)
              color: root.foreground
              accentColor: root.accent
              anchors.verticalCenter: parent.verticalCenter
            }

            Item {
              width: parent.width - Style.space(20) - Style.spacing.md - (indexingPill.visible ? indexingPill.implicitWidth + Style.spacing.md : 0)
              height: Math.max(Style.space(28), searchInput.implicitHeight)
              anchors.verticalCenter: parent.verticalCenter

              Text {
                visible: searchInput.length === 0
                anchors.verticalCenter: parent.verticalCenter
                width: parent.width
                textFormat: Text.PlainText
                text: strings.t("search.placeholder")
                color: root.foreground
                opacity: 0.52
                font.family: root.fontFamily
                font.pixelSize: Style.font.heading
                elide: Text.ElideRight
              }

              TextInput {
                id: searchInput
                anchors.fill: parent
                verticalAlignment: TextInput.AlignVCenter
                color: root.foreground
                selectionColor: Style.selectionFillFor(root.foreground, root.accent)
                selectedTextColor: root.foreground
                font.family: root.fontFamily
                font.pixelSize: Style.font.heading
                clip: true
                selectByMouse: true
                Accessible.role: Accessible.EditableText
                Accessible.name: strings.t("a11y.searchInput")

                onTextChanged: {
                  if (!root.opened || root.mode !== "search") return
                  root.actionError = ""
                  root.userMovedSelection = false
                  root.selectedIndex = 0
                  root.rebuildRowsModel()
                  root.sendQuery(text)
                }

                Keys.priority: Keys.BeforeItem
                Keys.onPressed: function(event) {
                  var ctrl = (event.modifiers & Qt.ControlModifier) !== 0
                  var shift = (event.modifiers & Qt.ShiftModifier) !== 0

                  if (event.key === Qt.Key_Escape) {
                    if (root.actionError) root.actionError = ""
                    else if (searchInput.text.length > 0) searchInput.text = ""
                    else root.dismiss()
                    event.accepted = true
                  } else if (event.key === Qt.Key_Down || (ctrl && event.key === Qt.Key_N)) {
                    root.moveSelection(1)
                    event.accepted = true
                  } else if (event.key === Qt.Key_Up || (ctrl && event.key === Qt.Key_P)) {
                    root.moveSelection(-1)
                    event.accepted = true
                  } else if (event.key === Qt.Key_PageDown) {
                    root.moveSelection(5)
                    event.accepted = true
                  } else if (event.key === Qt.Key_PageUp) {
                    root.moveSelection(-5)
                    event.accepted = true
                  } else if (event.key === Qt.Key_Tab) {
                    root.handleTabToAi()
                    event.accepted = true
                  } else if (event.key === Qt.Key_Return || event.key === Qt.Key_Enter) {
                    if (ctrl) root.activateRow(root.selectedIndex, "reveal")
                    else root.activateRow(root.selectedIndex, null)
                    event.accepted = true
                  } else if (ctrl && shift && event.key === Qt.Key_C) {
                    root.activateRow(root.selectedIndex, "copy-file")
                    event.accepted = true
                  } else if (ctrl && !shift && event.key === Qt.Key_C && searchInput.selectedText.length === 0) {
                    root.activateRow(root.selectedIndex, "copy-path")
                    event.accepted = true
                  } else if (ctrl && event.key === Qt.Key_T) {
                    root.activateRow(root.selectedIndex, "terminal")
                    event.accepted = true
                  }
                }
              }
            }

            Text {
              id: indexingPill
              visible: root.indexing && root.serviceConnected
              textFormat: Text.PlainText
              text: strings.t("search.indexing")
              color: root.accent
              opacity: 0.85
              font.family: root.fontFamily
              font.pixelSize: Style.font.caption
              anchors.verticalCenter: parent.verticalCenter
            }
          }

          // Action error banner
          Text {
            visible: root.actionError !== ""
            width: parent.width
            textFormat: Text.PlainText
            text: root.actionError
            color: root.urgent
            font.family: root.fontFamily
            font.pixelSize: Style.font.bodySmall
            wrapMode: Text.Wrap
          }

          // Results list
          ListView {
            id: resultsList
            visible: resultsModel.count > 0
            width: parent.width
            height: Math.min(Style.space(360), contentHeight)
            model: resultsModel
            reuseItems: true
            clip: true
            spacing: Style.spacing.xxs
            boundsBehavior: Flickable.StopAtBounds
            Accessible.role: Accessible.List
            Accessible.name: strings.t("a11y.resultsList")

            WheelHandler {
              acceptedDevices: PointerDevice.Mouse | PointerDevice.TouchPad
              target: null
              onWheel: function(event) {
                pointerGate.reset()
                Util.wheelScroll(resultsList, event, Style.space(44))
              }
            }

            delegate: Rectangle {
              id: rowDelegate
              required property int index
              required property string rowType
              required property string itemId
              required property string kind
              required property string title
              required property string subtitle
              required property string icon
              required property string matchesJson
              required property string actionsJson
              required property real modified
              required property string drive

              readonly property bool isSelected: index === root.selectedIndex
              readonly property string resolvedIconUrl: rowType === "item" && kind === "app" ? root.resolveAppIcon(icon) : ""

              width: resultsList.width
              height: rowType === "ask" ? Style.space(38) : Style.space(44)
              radius: Math.min(Style.cornerRadius, Style.space(6))
              color: isSelected ? root.selectedBackground : "transparent"

              Row {
                anchors.fill: parent
                anchors.leftMargin: Style.spacing.sm
                anchors.rightMargin: Style.spacing.sm
                spacing: Style.spacing.md

                // Icon slot
                Item {
                  width: Style.space(22)
                  height: Style.space(22)
                  anchors.verticalCenter: parent.verticalCenter

                  Feather {
                    visible: rowDelegate.rowType === "ask"
                    anchors.centerIn: parent
                    width: Style.space(16)
                    height: Style.space(16)
                    color: rowDelegate.isSelected ? root.selectedText : root.foreground
                    accentColor: root.accent
                  }

                  Image {
                    id: appImg
                    visible: rowDelegate.rowType === "item" && rowDelegate.resolvedIconUrl !== "" && status === Image.Ready
                    anchors.fill: parent
                    source: rowDelegate.resolvedIconUrl
                    fillMode: Image.PreserveAspectFit
                    sourceSize.width: width * 2
                    sourceSize.height: height * 2
                    asynchronous: true
                  }

                  Text {
                    visible: rowDelegate.rowType === "item" && !appImg.visible
                    anchors.centerIn: parent
                    textFormat: Text.PlainText
                    text: Logic.glyphForItem(rowDelegate.kind, rowDelegate.title)
                    color: rowDelegate.isSelected ? root.selectedText : root.accent
                    font.family: root.fontFamily
                    font.pixelSize: Style.font.iconLarge
                  }
                }

                // Title + elided folder/subtitle
                Column {
                  width: Math.max(0, parent.width - Style.space(22) - metaCol.implicitWidth - Style.spacing.md * (metaCol.visible ? 2 : 1))
                  anchors.verticalCenter: parent.verticalCenter
                  spacing: Style.spacing.xxs

                  Text {
                    width: parent.width
                    textFormat: rowDelegate.rowType === "item" ? Text.StyledText : Text.PlainText
                    text: rowDelegate.rowType === "item"
                      ? Logic.formatHighlightedTitle(
                          rowDelegate.title,
                          JSON.parse(rowDelegate.matchesJson || "[]"),
                          rowDelegate.isSelected ? root.selectedText : root.accent
                        )
                      : rowDelegate.title
                    color: rowDelegate.isSelected ? root.selectedText : root.foreground
                    font.family: root.fontFamily
                    font.pixelSize: Style.font.body
                    elide: Text.ElideRight
                  }

                  Text {
                    visible: rowDelegate.subtitle !== ""
                    width: parent.width
                    textFormat: Text.PlainText
                    text: rowDelegate.subtitle
                    color: rowDelegate.isSelected ? root.selectedText : root.foreground
                    opacity: rowDelegate.isSelected ? 0.85 : 0.6
                    font.family: root.fontFamily
                    font.pixelSize: Style.font.caption
                    elide: Text.ElideMiddle
                  }
                }

                // Drive & modified date
                Column {
                  id: metaCol
                  visible: rowDelegate.rowType === "item" && (rowDelegate.drive !== "" || rowDelegate.modified >= 0)
                  anchors.verticalCenter: parent.verticalCenter
                  spacing: Style.spacing.xxs

                  Text {
                    visible: rowDelegate.drive !== ""
                    anchors.right: parent.right
                    textFormat: Text.PlainText
                    text: rowDelegate.drive
                    color: rowDelegate.isSelected ? root.selectedText : root.accent
                    opacity: 0.9
                    font.family: root.fontFamily
                    font.pixelSize: Style.font.caption
                  }

                  Text {
                    visible: rowDelegate.modified >= 0
                    anchors.right: parent.right
                    textFormat: Text.PlainText
                    text: rowDelegate.modified >= 0 ? root.formatDate(rowDelegate.modified) : ""
                    color: rowDelegate.isSelected ? root.selectedText : root.foreground
                    opacity: rowDelegate.isSelected ? 0.8 : 0.55
                    font.family: root.fontFamily
                    font.pixelSize: Style.font.caption
                  }
                }
              }

              MouseArea {
                id: rowMouse
                anchors.fill: parent
                hoverEnabled: true
                cursorShape: Qt.PointingHandCursor
                onPositionChanged: function(mouse) {
                  if (!pointerGate.moved(rowMouse, mouse)) return
                  root.selectedIndex = rowDelegate.index
                  root.userMovedSelection = true
                }
                onClicked: {
                  root.selectedIndex = rowDelegate.index
                  root.activateRow(rowDelegate.index, null)
                }
              }
            }
          }

          // Empty / No results message when connected and no rows
          Text {
            visible: root.serviceConnected && resultsModel.count === 0 && root.hasReceivedResults
            width: parent.width
            textFormat: Text.PlainText
            text: searchInput.text.trim().length > 0
              ? strings.t("search.noResults").arg(searchInput.text.trim())
              : strings.t("search.empty")
            color: root.foreground
            opacity: 0.6
            font.family: root.fontFamily
            font.pixelSize: Style.font.bodySmall
          }
        }

        // AI MODE
        AiConversation {
          id: aiConv
          visible: root.mode === "ai"
          width: parent.width
          strings: strings
          entries: root.aiEntries
          aiState: root.aiState
          aiError: root.aiError
          currentAgent: root.currentAgent
          agents: root.agents
          attachedFile: root.attachedFile
          foreground: root.foreground
          accent: root.accent
          urgent: root.urgent
          fontFamily: root.fontFamily

          onSendRequested: function(text) { root.sendAiMessage(text) }
          onStopRequested: { root.sendJson({ op: "ai.stop" }) }
          onNewConversationRequested: {
            root.aiEntries = []
            root.pendingConfirms = []
            root.attachedFile = null
            root.aiError = ""
            root.sendJson({ op: "ai.new" })
          }
          onSwitchAgentRequested: { root.switchAgent() }
          onDetachFileRequested: { root.attachedFile = null }
          onBackToSearchRequested: {
            root.mode = "search"
            Qt.callLater(function() { searchInput.forceActiveFocus() })
          }
        }

        // CONFIRMATION PANEL (one at a time)
        ConfirmPanel {
          id: confirmPanel
          visible: root.mode === "ai" && root.activeConfirm !== null
          width: parent.width
          confirmData: root.activeConfirm
          strings: strings
          foreground: root.foreground
          accent: root.accent
          urgent: root.urgent
          fontFamily: root.fontFamily

          onDecided: function(requestId, allow) {
            root.sendJson({ op: "ai.decide", request: requestId, allow: allow })
            var next = []
            for (var i = 0; i < root.pendingConfirms.length; i++) {
              if (root.pendingConfirms[i].request !== requestId) next.push(root.pendingConfirms[i])
            }
            root.pendingConfirms = next
            if (next.length === 0) {
              Qt.callLater(function() { aiConv.focusInput() })
            }
          }
        }

        // Quiet footer with applicable key hints
        Text {
          width: parent.width
          textFormat: Text.PlainText
          text: {
            if (root.mode === "ai") {
              return root.activeConfirm ? strings.t("hints.confirm") : strings.t("hints.ai")
            }
            return searchInput.selectedText.length > 0
              ? strings.t("hints.searchWithSelection")
              : strings.t("hints.search")
          }
          color: root.foreground
          opacity: 0.5
          font.family: root.fontFamily
          font.pixelSize: Style.font.caption
          elide: Text.ElideRight
        }
      }
    }
  }
}
