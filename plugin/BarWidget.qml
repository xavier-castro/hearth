import QtQuick
import Quickshell
import Quickshell.Io
import qs.Commons
import qs.Commons as Commons
import qs.Ui

// A bar indicator for the Hearth background server. It follows the status
// file the server writes (no polling): the Material "server" glyph is dimmed
// while stopped and in the accent colour while running. Left click opens a
// small card with the address, uptime and a start/stop button; right click
// starts or stops the server directly.
BarWidget {
  id: root
  moduleName: "xavier.hearth"

  // Material "server", "play" and "stop" glyphs from Nerd Font.
  readonly property string serverGlyph: "\u{F048B}"
  readonly property string playGlyph: "\u{F040A}"
  readonly property string stopGlyph: "\u{F04DB}"

  // The state the server last wrote to its status file: "running" or "stopped".
  property string fileState: "stopped"
  // The action in flight ("start" or "stop"), empty otherwise. The widget shows
  // "starting" / "stopping" until the status file confirms the outcome.
  property string pendingAction: ""
  property int port: 47800
  property string url: "http://127.0.0.1:47800"
  property double startedAt: 0
  property string lastError: ""
  property bool popupOpen: false
  // Seconds since the epoch, refreshed once a second only while the card is open.
  property double nowSeconds: Date.now() / 1000
  property int settleTries: 0

  readonly property string stateHome: {
    var dir = Quickshell.env("XDG_STATE_HOME")
    if (!dir) dir = (Quickshell.env("HOME") || "") + "/.local/state"
    return dir
  }
  readonly property string statusPath: stateHome + "/hearth/status.json"

  readonly property string serverState: pendingAction === "start" ? "starting"
    : pendingAction === "stop" ? "stopping" : fileState
  readonly property bool running: serverState === "running"
  readonly property bool busy: actionProcess.running || pendingAction !== ""

  Commons.Translations { id: strings; directory: Qt.resolvedUrl("i18n") }

  function close() {
    popupOpen = false
  }

  function applyStatus(raw) {
    var data
    try {
      data = JSON.parse(raw)
    } catch (e) {
      return
    }
    if (!data || typeof data !== "object" || data.service !== "hearth") return
    port = Number(data.port) || 47800
    url = String(data.url || ("http://127.0.0.1:" + port))
    startedAt = typeof data.startedAt === "number" ? data.startedAt : 0
    var next = data.state === "running" ? "running" : "stopped"
    if (next !== fileState) fileState = next
    settle()
  }

  // Clears the in-flight action once the status file shows its outcome.
  function settle() {
    if (pendingAction === "") return
    var wanted = pendingAction === "start" ? "running" : "stopped"
    if (fileState === wanted) {
      pendingAction = ""
      settleTimer.stop()
      settleTries = 0
    }
  }

  function startServer() {
    if (busy) return
    lastError = ""
    pendingAction = "start"
    actionProcess.command = ["systemctl", "--user", "start", "hearth.service"]
    actionProcess.running = true
  }

  function stopServer() {
    if (busy) return
    lastError = ""
    pendingAction = "stop"
    actionProcess.command = ["systemctl", "--user", "stop", "hearth.service"]
    actionProcess.running = true
  }

  function toggle() {
    if (busy) return
    if (fileState === "running") stopServer()
    else startServer()
  }

  function stateLabel() {
    if (serverState === "running") return strings.t("state.running")
    if (serverState === "starting") return strings.t("state.starting")
    if (serverState === "stopping") return strings.t("state.stopping")
    return strings.t("state.stopped")
  }

  function actionLabel() {
    if (serverState === "starting") return strings.t("state.starting")
    if (serverState === "stopping") return strings.t("state.stopping")
    if (serverState === "running") return strings.t("action.stop")
    return strings.t("action.start")
  }

  function tooltipText() {
    if (serverState === "running") return strings.t("tooltip.running").arg(url)
    if (serverState === "starting") return strings.t("tooltip.starting")
    if (serverState === "stopping") return strings.t("tooltip.stopping")
    return strings.t("tooltip.stopped")
  }

  function uptimeLabel() {
    var seconds = Math.max(0, Math.floor(nowSeconds - startedAt))
    if (seconds < 60) return strings.tn("uptime.seconds", seconds).arg(Commons.I18n.formatNumber(seconds))
    if (seconds < 3600) {
      var minutes = Math.floor(seconds / 60)
      return strings.tn("uptime.minutes", minutes).arg(Commons.I18n.formatNumber(minutes))
    }
    var hours = Math.floor(seconds / 3600)
    var rest = Math.floor((seconds % 3600) / 60)
    return strings.t("uptime.hoursMinutes").arg(Commons.I18n.formatNumber(hours)).arg(Commons.I18n.formatNumber(rest))
  }

  FileView {
    id: statusFile
    path: root.statusPath
    watchChanges: true
    printErrors: false
    onFileChanged: reload()
    onLoaded: root.applyStatus(text())
    onLoadFailed: {
      // No status file yet: the server has not run here.
      if (root.pendingAction === "") root.fileState = "stopped"
    }
  }

  // Runs systemctl --user start|stop hearth.service. The server (or the unit's
  // ExecStopPost) writes the new state to the status file, which the FileView
  // above follows.
  Process {
    id: actionProcess
    running: false
    command: []
    stdout: StdioCollector { id: actionOut; waitForEnd: true }
    stderr: StdioCollector { id: actionErr; waitForEnd: true }
    onExited: function(exitCode) {
      if (exitCode !== 0) {
        var message = String(actionErr.text || actionOut.text || "").trim()
        root.lastError = message !== "" ? message.split("\n")[0] : strings.t("error.failed")
        root.pendingAction = ""
        settleTimer.stop()
        statusFile.reload()
        return
      }
      root.lastError = ""
      root.settleTries = 0
      settleTimer.start()
    }
  }

  // Looks at the status file again while an action settles. It only runs for a
  // few seconds after a click, never while the server sits still.
  Timer {
    id: settleTimer
    interval: 150
    repeat: true
    onTriggered: {
      if (root.pendingAction === "") { stop(); return }
      root.settleTries++
      statusFile.reload()
      root.settle()
      if (root.settleTries >= 20) {
        // systemctl exited 0 but the service never reached the wanted state
        // (for example the port was taken, so 'serve' died before writing).
        if (root.lastError === "") root.lastError = strings.t("error.failed")
        root.pendingAction = ""
        stop()
      }
    }
  }

  // Drives the uptime shown in the card; stopped while the card is closed.
  Timer {
    id: clockTimer
    interval: 1000
    repeat: true
    running: root.popupOpen && root.fileState === "running"
    triggeredOnStart: true
    onTriggered: root.nowSeconds = Date.now() / 1000
  }
  onPopupOpenChanged: if (popupOpen) nowSeconds = Date.now() / 1000

  implicitWidth: button.implicitWidth
  implicitHeight: button.implicitHeight

  WidgetButton {
    id: button
    anchors.fill: parent
    bar: root.bar
    text: root.serverGlyph
    active: root.serverState === "running"
    activeColor: Commons.Color.accent
    dimmed: root.serverState === "stopped"
    tooltipText: root.tooltipText()
    onPressed: function(mouseButton) {
      if (mouseButton === Qt.RightButton) root.toggle()
      else if (mouseButton === Qt.LeftButton) root.popupOpen = !root.popupOpen
    }
  }

  PopupCard {
    id: popup
    anchorItem: root
    bar: root.bar
    owner: root
    open: root.popupOpen
    contentWidth: popup.fittedContentWidth(Style.space(280))
    contentHeight: popup.fittedContentHeight(column.implicitHeight)

    Column {
      id: column
      width: parent.width
      spacing: Style.space(10)

      Row {
        spacing: Style.space(8)

        Text {
          textFormat: Text.PlainText
          text: root.serverGlyph
          color: Commons.Color.popups.text
          font.family: Style.font.family
          font.pixelSize: Style.font.title
          anchors.verticalCenter: parent.verticalCenter
        }

        Text {
          textFormat: Text.PlainText
          text: strings.t("popup.title")
          color: Commons.Color.popups.text
          font.family: Style.font.family
          font.pixelSize: Style.font.subtitle
          font.bold: true
          anchors.verticalCenter: parent.verticalCenter
        }
      }

      Row {
        spacing: Style.space(6)

        Rectangle {
          width: Style.space(8)
          height: width
          radius: width / 2
          color: root.running ? Commons.Color.accent : Qt.darker(Commons.Color.popups.text, 1.8)
          anchors.verticalCenter: parent.verticalCenter
        }

        Text {
          textFormat: Text.PlainText
          text: root.stateLabel()
          color: Commons.Color.popups.text
          font.family: Style.font.family
          font.pixelSize: Style.font.body
          anchors.verticalCenter: parent.verticalCenter
        }
      }

      Text {
        textFormat: Text.PlainText
        width: parent.width
        elide: Text.ElideRight
        text: root.url
        color: Qt.darker(Commons.Color.popups.text, 1.45)
        font.family: Style.font.family
        font.pixelSize: Style.font.bodySmall
      }

      Text {
        textFormat: Text.PlainText
        visible: root.fileState === "running"
        text: strings.t("popup.uptime").arg(root.uptimeLabel())
        color: Qt.darker(Commons.Color.popups.text, 1.45)
        font.family: Style.font.family
        font.pixelSize: Style.font.bodySmall
      }

      Text {
        textFormat: Text.PlainText
        visible: root.lastError !== ""
        width: parent.width
        wrapMode: Text.Wrap
        maximumLineCount: 3
        elide: Text.ElideRight
        text: root.lastError
        color: Commons.Color.urgent
        font.family: Style.font.family
        font.pixelSize: Style.font.bodySmall
      }

      Button {
        width: parent.width
        text: root.actionLabel()
        iconText: root.running ? root.stopGlyph : root.playGlyph
        bordered: true
        enabled: !root.busy
        foreground: Commons.Color.popups.text
        fontFamily: Style.font.family
        onClicked: root.toggle()
      }
    }
  }
}
