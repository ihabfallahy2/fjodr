import QtQuick
import QtQuick.Controls
import qs.Commons
import qs.Commons as Commons
import qs.Ui
import "FjodrLogic.js" as Logic

Item {
  id: root

  property var strings: null
  property var entriesModel: null
  property string aiState: "idle"
  property string aiError: ""
  property string currentAgent: ""
  property var agents: []
  property var attachedFile: null
  property bool hasConfirmation: false
  property bool hasProject: false
  property string currentModel: ""
  property string modelChoice: "auto"
  property bool modelFixed: false
  property color foreground: Commons.Color.menu.text
  property color accent: Commons.Color.accent
  property color urgent: Commons.Color.urgent
  property color secondaryText: Util.mix(Commons.Color.menu.background, foreground, 0.76)
  property string fontFamily: Style.font.menuFamily

  property bool followEnd: true
  property string hoveredLink: ""
  property real maxTranscriptHeight: Style.space(300)
  property alias inputItem: aiInput

  signal sendRequested(string text)
  signal stopRequested()
  signal newConversationRequested()
  signal switchAgentRequested()
  signal cycleModelRequested()
  signal detachFileRequested()
  signal backToSearchRequested()

  implicitHeight: layoutCol.implicitHeight

  function focusInput() {
    if (!hasConfirmation && !hasProject) aiInput.forceActiveFocus()
  }

  function agentModelLabel() {
    var name = root.currentAgent ? (root.currentAgent.charAt(0).toUpperCase() + root.currentAgent.slice(1)) : ""
    if (root.currentModel) return name + " · " + root.currentModel
    return name
  }

  // For text that comes back by itself: what the user has written meanwhile stays.
  function restoreDraft(text) {
    if (!aiInput.text.trim()) setDraftText(text)
  }

  function setDraftText(text) {
    aiInput.text = text
    aiInput.cursorPosition = aiInput.length
  }

  function scrollToEndIfFollowing() {
    if (!followEnd) return
    Qt.callLater(function() {
      if (root.followEnd) {
        Util.clampContentY(transcriptList, transcriptList.contentHeight - transcriptList.height)
      }
    })
  }

  Column {
    id: layoutCol
    anchors.left: parent.left
    anchors.right: parent.right
    spacing: Style.spacing.md

    // Quiet status / agent header
    Row {
      width: parent.width
      spacing: Style.spacing.sm

      Feather {
        width: Style.space(18)
        height: Style.space(18)
        color: root.foreground
        accentColor: root.accent
        anchors.verticalCenter: parent.verticalCenter
      }

      Button {
        id: agentBtn
        visible: root.currentAgent !== "" || root.agents.length > 0
        bordered: true
        enabled: root.agents.length > 1
        text: root.agentModelLabel()
        iconText: root.agents.length > 1 ? "\u{F04E1}" : ""
        foreground: root.foreground
        accent: root.accent
        fontFamily: root.fontFamily
        fontSize: Style.font.caption
        iconSize: Style.font.caption
        horizontalPadding: Style.spacing.sm
        verticalPadding: Style.spacing.xxs
        Accessible.name: root.strings ? root.strings.t("a11y.agentSwitch") : "Agent"
        onClicked: if (root.agents.length > 1) root.switchAgentRequested()
      }

      Button {
        id: modelBtn
        visible: root.currentAgent !== ""
        bordered: true
        enabled: !root.modelFixed
        text: {
          if (!root.strings) return root.modelChoice
          return root.strings.t("choice." + (root.modelChoice || "auto"))
        }
        foreground: root.foreground
        accent: root.accent
        fontFamily: root.fontFamily
        fontSize: Style.font.caption
        horizontalPadding: Style.spacing.sm
        verticalPadding: Style.spacing.xxs
        Accessible.name: root.strings ? root.strings.t("a11y.modelSwitch") : "Model"
        onClicked: if (!root.modelFixed) root.cycleModelRequested()
      }

      Text {
        textFormat: Text.PlainText
        text: {
          if (!root.strings) return ""
          if (root.aiError) return root.aiError
          if (root.aiState === "starting") return root.strings.t("ai.starting").arg(root.currentAgent || root.strings.t("search.askGeneric"))
          if (root.aiState === "working") return root.strings.t("ai.thinking")
          if (root.aiState === "failed") return root.strings.t("ai.failed")
          if (root.agents.length === 0 && !root.currentAgent) return root.strings.t("ai.noAgent")
          return ""
        }
        color: (root.aiError || root.aiState === "failed" || (root.agents.length === 0 && !root.currentAgent))
          ? root.urgent
          : root.secondaryText
        font.family: root.fontFamily
        font.pixelSize: Style.font.caption
        elide: Text.ElideRight
        width: Math.max(0, parent.width - (agentBtn.visible ? agentBtn.implicitWidth : 0) - (modelBtn.visible ? modelBtn.implicitWidth : 0) - Style.space(26))
        anchors.verticalCenter: parent.verticalCenter
      }
    }

    // Hairline below header
    Rectangle {
      visible: root.entriesModel && root.entriesModel.count > 0
      width: parent.width
      height: 1
      color: Util.alpha(root.foreground, 0.12)
    }

    // Transcript (no outer box/border/fill)
    ListView {
      id: transcriptList
      visible: root.entriesModel && root.entriesModel.count > 0
      width: parent.width
      height: Math.min(root.maxTranscriptHeight, Math.max(Style.space(48), contentHeight))
      model: root.entriesModel
      reuseItems: true
      clip: true
      spacing: Style.spacing.md
      boundsBehavior: Flickable.StopAtBounds
      Accessible.role: Accessible.List
      Accessible.name: root.strings ? root.strings.t("a11y.aiTranscript") : "AI conversation"

      onContentHeightChanged: root.scrollToEndIfFollowing()
      onCountChanged: root.scrollToEndIfFollowing()
      onMovementEnded: {
        root.followEnd = contentHeight <= height || (contentY + height >= contentHeight - 8)
      }

      WheelHandler {
        acceptedDevices: PointerDevice.Mouse | PointerDevice.TouchPad
        target: null
        onWheel: function(event) {
          Util.wheelScroll(transcriptList, event, Style.space(42))
          root.followEnd = transcriptList.contentHeight <= transcriptList.height
            || (transcriptList.contentY + transcriptList.height >= transcriptList.contentHeight - 8)
        }
      }

      ScrollBar.vertical: ScrollBar { policy: ScrollBar.AsNeeded }

      delegate: Item {
        id: entryDelegate
        required property int index
        required property string entryType
        required property string stepId
        required property string kind
        required property string detail
        required property string status
        required property string text

        width: transcriptList.width
        implicitHeight: entryLoader.implicitHeight

        Loader {
          id: entryLoader
          width: parent.width
          sourceComponent: entryDelegate.entryType === "user" ? userComp
            : entryDelegate.entryType === "step" ? stepComp
            : entryDelegate.entryType === "notice" ? noticeComp
            : assistantComp
          property string itemKind: entryDelegate.kind
          property string itemDetail: entryDelegate.detail
          property string itemStatus: entryDelegate.status
          property string itemText: entryDelegate.text
        }
      }
    }

    // Link address preview on hover
    Text {
      visible: root.hoveredLink !== ""
      width: parent.width
      textFormat: Text.PlainText
      text: root.strings ? root.strings.t("ai.linkAddress").arg(root.hoveredLink) : root.hoveredLink
      color: root.accent
      font.family: root.fontFamily
      font.pixelSize: Style.font.caption
      elide: Text.ElideMiddle
    }

    // Removable attached context file chip
    Rectangle {
      visible: !root.hasConfirmation && root.attachedFile !== null
      width: Math.min(parent.width, chipRow.implicitWidth + Style.spacing.md * 2)
      height: chipRow.implicitHeight + Style.spacing.xs * 2
      color: Util.alpha(root.accent, 0.14)
      border.color: Util.alpha(root.accent, 0.45)
      border.width: 1
      radius: Math.min(Style.cornerRadius, Style.space(6))

      Row {
        id: chipRow
        anchors.centerIn: parent
        spacing: Style.spacing.xs

        Text {
          textFormat: Text.PlainText
          text: root.attachedFile && root.strings
            ? root.strings.t("ai.contextFile").arg(root.attachedFile.title)
            : ""
          color: root.foreground
          font.family: root.fontFamily
          font.pixelSize: Style.font.caption
          elide: Text.ElideMiddle
          width: Math.min(implicitWidth, layoutCol.width - Style.space(52))
          anchors.verticalCenter: parent.verticalCenter
        }

        Text {
          textFormat: Text.PlainText
          text: "×"
          color: root.foreground
          font.family: root.fontFamily
          font.pixelSize: Style.font.body
          font.bold: true
          anchors.verticalCenter: parent.verticalCenter

          MouseArea {
            anchors.fill: parent
            anchors.margins: -Style.space(4)
            cursorShape: Qt.PointingHandCursor
            onClicked: root.detachFileRequested()
          }
        }
      }
    }

    // Multi-line AI composer (hidden while a confirmation is shown)
    BorderSurface {
      visible: !root.hasConfirmation && !root.hasProject
      width: parent.width
      height: Math.min(Style.space(120), Math.max(Style.space(38), aiInput.contentHeight + Style.spacing.sm * 2))
      color: Style.controlFill(aiInput.activeFocus, false, root.foreground, root.accent)
      borderSpec: Border.controlSpec(aiInput.activeFocus ? "focus" : "normal", root.foreground, root.accent)
      radius: Style.cornerRadius

      Flickable {
        id: inputFlick
        anchors.fill: parent
        anchors.margins: Style.spacing.sm
        clip: true
        contentWidth: width
        contentHeight: aiInput.contentHeight
        boundsBehavior: Flickable.StopAtBounds

        Text {
          visible: aiInput.length === 0
          width: inputFlick.width
          textFormat: Text.PlainText
          text: {
            if (!root.strings) return ""
            if (root.currentAgent) {
              var name = root.currentAgent.charAt(0).toUpperCase() + root.currentAgent.slice(1)
              return root.strings.t("ai.placeholder").arg(name)
            }
            return root.strings.t("ai.placeholderGeneric")
          }
          color: root.secondaryText
          font.family: root.fontFamily
          font.pixelSize: Style.font.body
          elide: Text.ElideRight
        }

        TextEdit {
          id: aiInput
          width: inputFlick.width
          color: root.foreground
          selectionColor: Style.selectionFillFor(root.foreground, root.accent)
          selectedTextColor: root.foreground
          font.family: root.fontFamily
          font.pixelSize: Style.font.body
          wrapMode: TextEdit.Wrap
          selectByMouse: true
          Accessible.role: Accessible.EditableText
          Accessible.name: root.strings ? root.strings.t("a11y.aiInput") : "AI message"

          onCursorRectangleChanged: {
            if (cursorRectangle.y < inputFlick.contentY) {
              inputFlick.contentY = cursorRectangle.y
            } else if (cursorRectangle.y + cursorRectangle.height > inputFlick.contentY + inputFlick.height) {
              inputFlick.contentY = cursorRectangle.y + cursorRectangle.height - inputFlick.height
            }
          }

          Keys.priority: Keys.BeforeItem
          Keys.onPressed: function(event) {
            if (event.key === Qt.Key_Escape) {
              root.backToSearchRequested()
              event.accepted = true
            } else if ((event.modifiers & Qt.ControlModifier) && event.key === Qt.Key_Period) {
              root.stopRequested()
              event.accepted = true
            } else if ((event.modifiers & Qt.ControlModifier) && event.key === Qt.Key_L) {
              root.newConversationRequested()
              event.accepted = true
            } else if ((event.modifiers & Qt.ControlModifier) && event.key === Qt.Key_Tab) {
              if (root.agents.length > 1) root.switchAgentRequested()
              event.accepted = true
            } else if ((event.modifiers & Qt.ControlModifier) && event.key === Qt.Key_M) {
              if (!root.modelFixed) root.cycleModelRequested()
              event.accepted = true
            } else if ((event.key === Qt.Key_Return || event.key === Qt.Key_Enter) && !(event.modifiers & Qt.ShiftModifier)) {
              if (event.isAutoRepeat) {
                event.accepted = true
                return
              }
              var msg = aiInput.text.replace(/^\s+|\s+$/g, "")
              if (msg.length > 0) {
                root.followEnd = true
                root.sendRequested(msg)
                aiInput.text = ""
              }
              event.accepted = true
            }
          }
        }
      }
    }
  }

  Component {
    id: userComp
    Rectangle {
      implicitHeight: userCol.implicitHeight + Style.spacing.sm * 2
      color: Util.alpha(root.accent, 0.11)
      radius: Math.min(Style.cornerRadius, Style.space(6))

      Column {
        id: userCol
        anchors.left: parent.left
        anchors.right: parent.right
        anchors.top: parent.top
        anchors.margins: Style.spacing.sm
        spacing: Style.spacing.xxs

        Text {
          textFormat: Text.PlainText
          text: root.strings ? root.strings.t("ai.userLabel") : "You"
          color: root.accent
          font.family: root.fontFamily
          font.pixelSize: Style.font.caption
          font.bold: true
        }

        Text {
          width: parent.width
          textFormat: Text.PlainText
          text: itemText
          color: root.foreground
          font.family: root.fontFamily
          font.pixelSize: Style.font.body
          lineHeight: 1.35
          wrapMode: Text.Wrap
        }
      }
    }
  }

  Component {
    id: stepComp
    Row {
      width: transcriptList.width
      height: Math.max(stepLabel.implicitHeight, Style.space(18))
      spacing: Style.spacing.sm

      Text {
        textFormat: Text.PlainText
        text: itemStatus === "running" ? "◌"
          : itemStatus === "done" ? "✓"
          : "✕"
        color: itemStatus === "failed" || itemStatus === "denied"
          ? root.urgent
          : (itemStatus === "done" ? root.accent : root.foreground)
        font.family: root.fontFamily
        font.pixelSize: Style.font.caption
        anchors.verticalCenter: parent.verticalCenter
      }

      Text {
        id: stepKindText
        textFormat: Text.PlainText
        text: root.strings ? root.strings.t("step.kind." + itemKind) : itemKind
        color: root.secondaryText
        font.family: root.fontFamily
        font.pixelSize: Style.font.caption
        font.bold: true
        anchors.verticalCenter: parent.verticalCenter
      }

      Text {
        id: stepLabel
        width: Math.max(0, parent.width - stepKindText.implicitWidth - stepStatusText.implicitWidth - Style.spacing.sm * 3 - Style.space(14))
        textFormat: Text.PlainText
        text: Logic.stepLine(itemDetail)
        color: root.secondaryText
        font.family: Style.font.family
        font.pixelSize: Style.font.caption
        elide: Text.ElideRight
        maximumLineCount: 1
        anchors.verticalCenter: parent.verticalCenter
      }

      Text {
        id: stepStatusText
        textFormat: Text.PlainText
        text: root.strings ? root.strings.t("step.status." + itemStatus) : itemStatus
        color: itemStatus === "failed" || itemStatus === "denied" ? root.urgent : root.secondaryText
        font.family: root.fontFamily
        font.pixelSize: Style.font.caption
        anchors.verticalCenter: parent.verticalCenter
      }
    }
  }

  Component {
    id: noticeComp
    Text {
      width: transcriptList.width
      textFormat: Text.PlainText
      text: itemText
      color: root.secondaryText
      font.family: root.fontFamily
      font.pixelSize: Style.font.caption
      wrapMode: Text.Wrap
    }
  }

  Component {
    id: assistantComp
    Text {
      textFormat: Text.MarkdownText
      text: Logic.sanitizeMarkdown(itemText, String(root.accent))
      color: root.foreground
      font.family: root.fontFamily
      font.pixelSize: Style.font.body
      lineHeight: 1.35
      wrapMode: Text.Wrap
      onLinkActivated: function(link) {
        if (Logic.isSafeExternalUrl(link)) Qt.openUrlExternally(link)
      }
      onLinkHovered: function(link) {
        root.hoveredLink = Logic.isSafeExternalUrl(link) ? link : ""
      }
    }
  }
}
