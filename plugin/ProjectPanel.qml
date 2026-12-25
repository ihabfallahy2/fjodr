import QtQuick
import QtQuick.Controls
import qs.Commons
import qs.Commons as Commons
import qs.Ui

BorderSurface {
  id: root

  property string projectText: ""
  property var strings: null
  property color foreground: Commons.Color.menu.text
  property color accent: Commons.Color.accent
  property color secondaryText: Util.mix(Commons.Color.menu.background, foreground, 0.76)
  property string fontFamily: Style.font.menuFamily

  property bool guardActive: true
  property int focusedButton: 0 // 0 = Answer here, 1 = Open in T3 Code
  property bool answered: false

  signal decided(string answer)
  signal dismissed()

  color: Util.alpha(foreground, 0.06)
  borderSpec: Border.localOrSurfaceSpec(
    "menu",
    "border",
    Util.alpha(foreground, 0.35),
    Commons.Color.menu.border,
    Math.max(1, Style.space(1))
  )
  radius: Style.cornerRadius
  padding: Style.spacing.md

  implicitHeight: contentCol.implicitHeight + contentTopInset + contentBottomInset

  function restartGuard() {
    guardActive = true
    focusedButton = 0
    answered = false
    guardTimer.restart()
    Qt.callLater(function() {
      hereBtn.forceActiveFocus()
    })
  }

  function submit(answer) {
    if (guardActive || answered) return
    answered = true
    decided(answer)
  }

  onVisibleChanged: {
    if (visible) restartGuard()
  }

  Timer {
    id: guardTimer
    interval: 500
    repeat: false
    onTriggered: root.guardActive = false
  }

  Keys.priority: Keys.BeforeItem
  Keys.onPressed: function(event) {
    if (root.guardActive) {
      event.accepted = true
      return
    }
    var rKey = Util.readingKey(event)
    if (rKey === Qt.Key_Left || rKey === Qt.Key_Right || event.key === Qt.Key_Tab || event.key === Qt.Key_Backtab) {
      root.focusedButton = root.focusedButton === 0 ? 1 : 0
      if (root.focusedButton === 0) hereBtn.forceActiveFocus()
      else t3Btn.forceActiveFocus()
      event.accepted = true
    } else if (event.key === Qt.Key_Return || event.key === Qt.Key_Enter) {
      if (event.isAutoRepeat) {
        event.accepted = true
        return
      }
      root.submit(root.focusedButton === 1 ? "t3" : "here")
      event.accepted = true
    } else if (event.key === Qt.Key_Escape) {
      if (event.isAutoRepeat) {
        event.accepted = true
        return
      }
      root.dismissed()
      event.accepted = true
    } else if (event.text.length > 0 && event.text.charCodeAt(0) >= 32) {
      // Someone is writing and has not seen the question: no key of a text may answer it.
      root.restartGuard()
      event.accepted = true
    }
  }

  Column {
    id: contentCol
    anchors.fill: parent
    anchors.topMargin: root.contentTopInset
    anchors.rightMargin: root.contentRightInset
    anchors.bottomMargin: root.contentBottomInset
    anchors.leftMargin: root.contentLeftInset
    spacing: Style.spacing.sm

    Text {
      width: parent.width
      textFormat: Text.PlainText
      text: root.strings ? root.strings.t("project.title") : "This looks like a project"
      color: root.foreground
      font.family: root.fontFamily
      font.pixelSize: Style.font.subtitle
      font.bold: true
    }

    Text {
      width: parent.width
      textFormat: Text.PlainText
      text: root.projectText
      color: root.secondaryText
      font.family: root.fontFamily
      font.pixelSize: Style.font.bodySmall
      wrapMode: Text.Wrap
      maximumLineCount: 4
      elide: Text.ElideRight
    }

    Row {
      width: parent.width
      spacing: Style.spacing.sm

      Button {
        id: hereBtn
        focusable: true
        bordered: true
        text: root.strings ? root.strings.t("project.here") : "Answer here"
        foreground: root.foreground
        accent: root.accent
        fontFamily: root.fontFamily
        onClicked: root.submit("here")
          Keys.forwardTo: [root]

        Rectangle {
          visible: hereBtn.activeFocus
          anchors { left: parent.left; right: parent.right; bottom: parent.bottom }
          height: 3
          color: hereBtn.accent
        }
      }

      Button {
        id: t3Btn
        focusable: true
        bordered: true
        text: root.strings ? root.strings.t("project.t3") : "Open in T3 Code"
        foreground: root.foreground
        accent: root.accent
        fontFamily: root.fontFamily
        onClicked: root.submit("t3")
          Keys.forwardTo: [root]

        Rectangle {
          visible: t3Btn.activeFocus
          anchors { left: parent.left; right: parent.right; bottom: parent.bottom }
          height: 3
          color: t3Btn.accent
        }
      }
    }
  }
}
