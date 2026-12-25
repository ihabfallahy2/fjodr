import QtQuick
import qs.Commons as Commons

// Brand feather symbol on a 64x64 grid, round caps and joins, no fill.
// Uses the compact stroke-6 geometry below 24 px and the detailed stroke-5
// geometry at 24 px and above.
Canvas {
  id: root

  property color color: Commons.Color.menu.text
  property color accentColor: Commons.Color.accent

  implicitWidth: 16
  implicitHeight: 16

  onColorChanged: requestPaint()
  onAccentColorChanged: requestPaint()
  onWidthChanged: requestPaint()
  onHeightChanged: requestPaint()
  Component.onCompleted: requestPaint()

  onPaint: {
    var ctx = getContext("2d")
    ctx.reset()
    if (width <= 0 || height <= 0) return

    var compact = Math.min(width, height) < 24
    ctx.scale(width / 64, height / 64)
    ctx.lineCap = "round"
    ctx.lineJoin = "round"
    ctx.lineWidth = compact ? 6 : 5

    // Vane in theme accent
    ctx.strokeStyle = root.accentColor
    ctx.beginPath()
    if (compact) {
      // M18 46V30L38 10H54V26L34 46Z
      ctx.moveTo(18, 46)
      ctx.lineTo(18, 30)
      ctx.lineTo(38, 10)
      ctx.lineTo(54, 10)
      ctx.lineTo(54, 26)
      ctx.lineTo(34, 46)
      ctx.closePath()
    } else {
      // M18 46V30L38 10H54V26L48 32H36M42 38L34 46H18
      ctx.moveTo(18, 46)
      ctx.lineTo(18, 30)
      ctx.lineTo(38, 10)
      ctx.lineTo(54, 10)
      ctx.lineTo(54, 26)
      ctx.lineTo(48, 32)
      ctx.lineTo(36, 32)
      ctx.moveTo(42, 38)
      ctx.lineTo(34, 46)
      ctx.lineTo(18, 46)
    }
    ctx.stroke()

    // Shaft in text colour
    ctx.strokeStyle = root.color
    ctx.beginPath()
    if (compact) {
      // M8 56L38 26
      ctx.moveTo(8, 56)
      ctx.lineTo(38, 26)
    } else {
      // M10 54L42 22
      ctx.moveTo(10, 54)
      ctx.lineTo(42, 22)
    }
    ctx.stroke()
  }
}
