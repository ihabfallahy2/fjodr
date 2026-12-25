import QtQuick
import QtQuick.Controls
import qs.Commons
import qs.Commons as Commons
import qs.Ui
import "FjodrLogic.js" as Logic

Item {
  id: root

  property var strings: null
  property var entries: []
  property string aiState: "idle"
  property string aiError: ""
  property string currentAgent: ""
  property var agents: []
  property var attachedFile: null
  property color foreground: Commons.Color.menu.text
  property color accent: Commons.Color.accent
  property color urgent: Commons.Color.urgent
  property string fontFamily: Style.font.menuFamily

  property bool followEnd: true
  property string hoveredLink: ""
  property real maxTranscriptHeight: Style.space(300)
  property alias inputItem: aiInput

  signal sendRequested(string text)
  signal stopRequested()
  signal newConversationRequested()
  signal switchAgentRequested()
  signal detachFileRequested()
  signal backToSearchRequested()

  implicitHeight: layoutCol.implicitHeight

  function focusInput() {
    aiInput.forceActiveFocus()
  }

  function setDraftText(text) {
    aiInput.text = text
    aiInput.cursorPosition = aiInput.length
  }

  function scrollToEndIfFollowing() {
    if (!followEnd) return
    Qt.callLater(function() {
      if (root.followEnd) {
        Util.clampContentY(transcriptFlick, transcriptFlick.contentHeight - transcriptFlick.height)
      }
    })
  }

  onEntriesChanged: scrollToEndIfFollowing()

  Column {
    id: layoutCol
    anchors.left: parent.left
    anchors.right: parent.right
    spacing: Style.spacing.sm

    // Quiet status / agent header
    Row {
      width: parent.width
      spacing: Style.spacing.sm

      Feather {
        width: Style.space(16)
        height: Style.space(16)
        color: root.foreground
        accentColor: root.accent
        anchors.verticalCenter: parent.verticalCenter
      }

      Button {
        id: agentBtn
        visible: root.currentAgent !== "" || root.agents.length > 0
        bordered: true
        enabled: root.agents.length > 1
        text: root.currentAgent ? (root.currentAgent.charAt(0).toUpperCase() + root.currentAgent.slice(1)) : ""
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
          : root.foreground
        opacity: (root.aiError || root.aiState === "failed") ? 1.0 : 0.65
        font.family: root.fontFamily
        font.pixelSize: Style.font.caption
        elide: Text.ElideRight
        width: Math.max(0, parent.width - (agentBtn.visible ? agentBtn.implicitWidth : 0) - Style.space(24))
        anchors.verticalCenter: parent.verticalCenter
      }
    }

    // Transcript
    Rectangle {
      visible: root.entries.length > 0
      width: parent.width
      height: Math.min(root.maxTranscriptHeight, Math.max(Style.space(48), transcriptCol.implicitHeight + Style.spacing.md * 2))
      color: Util.alpha(root.foreground, 0.03)
      border.color: Util.alpha(root.foreground, 0.14)
      border.width: 1
      radius: Style.cornerRadius

      Flickable {
        id: transcriptFlick
        anchors.fill: parent
        anchors.margins: Style.spacing.md
        clip: true
        contentWidth: width
        contentHeight: transcriptCol.implicitHeight
        boundsBehavior: Flickable.StopAtBounds
        Accessible.role: Accessible.Pane
        Accessible.name: root.strings ? root.strings.t("a11y.aiTranscript") : "AI conversation"

        onContentYChanged: {
          if (contentHeight <= height) {
            root.followEnd = true
          } else {
            root.followEnd = (contentY + height >= contentHeight - 8)
          }
        }

        WheelHandler {
          acceptedDevices: PointerDevice.Mouse | PointerDevice.TouchPad
          target: null
          onWheel: function(event) {
            Util.wheelScroll(transcriptFlick, event, Style.space(42))
          }
        }

        ScrollBar.vertical: ScrollBar { policy: ScrollBar.AsNeeded }

        Column {
          id: transcriptCol
          width: transcriptFlick.width
          spacing: Style.spacing.sm

          Repeater {
            model: root.entries

            delegate: Item {
              required property var modelData
              width: transcriptCol.width
              implicitHeight: entryLoader.implicitHeight

              Loader {
                id: entryLoader
                width: parent.width
                sourceComponent: modelData.type === "user" ? userComp
                  : modelData.type === "step" ? stepComp
                  : assistantComp
                property var entryData: modelData
              }
            }
          }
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
      visible: root.attachedFile !== null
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

    // Multi-line AI composer
    BorderSurface {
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
          color: root.foreground
          opacity: 0.55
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
            } else if ((event.key === Qt.Key_Return || event.key === Qt.Key_Enter) && !(event.modifiers & Qt.ShiftModifier)) {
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
      color: Util.alpha(root.accent, 0.12)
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
          text: entryData.text
          color: root.foreground
          font.family: root.fontFamily
          font.pixelSize: Style.font.body
          wrapMode: Text.Wrap
        }
      }
    }
  }

  Component {
    id: stepComp
    Row {
      width: transcriptCol.width
      height: Math.max(stepLabel.implicitHeight, Style.space(18))
      spacing: Style.spacing.sm

      Text {
        textFormat: Text.PlainText
        text: entryData.status === "running" ? "◌"
          : entryData.status === "done" ? "✓"
          : "✕"
        color: entryData.status === "failed" || entryData.status === "denied"
          ? root.urgent
          : (entryData.status === "done" ? root.accent : root.foreground)
        opacity: entryData.status === "running" ? 0.85 : 1.0
        font.family: root.fontFamily
        font.pixelSize: Style.font.caption
        anchors.verticalCenter: parent.verticalCenter
      }

      Text {
        id: stepKindText
        textFormat: Text.PlainText
        text: root.strings ? root.strings.t("step.kind." + entryData.kind) : entryData.kind
        color: root.foreground
        opacity: 0.75
        font.family: root.fontFamily
        font.pixelSize: Style.font.caption
        font.bold: true
        anchors.verticalCenter: parent.verticalCenter
      }

      Text {
        id: stepLabel
        width: Math.max(0, parent.width - stepKindText.implicitWidth - stepStatusText.implicitWidth - Style.spacing.sm * 3 - Style.space(14))
        textFormat: Text.PlainText
        text: entryData.detail
        color: root.foreground
        opacity: 0.75
        font.family: Style.font.family
        font.pixelSize: Style.font.caption
        elide: Text.ElideMiddle
        anchors.verticalCenter: parent.verticalCenter
      }

      Text {
        id: stepStatusText
        textFormat: Text.PlainText
        text: root.strings ? root.strings.t("step.status." + entryData.status) : entryData.status
        color: entryData.status === "failed" || entryData.status === "denied" ? root.urgent : root.foreground
        opacity: 0.65
        font.family: root.fontFamily
        font.pixelSize: Style.font.caption
        anchors.verticalCenter: parent.verticalCenter
      }
    }
  }

  Component {
    id: assistantComp
    Text {
      textFormat: Text.MarkdownText
      text: Logic.sanitizeMarkdown(entryData.text)
      color: root.foreground
      linkColor: root.accent
      font.family: root.fontFamily
      font.pixelSize: Style.font.body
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
