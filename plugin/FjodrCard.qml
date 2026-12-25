import Quickshell
import Quickshell.Io
import QtQuick
import QtQuick.Controls
import qs.Commons
import qs.Commons as Commons
import qs.Ui
import "FjodrLogic.js" as Logic

BorderSurface {
  id: root

  property bool opened: false
  property string mode: "search" // "search" | "ai"
  property real maxCardHeight: Style.space(560)
  property real maxCardWidth: Style.space(660)

  signal dismissRequested()

  // Menu surface theme tokens
  property color background: Commons.Color.menu.background
  property color foreground: Commons.Color.menu.text
  property color borderColor: Commons.Color.menu.border
  property color selectedBackground: Commons.Color.menu.selectedBackground
  property color selectedText: Commons.Color.menu.selectedText
  property color accent: Commons.Color.accent
  property color urgent: Commons.Color.urgent
  readonly property color secondaryText: Util.mix(root.background, root.foreground, 0.76)
  readonly property int cornerRadius: Style.cornerRadius
  property string fontFamily: Style.font.menuFamily
  property int contentMargin: Style.spacing.panelPadding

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
  property var pendingActivation: null
  property var integrations: []
  property var ideSessions: []
  property string ideState: ""
  property bool ideActionPending: false
  readonly property var ideQuery: Logic.ideCommand(searchInput.text, root.integrations)

  // AI & Confirmation state
  property var agents: []
  property string currentAgent: ""
  property string aiState: "idle" // idle | starting | ready | working | waiting | failed
  property string aiError: ""
  property string pendingAiDelta: ""
  property var pendingConfirms: []
  property var attachedFile: null
  property bool aiOpenedOnService: false
  property string currentModel: ""
  property string modelChoice: "auto"
  // { request, text } of a project question that waits for the user.
  property var pendingProject: null

  readonly property var activeConfirm: pendingConfirms.length > 0 ? pendingConfirms[0] : null
  readonly property bool modelFixed: modelChoice === "fixed"
  // When the last question or answer happened. 0 for a conversation from an earlier shell.
  property double lastAiActivity: 0
  readonly property bool hasUnfinishedAi: aiState === "working" || aiState === "waiting" || aiState === "starting" || pendingConfirms.length > 0 || pendingProject !== null

  width: root.maxCardWidth
  height: Math.min(
    root.maxCardHeight,
    mainColumn.implicitHeight + root.contentTopInset + root.contentBottomInset
  )
  radius: root.cornerRadius
  color: root.background
  borderSpec: Border.surfaceSpec("menu", "border", root.borderColor, Math.max(1, Style.space(2)))
  padding: root.contentMargin
  clip: true

  Behavior on height {
    NumberAnimation {
      duration: root.opened ? Style.duration(150) : 0
      easing.type: Easing.Bezier
      easing.bezierCurve: Style.easeOut
    }
  }

  Commons.Translations {
    id: strings
    directory: Qt.resolvedUrl("i18n")
  }

  ListModel { id: resultsModel }
  ListModel { id: aiEntriesModel }

  function onOpened() {
    root.reconnectAttempt = 0
    root.connectToService()
    root.actionError = ""
    root.cancelPendingActivation()
    if (root.hasUnfinishedAi) {
      root.mode = "ai"
      Qt.callLater(function() {
        if (root.activeConfirm) confirmPanel.restartGuard()
        else if (root.pendingProject) projectPanel.restartGuard()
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

  function setSearchText(text) {
    searchInput.text = String(text || "")
  }

  function sendJson(obj) {
    var socket = link.item
    if (!socket || !socket.connected) return false
    socket.write(JSON.stringify(obj) + "\n")
    socket.flush()
    return true
  }

  function sendQuery(text) {
    if (!root.opened || !root.serviceConnected) return
    root.queryId += 1
    var ide = Logic.ideCommand(text, root.integrations)
    root.ideSessions = []
    root.ideState = ""
    ideQueryTimer.stop()
    if (ide) {
      if (!ide.task) ideQueryTimer.restart()
    } else {
      sendJson({ op: "query", id: root.queryId, q: String(text || ""), limit: 12 })
    }
    root.rebuildRowsModel()
  }

  function cancelPendingActivation() {
    root.pendingActivation = null
    pendingActivationTimer.stop()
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

  function formatItemDate(unixSeconds) {
    var info = Logic.relativeDateInfo(unixSeconds)
    if (info.kind === "none") return ""
    if (info.kind === "today") return strings.t("date.today")
    if (info.kind === "yesterday") return strings.t("date.yesterday")
    if (info.kind === "days") return strings.t("date.days").arg(Commons.I18n.formatNumber(info.days))
    var d = new Date(Number(unixSeconds) * 1000)
    return d.toLocaleDateString(Qt.locale(Commons.I18n.formatLocale), Locale.ShortFormat)
  }

  function buildSearchFooterHints() {
    if (root.ideQuery) {
      var hint = root.ideQuery.task ? "ide.enterStart" : (resultsModel.count > 0 ? "hint.enterOpen" : "")
      return (hint ? strings.t(hint) + " · " : "") + strings.t("hint.escClear")
    }
    if (resultsModel.count === 0 || root.selectedIndex < 0 || root.selectedIndex >= resultsModel.count) {
      return strings.t("hint.tabAskAi") + " · " + strings.t("hint.escClose")
    }
    var row = resultsModel.get(root.selectedIndex)
    if (!row) {
      return strings.t("hint.tabAskAi") + " · " + strings.t("hint.escClose")
    }
    if (row.rowType === "ask") {
      return strings.t("hint.enterAsk") + " · " + strings.t("hint.escClear")
    }
    var actions = []
    try { actions = JSON.parse(row.actionsJson || "[]") } catch (e) { actions = [] }

    var hints = [strings.t("hint.enterOpen")]
    var hasTextSelection = searchInput.selectedText.length > 0
    if (actions.indexOf("reveal") !== -1 && hints.length < 3) hints.push(strings.t("hint.ctrlEnterReveal"))
    if (!hasTextSelection && actions.indexOf("copy-path") !== -1 && hints.length < 3) hints.push(strings.t("hint.ctrlCCopyPath"))
    else if (actions.indexOf("copy-file") !== -1 && hints.length < 3) hints.push(strings.t("hint.ctrlShiftCCopyFile"))
    else if (actions.indexOf("terminal") !== -1 && hints.length < 3) hints.push(strings.t("hint.ctrlTTerminal"))

    hints.push(strings.t("hint.tabAsk"))
    return hints.slice(0, 4).join(" · ")
  }

  function rebuildRowsModel() {
    var rows = []
    var q = String(searchInput.text || "").replace(/^\s+|\s+$/g, "")
    if (root.ideQuery) {
      if (root.ideQuery.task) {
        rows.push(root.ideRow("ide.start", "", strings.t("ide.start").arg(root.ideQuery.name), ""))
      } else {
        for (var j = 0; j < root.ideSessions.length; j++) {
          var session = root.ideSessions[j]
          var status = strings.t("ide.session." + session.state)
          var subtitle = session.project ? session.project + " · " + status : status
          rows.push(root.ideRow("ide.open", String(session.item), session.title, subtitle))
        }
      }
    } else {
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
    }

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

  function ideRow(type, id, title, subtitle) {
    return {
      rowType: type, itemId: id, title: title, subtitle: subtitle, kind: "",
      icon: "", matchesJson: "[]", actionsJson: "[]", modified: -1, drive: ""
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

  function requestActivateSelected(actionOverride) {
    if (root.ideQuery) {
      if (!actionOverride) root.activateRow(root.selectedIndex, null)
      return
    }
    if (root.lastReceivedQueryId < root.queryId) {
      root.pendingActivation = { actionOverride: actionOverride }
      pendingActivationTimer.restart()
      return
    }
    root.activateRow(root.selectedIndex, actionOverride)
  }

  function activateRow(index, actionOverride) {
    if (root.ideActionPending || index < 0 || index >= resultsModel.count) return
    var row = resultsModel.get(index)
    if (!row) return

    if (root.ideQuery) {
      if (actionOverride) return
      var request = { id: ++root.actId }
      if (row.rowType === "ide.start" && root.ideQuery.task) {
        request.op = "ide.start"
        request.command = root.ideQuery.command
        request.text = root.ideQuery.task
      } else if (row.rowType === "ide.open" && root.lastReceivedQueryId === root.queryId) {
        request.op = "ide.open"
        request.query = root.queryId
        request.item = Number(row.itemId)
      } else {
        return
      }
      root.actionError = ""
      root.ideActionPending = root.sendJson(request)
      return
    }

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

  function newConversation() {
    root.pendingAiDelta = ""
    deltaFlushTimer.stop()
    aiEntriesModel.clear()
    root.pendingConfirms = []
    root.pendingProject = null
    root.aiError = ""
    root.modelChoice = "auto"
    root.currentModel = ""
    root.sendJson({ op: "ai.new" })
  }

  function cycleModel() {
    if (root.modelFixed) return
    var next = Logic.nextChoice(root.modelChoice || "auto")
    root.modelChoice = next
    sendJson({ op: "ai.choose", choice: next })
  }

  function applyRouting(ev) {
    root.currentModel = ev.model || ""
    if (ev.choice) root.modelChoice = ev.choice
  }

  function showNotice(code, values) {
    var key = code
    var vals = (values || []).map(function(v) {
      // A moment comes as seconds since 1970.
      return /^\d{9,}$/.test(v) ? Qt.formatDateTime(new Date(Number(v) * 1000), "ddd hh:mm") : v
    })
    if (code === "quota.both" && vals.length > 0) key = "quota.both.reset"
    root.pushAiEntry("notice", "", code || "", "", "", Logic.noticeText(strings, key, vals))
  }

  function answerProject(answer) {
    if (!root.pendingProject) return
    var project = root.pendingProject
    if (!root.sendJson({ op: "ai.project", request: project.request, answer: answer })) return
    root.pendingProject = null
    root.lastAiActivity = Date.now()
    if (answer === "back") {
      root.removeUserEntry(project.text)
      aiConv.restoreDraft(project.text)
    }
    Qt.callLater(function() { aiConv.focusInput() })
  }

  function enterAiMode(initialText, sendNow, fileToAttach) {
    root.cancelPendingActivation()
    // A question asked from the search is a new subject once the last answer is old.
    if (root.mode === "search" && Logic.conversationIsOld(aiEntriesModel.count, root.hasUnfinishedAi, root.lastAiActivity, Date.now())) {
      root.newConversation()
    }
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
      if (root.activeConfirm) confirmPanel.restartGuard()
      else if (root.pendingProject) projectPanel.restartGuard()
      else aiConv.focusInput()
    })
  }

  function handleTabToAi() {
    if (root.activeConfirm) {
      root.enterAiMode("", false, null)
      return
    }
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

  function pushAiEntry(type, stepId, kind, detail, status, text) {
    aiEntriesModel.append({
      entryType: type,
      stepId: stepId || "",
      kind: kind || "",
      detail: detail || "",
      status: status || "",
      text: text || ""
    })
  }

  // Takes back the newest message with this text: others may have been sent after it.
  function removeUserEntry(text) {
    for (var i = aiEntriesModel.count - 1; i >= 0; i--) {
      var row = aiEntriesModel.get(i)
      if (row.entryType === "user" && row.text === text) {
        aiEntriesModel.remove(i)
        return
      }
    }
  }

  function sendAiMessage(text) {
    var clean = String(text || "").replace(/^\s+|\s+$/g, "")
    if (!clean) return
    root.flushAiDelta()
    if (!root.aiOpenedOnService && root.serviceConnected) {
      root.aiOpenedOnService = true
      sendJson({ op: "ai.open", agent: root.currentAgent || null })
    }
    var ctx = root.attachedFile ? [root.attachedFile.id] : []
    root.lastAiActivity = Date.now()
    root.pushAiEntry("user", "", "", "", "", clean)
    root.attachedFile = null
    sendJson({ op: "ai.send", text: clean, context: ctx })
  }

  function switchAgent() {
    if (root.agents.length < 2) return
    root.pendingAiDelta = ""
    deltaFlushTimer.stop()
    var idx = root.agents.indexOf(root.currentAgent)
    var nextAgent = root.agents[(idx + 1) % root.agents.length]
    root.currentAgent = nextAgent
    aiEntriesModel.clear()
    root.pendingConfirms = []
    root.pendingProject = null
    root.currentModel = ""
    root.aiError = ""
    root.aiOpenedOnService = true
    sendJson({ op: "ai.open", agent: nextAgent })
  }

  function appendAssistantDelta(delta) {
    if (!delta) return
    root.pendingAiDelta += delta
    if (!deltaFlushTimer.running) deltaFlushTimer.start()
  }

  function flushAiDelta() {
    deltaFlushTimer.stop()
    if (!root.pendingAiDelta) return
    var chunk = root.pendingAiDelta
    root.pendingAiDelta = ""
    var count = aiEntriesModel.count
    if (count > 0 && aiEntriesModel.get(count - 1).entryType === "assistant") {
      var prev = aiEntriesModel.get(count - 1).text
      aiEntriesModel.setProperty(count - 1, "text", prev + chunk)
    } else {
      root.pushAiEntry("assistant", "", "", "", "", chunk)
    }
  }

  function upsertStep(step) {
    root.flushAiDelta()
    for (var i = aiEntriesModel.count - 1; i >= 0; i--) {
      var row = aiEntriesModel.get(i)
      if (row.entryType === "step" && row.stepId === step.id) {
        aiEntriesModel.set(i, {
          entryType: "step",
          stepId: step.id,
          kind: step.kind,
          detail: step.detail,
          status: step.status,
          text: ""
        })
        return
      }
    }
    root.pushAiEntry("step", step.id, step.kind, step.detail, step.status, "")
  }

  function handleServerLine(line) {
    var ev = Logic.parseServerEvent(line)
    if (!ev) return

    if (ev.ev === "hello") {
      root.agents = ev.agents
      root.integrations = ev.integrations || []
      root.ideActionPending = false
      // A new connection can be a new service, which knows nothing of an earlier conversation.
      // If there is one, its snapshot comes right after this message.
      root.pendingAiDelta = ""
      root.pendingConfirms = []
      root.pendingProject = null
      root.aiState = "idle"
      root.aiError = ""
      root.currentModel = ""
      root.modelChoice = "auto"
      aiEntriesModel.clear()
      if (ev.agent) root.currentAgent = ev.agent
      else if (ev.agents.length > 0) root.currentAgent = ev.agents[0]
      if (root.opened && root.mode === "search") {
        root.sendQuery(searchInput.text)
      }
    } else if (ev.ev === "ide.results") {
      if (ev.id !== root.queryId || !root.ideQuery || root.ideQuery.task) return
      root.lastReceivedQueryId = ev.id
      root.ideSessions = ev.sessions
      root.ideState = ev.state
      root.rebuildRowsModel()
    } else if (ev.ev === "results") {
      if (root.ideQuery || ev.id < root.lastReceivedQueryId) return
      root.lastReceivedQueryId = ev.id
      root.hasReceivedResults = true
      root.indexing = ev.indexing
      root.currentItems = ev.items
      root.selectedIndex = 0
      root.userMovedSelection = false
      root.rebuildRowsModel()
      if (ev.id === root.queryId && root.pendingActivation !== null) {
        var act = root.pendingActivation
        root.cancelPendingActivation()
        root.activateRow(root.selectedIndex, act.actionOverride)
      }
    } else if (ev.ev === "acted") {
      if (ev.id !== root.actId) return
      root.ideActionPending = false
      if (ev.ok) {
        root.actionError = ""
        root.dismissRequested()
      } else {
        root.actionError = ev.error || "Action failed"
      }
    } else if (ev.ev === "error") {
      root.actionError = ev.message
    } else if (ev.ev === "ai.state") {
      root.aiState = ev.state
      if (ev.agent) root.currentAgent = ev.agent
      root.aiError = ev.error || ""
      root.applyRouting(ev)
    } else if (ev.ev === "ai.snapshot") {
      root.pendingAiDelta = ""
      deltaFlushTimer.stop()
      if (ev.agent) root.currentAgent = ev.agent
      root.aiState = ev.state
      root.applyRouting(ev)
      aiEntriesModel.clear()
      for (var s = 0; s < ev.entries.length; s++) {
        var en = ev.entries[s]
        if (en.type === "step") root.pushAiEntry("step", en.id, en.kind, en.detail, en.status, "")
        else if (en.type === "notice") root.showNotice(en.code, en.values)
        else root.pushAiEntry(en.type, "", "", "", "", en.text)
      }
      root.pendingConfirms = ev.pending
      root.pendingProject = ev.project
      // The question is about a message the conversation does not have yet.
      if (ev.project) root.pushAiEntry("user", "", "", "", "", ev.project.text)
      root.aiOpenedOnService = true
      if (root.opened && root.mode === "ai" && root.pendingProject) {
        Qt.callLater(function() { projectPanel.restartGuard() })
      }
    } else if (ev.ev === "ai.text") {
      root.appendAssistantDelta(ev.delta)
    } else if (ev.ev === "ai.step") {
      root.upsertStep(ev)
    } else if (ev.ev === "ai.confirm") {
      root.flushAiDelta()
      var nextPending = root.pendingConfirms.slice()
      nextPending.push(ev)
      root.pendingConfirms = nextPending
      if (root.opened && root.mode === "ai") {
        Qt.callLater(function() { confirmPanel.restartGuard() })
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
      root.flushAiDelta()
      root.aiState = "ready"
      root.lastAiActivity = Date.now()
    } else if (ev.ev === "ai.notice") {
      root.showNotice(ev.code, ev.values)
    } else if (ev.ev === "ai.project") {
      root.flushAiDelta()
      root.pendingProject = { request: ev.request, text: ev.text }
      if (root.opened && root.mode === "ai") {
        Qt.callLater(function() { projectPanel.restartGuard() })
      }
    }
  }

  Timer {
    id: ideQueryTimer
    interval: 180
    onTriggered: {
      if (root.opened && root.mode === "search" && root.ideQuery && !root.ideQuery.task)
        root.sendJson({ op: "ide.query", id: root.queryId, command: root.ideQuery.command })
    }
  }

  Timer {
    id: deltaFlushTimer
    interval: 50
    repeat: false
    onTriggered: root.flushAiDelta()
  }

  Timer {
    id: pendingActivationTimer
    interval: 300
    repeat: false
    onTriggered: root.pendingActivation = null
  }

  // Quickshell cannot use a socket again after a failed attempt, so each attempt gets a new one.
  Component {
    id: socketComponent

    Socket {
      path: root.socketPath
      connected: true

      onConnectionStateChanged: {
        if (connected) {
          root.serviceConnected = true
          root.reconnectAttempt = 0
          reconnectTimer.stop()
          // A local socket connects while the Loader is still creating it: greet once it is there.
          Qt.callLater(function() { root.sendJson({ op: "hello", v: Logic.PROTO_VERSION }) })
        } else {
          root.serviceConnected = false
          root.aiOpenedOnService = false
          reconnectTimer.wait()
        }
      }

      parser: SplitParser {
        onRead: function(line) {
          root.handleServerLine(line)
        }
      }
    }
  }

  Loader {
    id: link
    active: false
    sourceComponent: socketComponent
  }

  Timer {
    id: reconnectTimer
    repeat: false

    function wait() {
      interval = Logic.nextBackoffMs(root.reconnectAttempt)
      root.reconnectAttempt += 1
      restart()
    }

    onTriggered: root.connectToService()
  }

  // A failed attempt changes no state and so reports nothing: the timer keeps trying until one works.
  function connectToService() {
    if (root.serviceConnected || !root.socketPath) return
    reconnectTimer.wait()
    link.active = false
    link.active = true
  }

  Component.onCompleted: {
    root.connectToService()
  }

  PointerMoveGate {
    id: pointerGate
    referenceItem: root
  }

  MouseArea { anchors.fill: parent; onClicked: {} }

  Column {
    id: mainColumn
    anchors.left: parent.left
    anchors.right: parent.right
    anchors.top: parent.top
    anchors.topMargin: root.contentTopInset
    anchors.leftMargin: root.contentLeftInset
    anchors.rightMargin: root.contentRightInset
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
          color: root.secondaryText
          font.family: root.fontFamily
          font.pixelSize: Style.font.caption
        }
      }
    }

    // Non-stealing confirmation notice when typing in search mode
    Rectangle {
      visible: root.mode === "search" && root.activeConfirm !== null
      width: parent.width
      height: noticeText.implicitHeight + Style.spacing.sm * 2
      color: Util.alpha(root.activeConfirm && root.activeConfirm.danger ? root.urgent : root.accent, 0.14)
      border.color: root.activeConfirm && root.activeConfirm.danger ? root.urgent : root.accent
      border.width: 1
      radius: Math.min(Style.cornerRadius, Style.space(6))

      Text {
        id: noticeText
        anchors.left: parent.left
        anchors.right: parent.right
        anchors.verticalCenter: parent.verticalCenter
        anchors.margins: Style.spacing.sm
        textFormat: Text.PlainText
        text: root.activeConfirm
          ? strings.t("confirm.noticeBanner").arg(strings.t("step.kind." + root.activeConfirm.kind))
          : ""
        color: root.activeConfirm && root.activeConfirm.danger ? root.urgent : root.foreground
        font.family: root.fontFamily
        font.pixelSize: Style.font.bodySmall
        font.bold: true
        elide: Text.ElideRight
      }

      MouseArea {
        anchors.fill: parent
        cursorShape: Qt.PointingHandCursor
        onClicked: root.enterAiMode("", false, null)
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
        height: Style.space(36)
        spacing: Style.spacing.md

        Feather {
          width: Style.space(18)
          height: Style.space(18)
          color: root.foreground
          accentColor: root.accent
          anchors.verticalCenter: parent.verticalCenter
        }

        Item {
          width: parent.width - Style.space(18) - Style.spacing.md - (indexingPill.visible ? indexingPill.implicitWidth + Style.spacing.md : 0)
          height: parent.height
          anchors.verticalCenter: parent.verticalCenter

          Text {
            visible: searchInput.length === 0
            anchors.verticalCenter: parent.verticalCenter
            width: parent.width
            textFormat: Text.PlainText
            text: strings.t("search.placeholder")
            color: root.secondaryText
            font.family: root.fontFamily
            font.pixelSize: Style.font.heading + 2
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
            font.pixelSize: Style.font.heading + 2
            clip: true
            selectByMouse: true
            Accessible.role: Accessible.EditableText
            Accessible.name: strings.t("a11y.searchInput")

            onTextChanged: {
              if (!root.opened || root.mode !== "search") return
              root.cancelPendingActivation()
              root.actionError = ""
              root.userMovedSelection = false
              root.selectedIndex = 0
              if (root.serviceConnected) root.sendQuery(text)
              else root.rebuildRowsModel()
            }

            Keys.priority: Keys.BeforeItem
            Keys.onPressed: function(event) {
              var ctrl = (event.modifiers & Qt.ControlModifier) !== 0
              var shift = (event.modifiers & Qt.ShiftModifier) !== 0

              if (event.key === Qt.Key_Escape) {
                root.cancelPendingActivation()
                if (root.actionError) root.actionError = ""
                else if (searchInput.text.length > 0) searchInput.text = ""
                else root.dismissRequested()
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
                if (!root.ideQuery) root.handleTabToAi()
                event.accepted = true
              } else if (event.key === Qt.Key_Return || event.key === Qt.Key_Enter) {
                if (event.isAutoRepeat) {
                  event.accepted = true
                  return
                }
                if (ctrl) root.requestActivateSelected("reveal")
                else root.requestActivateSelected(null)
                event.accepted = true
              } else if (ctrl && shift && event.key === Qt.Key_C) {
                root.requestActivateSelected("copy-file")
                event.accepted = true
              } else if (ctrl && !shift && event.key === Qt.Key_C && searchInput.selectedText.length === 0) {
                root.requestActivateSelected("copy-path")
                event.accepted = true
              } else if (ctrl && event.key === Qt.Key_T) {
                root.requestActivateSelected("terminal")
                event.accepted = true
              }
            }
          }
        }

        Text {
          id: indexingPill
          visible: !root.ideQuery && root.indexing && root.serviceConnected
          textFormat: Text.PlainText
          text: strings.t("search.indexing")
          color: root.accent
          font.family: root.fontFamily
          font.pixelSize: Style.font.caption
          anchors.verticalCenter: parent.verticalCenter
        }
      }

      // Hairline separator between search field and results
      Rectangle {
        width: parent.width
        height: 1
        color: Util.alpha(root.foreground, 0.14)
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
        height: Math.min(Style.space(396), contentHeight)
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
            Util.wheelScroll(resultsList, event, Style.space(48))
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
          height: rowType === "ask" || rowType === "ide.start" ? Style.space(40) : Style.space(48)
          radius: Math.min(Style.cornerRadius, Style.space(6))
          color: isSelected ? root.selectedBackground : "transparent"

          Row {
            anchors.fill: parent
            anchors.leftMargin: Style.spacing.sm
            anchors.rightMargin: Style.spacing.sm
            spacing: Style.spacing.md

            // Fixed 24px icon column
            Item {
              width: Style.space(24)
              height: Style.space(24)
              anchors.verticalCenter: parent.verticalCenter

              Feather {
                visible: rowDelegate.rowType !== "item"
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

            // Title + elided folder/subtitle aligned to one grid
            Column {
              width: Math.max(0, parent.width - Style.space(24) - metaRow.implicitWidth - Style.spacing.md * (metaRow.visible ? 2 : 1))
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
                font.pixelSize: Style.font.subtitle
                elide: Text.ElideRight
              }

              Text {
                visible: rowDelegate.subtitle !== ""
                width: parent.width
                textFormat: Text.PlainText
                text: rowDelegate.subtitle
                color: rowDelegate.isSelected ? root.selectedText : root.secondaryText
                font.family: root.fontFamily
                font.pixelSize: Style.font.caption
                elide: Text.ElideMiddle
              }
            }

            // Drive tag + date on the same line
            Row {
              id: metaRow
              visible: rowDelegate.rowType === "item" && (rowDelegate.drive !== "" || rowDelegate.modified >= 0)
              anchors.verticalCenter: parent.verticalCenter
              spacing: Style.spacing.sm

              Rectangle {
                visible: rowDelegate.drive !== ""
                width: driveText.implicitWidth + Style.spacing.sm * 2
                height: driveText.implicitHeight + Style.spacing.xxs * 2
                radius: Math.min(Style.cornerRadius, Style.space(4))
                color: Util.alpha(rowDelegate.isSelected ? root.selectedText : root.accent, 0.14)
                border.color: Util.alpha(rowDelegate.isSelected ? root.selectedText : root.accent, 0.35)
                border.width: 1
                anchors.verticalCenter: parent.verticalCenter

                Text {
                  id: driveText
                  anchors.centerIn: parent
                  textFormat: Text.PlainText
                  text: rowDelegate.drive
                  color: rowDelegate.isSelected ? root.selectedText : root.accent
                  font.family: root.fontFamily
                  font.pixelSize: Style.font.caption
                }
              }

              Text {
                visible: rowDelegate.modified >= 0
                textFormat: Text.PlainText
                text: rowDelegate.modified >= 0 ? root.formatItemDate(rowDelegate.modified) : ""
                color: rowDelegate.isSelected ? root.selectedText : root.secondaryText
                font.family: root.fontFamily
                font.pixelSize: Style.font.caption
                anchors.verticalCenter: parent.verticalCenter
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
        visible: root.serviceConnected && !root.actionError && (root.ideActionPending ||
          (resultsModel.count === 0 && (root.ideQuery !== null || root.hasReceivedResults)))
        width: parent.width
        textFormat: Text.PlainText
        text: root.ideActionPending ? strings.t("ide.opening")
          : root.ideQuery ? strings.t("ide.state." + (root.ideState || "loading")).arg(root.ideQuery.name)
          : searchInput.text.trim().length > 0 ? strings.t("search.noResults").arg(searchInput.text.trim())
          : strings.t("search.empty")
        color: root.secondaryText
        font.family: root.fontFamily
        font.pixelSize: Style.font.body
      }
    }

    // AI MODE
    AiConversation {
      id: aiConv
      visible: root.mode === "ai"
      width: parent.width
      maxTranscriptHeight: root.activeConfirm !== null ? Style.space(140) : Style.space(300)
      strings: strings
      entriesModel: aiEntriesModel
      aiState: root.aiState
      aiError: root.aiError
      currentAgent: root.currentAgent
      agents: root.agents
      attachedFile: root.attachedFile
      hasConfirmation: root.activeConfirm !== null
      hasProject: root.pendingProject !== null
      currentModel: root.currentModel
      modelChoice: root.modelChoice
      modelFixed: root.modelFixed
      foreground: root.foreground
      accent: root.accent
      urgent: root.urgent
      secondaryText: root.secondaryText
      fontFamily: root.fontFamily

      onSendRequested: function(text) { root.sendAiMessage(text) }
      onStopRequested: {
        root.pendingProject = null
        root.sendJson({ op: "ai.stop" })
      }
      onNewConversationRequested: {
        root.attachedFile = null
        root.newConversation()
      }
      onSwitchAgentRequested: { root.switchAgent() }
      onCycleModelRequested: { root.cycleModel() }
      onDetachFileRequested: { root.attachedFile = null }
      onBackToSearchRequested: {
        root.mode = "search"
        Qt.callLater(function() { searchInput.forceActiveFocus() })
      }
    }

    ProjectPanel {
      id: projectPanel
      visible: root.mode === "ai" && root.pendingProject !== null && root.activeConfirm === null
      width: parent.width
      projectText: root.pendingProject ? root.pendingProject.text : ""
      strings: strings
      foreground: root.foreground
      accent: root.accent
      secondaryText: root.secondaryText
      fontFamily: root.fontFamily
      onDecided: function(answer) { root.answerProject(answer) }
      onDismissed: { root.answerProject("back") }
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
      secondaryText: root.secondaryText
      fontFamily: root.fontFamily

      onDecided: function(requestId, allow) {
        // Not sent: keep the question. The snapshot of the next connection says if it still stands.
        if (!root.sendJson({ op: "ai.decide", request: requestId, allow: allow })) return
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

    // Quiet single-line contextual footer
    Text {
      width: parent.width
      textFormat: Text.PlainText
      text: {
        if (root.mode === "ai") {
          if (root.activeConfirm) return strings.t("hints.confirm")
          if (root.pendingProject) return strings.t("hints.project")
          return strings.t("hints.ai")
        }
        return root.buildSearchFooterHints()
      }
      color: root.secondaryText
      font.family: root.fontFamily
      font.pixelSize: Style.font.caption
      maximumLineCount: 1
      elide: Text.ElideRight
    }
  }
}
