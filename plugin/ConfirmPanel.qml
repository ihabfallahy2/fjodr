import QtQuick
import QtQuick.Controls
import qs.Commons
import qs.Commons as Commons
import qs.Ui

BorderSurface {
  id: root

  property var confirmData: null
  property var strings: null
  property color foreground: Commons.Color.menu.text
  property color accent: Commons.Color.accent
  property color urgent: Commons.Color.urgent
  property color secondaryText: Util.mix(Commons.Color.menu.background, foreground, 0.76)
  property string fontFamily: Style.font.menuFamily

  property bool guardActive: true
  property bool scrolledToEnd: false
  // False until the new text has its final size: layout steps in between say nothing about reading it.
  property bool settled: false
  property int focusedButton: 0 // 0 = No, 1 = Yes
  property string answeredRequestId: ""

  signal decided(string requestId, bool allow)

  readonly property bool isDanger: !!(confirmData && confirmData.danger)
  readonly property bool unshowable: !!(confirmData && confirmData.detailUnshowable)
  readonly property bool yesEnabled: !guardActive && scrolledToEnd && !unshowable

  color: Util.alpha(isDanger ? urgent : foreground, 0.06)
  borderSpec: Border.localOrSurfaceSpec(
    "menu",
    "border",
    isDanger ? urgent : Util.alpha(foreground, 0.35),
    Commons.Color.menu.border,
    Math.max(1, Style.space(isDanger ? 2 : 1))
  )
  radius: Style.cornerRadius
  padding: Style.spacing.md

  implicitHeight: contentCol.implicitHeight + contentTopInset + contentBottomInset

  function restartGuard() {
    guardActive = true
    focusedButton = 0
    guardTimer.restart()
    Qt.callLater(function() {
      noBtn.forceActiveFocus()
    })
  }

  function resetForConfirm() {
    answeredRequestId = ""
    settled = false
    scrolledToEnd = false
    detailFlick.contentY = 0
    restartGuard()
    Qt.callLater(function() {
      detailFlick.contentY = 0
      noBtn.forceActiveFocus()
    })
  }

  function checkScrolledToEnd() {
    if (scrolledToEnd || !settled) return
    if (unshowable) return
    if (detailFlick.contentHeight <= detailFlick.height + 2) {
      scrolledToEnd = true
      return
    }
    if (detailFlick.contentY + detailFlick.height >= detailFlick.contentHeight - 4) {
      scrolledToEnd = true
    }
  }

  function submitDecision(allow) {
    if (!confirmData || guardActive) return
    if (answeredRequestId === confirmData.request) return
    if (allow && !yesEnabled) return
    answeredRequestId = confirmData.request
    decided(confirmData.request, allow)
  }

  onConfirmDataChanged: {
    if (confirmData) resetForConfirm()
  }

  onVisibleChanged: {
    if (visible && confirmData) restartGuard()
  }

  Timer {
    id: guardTimer
    interval: 500
    repeat: false
    onTriggered: {
      root.guardActive = false
      root.settled = true
      root.checkScrolledToEnd()
    }
  }

  Keys.priority: Keys.BeforeItem
  Keys.onPressed: function(event) {
    if (!root.confirmData) return
    if (root.guardActive) {
      event.accepted = true
      return
    }

    var rKey = Util.readingKey(event)
    if (rKey === Qt.Key_Left || rKey === Qt.Key_Right || event.key === Qt.Key_Tab || event.key === Qt.Key_Backtab) {
      if (root.yesEnabled) {
        root.focusedButton = root.focusedButton === 0 ? 1 : 0
        if (root.focusedButton === 0) noBtn.forceActiveFocus()
        else yesBtn.forceActiveFocus()
      } else {
        root.focusedButton = 0
        noBtn.forceActiveFocus()
      }
      event.accepted = true
    } else if (event.key === Qt.Key_Return || event.key === Qt.Key_Enter) {
      if (event.isAutoRepeat) {
        event.accepted = true
        return
      }
      var allow = root.focusedButton === 1 && root.yesEnabled
      root.submitDecision(allow)
      event.accepted = true
    } else if (event.key === Qt.Key_Escape) {
      if (event.isAutoRepeat) {
        event.accepted = true
        return
      }
      root.submitDecision(false)
      event.accepted = true
    } else if (event.key === Qt.Key_Down || event.key === Qt.Key_PageDown) {
      Util.clampContentY(detailFlick, detailFlick.contentY + Style.space(event.key === Qt.Key_PageDown ? 120 : 36))
      root.checkScrolledToEnd()
      event.accepted = true
    } else if (event.key === Qt.Key_Up || event.key === Qt.Key_PageUp) {
      Util.clampContentY(detailFlick, detailFlick.contentY - Style.space(event.key === Qt.Key_PageUp ? 120 : 36))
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

    Row {
      width: parent.width
      spacing: Style.spacing.sm

      Text {
        textFormat: Text.PlainText
        text: root.strings && root.confirmData
          ? root.strings.t("confirm.title").arg(root.strings.t("step.kind." + root.confirmData.kind))
          : ""
        color: root.isDanger ? root.urgent : root.foreground
        font.family: root.fontFamily
        font.pixelSize: Style.font.subtitle
        font.bold: true
        anchors.verticalCenter: parent.verticalCenter
      }

      Rectangle {
        visible: root.isDanger
        color: Util.alpha(root.urgent, 0.2)
        border.color: root.urgent
        border.width: 1
        radius: Math.min(Style.cornerRadius, Style.space(4))
        width: dangerText.implicitWidth + Style.spacing.md * 2
        height: dangerText.implicitHeight + Style.spacing.xxs * 2
        anchors.verticalCenter: parent.verticalCenter

        Text {
          id: dangerText
          anchors.centerIn: parent
          textFormat: Text.PlainText
          text: root.strings ? root.strings.t("confirm.danger") : "Danger"
          color: root.urgent
          font.family: root.fontFamily
          font.pixelSize: Style.font.caption
          font.bold: true
        }
      }
    }

    Rectangle {
      width: parent.width
      height: Math.min(Style.space(150), Math.max(Style.space(44), detailText.implicitHeight + Style.spacing.sm * 2))
      color: Util.alpha(Commons.Color.background, 0.55)
      border.color: Util.alpha(root.foreground, 0.25)
      border.width: 1
      radius: Math.min(Style.cornerRadius, Style.space(4))

      Flickable {
        id: detailFlick
        anchors.fill: parent
        anchors.margins: Style.spacing.sm
        clip: true
        contentWidth: width
        contentHeight: detailText.implicitHeight
        boundsBehavior: Flickable.StopAtBounds
        Accessible.role: Accessible.Pane
        Accessible.name: root.strings ? root.strings.t("a11y.confirmDetail") : "Details"

        onContentYChanged: root.checkScrolledToEnd()
        onHeightChanged: root.checkScrolledToEnd()
        onContentHeightChanged: root.checkScrolledToEnd()

        WheelHandler {
          acceptedDevices: PointerDevice.Mouse | PointerDevice.TouchPad
          target: null
          onWheel: function(event) {
            Util.wheelScroll(detailFlick, event, Style.space(36))
            root.checkScrolledToEnd()
          }
        }

        ScrollBar.vertical: ScrollBar { policy: ScrollBar.AsNeeded }

        Text {
          id: detailText
          width: detailFlick.width
          textFormat: Text.PlainText
          text: {
            if (!root.confirmData) return ""
            if (root.unshowable) return root.strings ? root.strings.t("confirm.cannotShow") : "Cannot be shown"
            return root.confirmData.detail
          }
          color: root.unshowable ? root.urgent : root.foreground
          font.family: Style.font.family
          font.pixelSize: Style.font.bodySmall
          wrapMode: Text.WrapAnywhere
        }
      }
    }

    Row {
      visible: !!(root.confirmData && (root.confirmData.reason || root.confirmData.reasonTruncated))
      width: parent.width
      spacing: Style.spacing.xs

      Text {
        id: reasonPrefix
        textFormat: Text.PlainText
        text: root.strings ? root.strings.t("confirm.reasonLabel") : ""
        color: root.secondaryText
        font.family: root.fontFamily
        font.pixelSize: Style.font.bodySmall
        font.bold: true
      }

      Text {
        width: parent.width - reasonPrefix.implicitWidth - Style.spacing.xs
        textFormat: Text.PlainText
        text: {
          if (!root.confirmData) return ""
          var r = root.confirmData.reason || ""
          if (root.confirmData.reasonTruncated && root.strings) {
            r += root.strings.t("confirm.reasonTruncated")
          }
          return r
        }
        color: root.foreground
        font.family: root.fontFamily
        font.pixelSize: Style.font.bodySmall
        wrapMode: Text.Wrap
      }
    }

    Row {
      width: parent.width
      spacing: Style.spacing.sm

      Text {
        visible: !root.scrolledToEnd && !root.unshowable
        width: parent.width - buttonsRow.implicitWidth - Style.spacing.sm
        textFormat: Text.PlainText
        text: root.strings ? root.strings.t("confirm.scrollHint") : ""
        color: root.secondaryText
        font.family: root.fontFamily
        font.pixelSize: Style.font.caption
        elide: Text.ElideRight
        anchors.verticalCenter: parent.verticalCenter
      }

      Item {
        visible: root.scrolledToEnd || root.unshowable
        width: Math.max(0, parent.width - buttonsRow.implicitWidth - Style.spacing.sm)
        height: 1
      }

      Row {
        id: buttonsRow
        spacing: Style.spacing.sm

        Button {
          id: noBtn
          focusable: true
          bordered: true
          text: root.strings ? root.strings.t("confirm.no") : "No"
          foreground: root.foreground
          accent: root.accent
          fontFamily: root.fontFamily
          onClicked: root.submitDecision(false)
          // The button would take Space as a click before this panel sees it.
          Keys.forwardTo: [root]

          // Themes can make the focus ring faint. Enter answers with this button, so show it clearly.
          Rectangle {
            visible: noBtn.activeFocus
            anchors { left: parent.left; right: parent.right; bottom: parent.bottom }
            height: 3
            color: noBtn.accent
          }
        }

        Button {
          id: yesBtn
          visible: !root.unshowable
          focusable: root.yesEnabled
          bordered: true
          enabled: root.yesEnabled
          opacity: root.yesEnabled ? 1.0 : 0.45
          text: root.strings ? root.strings.t("confirm.yes") : "Yes"
          foreground: root.isDanger ? root.urgent : root.foreground
          accent: root.isDanger ? root.urgent : root.accent
          fontFamily: root.fontFamily
          onClicked: root.submitDecision(true)
          Keys.forwardTo: [root]

          // Themes can make the focus ring faint. Enter answers with this button, so show it clearly.
          Rectangle {
            visible: yesBtn.activeFocus
            anchors { left: parent.left; right: parent.right; bottom: parent.bottom }
            height: 3
            color: yesBtn.accent
          }
        }
      }
    }
  }
}
