.pragma library

var PROTO_VERSION = 1
var MAX_LINE_BYTES = 256 * 1024
var MAX_TITLE_LEN = 512
var MAX_SUBTITLE_LEN = 1024
var MAX_DETAIL_LEN = 64 * 1024
var MAX_REASON_LEN = 1024
var MAX_MARKDOWN_LEN = 128 * 1024
var MAX_ITEMS = 50
var MAX_ENTRIES = 200
var MAX_PENDING = 20
var MAX_DRIVES = 32

var VALID_AGENTS = { claude: true, codex: true }
var VALID_KINDS = { file: true, folder: true, app: true }
var VALID_ACTIONS = {
  "open": true,
  "reveal": true,
  "copy-path": true,
  "copy-file": true,
  "terminal": true
}
var VALID_AI_STATES = {
  idle: true,
  starting: true,
  ready: true,
  working: true,
  waiting: true,
  failed: true
}
var VALID_STEP_KINDS = {
  read: true,
  search: true,
  web: true,
  command: true,
  edit: true,
  other: true
}
var VALID_STEP_STATUS = {
  running: true,
  done: true,
  failed: true,
  denied: true
}
var VALID_DRIVE_STATES = {
  ready: true,
  scanning: true,
  failed: true
}

function isPlainObject(v) {
  return v !== null && typeof v === "object" && !Array.isArray(v)
}

function escapeControlCharsVisibly(val) {
  if (typeof val !== "string") return ""
  return val.replace(/[\u0000-\u0008\u000B-\u001F\u007F-\u009F\u200B-\u200F\u202A-\u202E\u2060-\u2069\uFEFF]/g, function(ch) {
    var hex = ch.charCodeAt(0).toString(16).toUpperCase()
    while (hex.length < 4) hex = "0" + hex
    return "\\u{" + hex + "}"
  })
}
function sanitizePlainText(val, maxLen) {
  if (typeof val !== "string" && typeof val !== "number") return ""
  var s = String(val)
  // Strip NUL and bidi override/isolate controls that can spoof filenames or UI direction
  s = s.replace(/[\u0000\u202A-\u202E\u2066-\u2069]/g, "")
  var limit = maxLen > 0 ? maxLen : MAX_TITLE_LEN
  if (s.length > limit) s = s.slice(0, limit)
  return s
}

function clampNonNegInt(val, fallback) {
  var n = Number(val)
  if (!isFinite(n) || n < 0) return fallback !== undefined ? fallback : 0
  return Math.floor(n)
}

function optInt(val) {
  if (val === null || val === undefined) return null
  var n = Number(val)
  if (!isFinite(n)) return null
  return Math.floor(n)
}

function validAgent(val) {
  return typeof val === "string" && VALID_AGENTS[val] ? val : null
}

function validateItem(raw) {
  if (!isPlainObject(raw)) return null
  var id = sanitizePlainText(raw.id, 256)
  if (!id) return null
  var kind = typeof raw.kind === "string" && VALID_KINDS[raw.kind] ? raw.kind : "file"
  var title = sanitizePlainText(raw.title, MAX_TITLE_LEN)
  var subtitle = sanitizePlainText(raw.subtitle, MAX_SUBTITLE_LEN)
  var icon = (typeof raw.icon === "string" && raw.icon.length > 0)
    ? sanitizePlainText(raw.icon, 512)
    : ""

  var matches = []
  if (Array.isArray(raw.matches)) {
    for (var i = 0; i < raw.matches.length && matches.length < 64; i++) {
      var pair = raw.matches[i]
      if (Array.isArray(pair) && pair.length >= 2) {
        var st = clampNonNegInt(pair[0], -1)
        var ln = clampNonNegInt(pair[1], 0)
        if (st >= 0 && ln > 0) matches.push([st, ln])
      }
    }
  }

  var actions = []
  if (Array.isArray(raw.actions)) {
    for (var j = 0; j < raw.actions.length && actions.length < 8; j++) {
      var act = raw.actions[j]
      if (typeof act === "string" && VALID_ACTIONS[act]) actions.push(act)
    }
  }

  var drive = (typeof raw.drive === "string" && raw.drive.length > 0)
    ? sanitizePlainText(raw.drive, 128)
    : ""

  return {
    id: id,
    kind: kind,
    title: title,
    subtitle: subtitle,
    icon: icon,
    matches: matches,
    actions: actions,
    size: optInt(raw.size),
    modified: optInt(raw.modified),
    drive: drive
  }
}

function validateStep(raw) {
  if (!isPlainObject(raw)) return null
  var id = sanitizePlainText(raw.id, 128)
  if (!id) return null
  return {
    id: id,
    kind: typeof raw.kind === "string" && VALID_STEP_KINDS[raw.kind] ? raw.kind : "other",
    detail: sanitizePlainText(raw.detail, MAX_SUBTITLE_LEN),
    status: typeof raw.status === "string" && VALID_STEP_STATUS[raw.status] ? raw.status : "running"
  }
}

function validateConfirm(raw) {
  if (!isPlainObject(raw)) return null
  var request = sanitizePlainText(raw.request, 128)
  if (!request) return null

  var detailUnshowable = typeof raw.detail !== "string" || raw.detail.length > MAX_DETAIL_LEN
  var detail = detailUnshowable ? "" : escapeControlCharsVisibly(raw.detail)

  var reason = ""
  var reasonTruncated = false
  if (raw.reason !== null && raw.reason !== undefined && raw.reason !== "") {
    if (typeof raw.reason !== "string") {
      reasonTruncated = true
    } else {
      var escapedReason = escapeControlCharsVisibly(raw.reason)
      if (escapedReason.length > MAX_REASON_LEN) {
        reason = escapedReason.slice(0, MAX_REASON_LEN)
        reasonTruncated = true
      } else {
        reason = escapedReason
      }
    }
  }

  return {
    request: request,
    kind: typeof raw.kind === "string" && VALID_STEP_KINDS[raw.kind] ? raw.kind : "other",
    detail: detail,
    detailUnshowable: detailUnshowable,
    reason: reason,
    reasonTruncated: reasonTruncated,
    danger: raw.danger === true
  }
}

function validateEntry(raw) {
  if (!isPlainObject(raw) || typeof raw.type !== "string") return null
  if (raw.type === "user") {
    return { type: "user", text: sanitizePlainText(raw.text, MAX_MARKDOWN_LEN) }
  }
  if (raw.type === "assistant") {
    return { type: "assistant", text: sanitizePlainText(raw.text, MAX_MARKDOWN_LEN) }
  }
  if (raw.type === "step") {
    var step = validateStep(raw)
    if (!step) return null
    return {
      type: "step",
      id: step.id,
      kind: step.kind,
      detail: step.detail,
      status: step.status
    }
  }
  if (raw.type === "notice") {
    var code = sanitizePlainText(raw.code, 64)
    if (!code) return null
    var values = []
    if (Array.isArray(raw.values)) {
      for (var n = 0; n < raw.values.length && values.length < 8; n++) {
        values.push(sanitizePlainText(raw.values[n], 4000))
      }
    }
    return { type: "notice", code: code, values: values }
  }
  return null
}

function validChoice(val) {
  return val === "auto" || val === "light" || val === "standard" || val === "strong" || val === "fixed" ? val : null
}

function validTier(val) {
  return val === "light" || val === "standard" || val === "strong" ? val : null
}

function nextChoice(choice) {
  if (choice === "auto") return "light"
  if (choice === "light") return "standard"
  if (choice === "standard") return "strong"
  return "auto"
}

// A question about a project, or null. The answer names its request.
function validateProject(raw) {
  if (!raw || typeof raw !== "object") return null
  var request = sanitizePlainText(raw.request, 128)
  var text = sanitizePlainText(raw.text, MAX_MARKDOWN_LEN)
  return request && text ? { request: request, text: text } : null
}

// One line for a step: "Bash\ncommand: ls -l\ndescription: List" is "ls -l · description: List".
function stepLine(detail) {
  var lines = String(detail || "").slice(0, 2000).split("\n").map(function(l) { return l.trim() })
  lines = lines.filter(function(l) { return l.length > 0 })
  if (lines.length > 1) lines.shift()
  // The path says more about a written file than its text does.
  var path = lines.filter(function(l) { return /^(file_path|notebook_path): /.test(l) })
  if (path.length === 1) lines = path
  if (lines.length > 0) lines[0] = lines[0].replace(/^(command|file_path|notebook_path|pattern|url|query): /, "")
  return lines.join(" · ").slice(0, 300)
}

function noticeText(strings, code, values) {
  if (!strings) return String(code || "")
  var key = "notice." + String(code || "")
  var text = strings.t(key)
  if (!text || text === key) text = String(code || "")
  var vals = Array.isArray(values) ? values : []
  for (var i = 0; i < vals.length; i++) {
    text = text.arg(vals[i])
  }
  return text
}

function validateDrive(raw) {
  if (!isPlainObject(raw)) return null
  return {
    root: sanitizePlainText(raw.root, 512),
    label: sanitizePlainText(raw.label, 128),
    external: raw.external === true,
    state: typeof raw.state === "string" && VALID_DRIVE_STATES[raw.state] ? raw.state : "ready",
    files: clampNonNegInt(raw.files, 0),
    scanned: optInt(raw.scanned)
  }
}

function ideCommand(text, integrations) {
  var match = /^([a-z][a-z0-9-]*)(?:\s+([\s\S]*))?$/i.exec(String(text || "").trim())
  if (!match) return null
  var command = match[1].toLowerCase()
  for (var i = 0; i < integrations.length; i++) {
    if (integrations[i].command === command) {
      return { command: command, name: integrations[i].name, task: match[2] || "" }
    }
  }
  return null
}

function parseServerEvent(line) {
  if (typeof line !== "string") return null
  var trimmed = line.replace(/^\s+|\s+$/g, "")
  if (!trimmed || trimmed.length > MAX_LINE_BYTES) return null
  var obj
  try {
    obj = JSON.parse(trimmed)
  } catch (e) {
    return null
  }
  if (!isPlainObject(obj) || typeof obj.ev !== "string") return null

  var ev = obj.ev
  if (ev === "hello") {
    var agents = []
    if (Array.isArray(obj.agents)) {
      for (var i = 0; i < obj.agents.length && agents.length < 4; i++) {
        var a = validAgent(obj.agents[i])
        if (a && agents.indexOf(a) === -1) agents.push(a)
      }
    }
    return {
      ev: "hello",
      v: clampNonNegInt(obj.v, 0),
      version: sanitizePlainText(obj.version, 64),
      agents: agents,
      agent: validAgent(obj.agent),
      integrations: Array.isArray(obj.integrations) ? obj.integrations.slice(0, 20).filter(function(ide) {
        return isPlainObject(ide) && typeof ide.command === "string" && /^[a-z][a-z0-9-]{0,31}$/.test(ide.command)
      }).map(function(ide) {
        return { command: ide.command, name: sanitizePlainText(ide.name, 64) || ide.command }
      }) : []
    }
  }

  if (ev === "ide.results") {
    var states = ["ready", "closed", "needs_project", "unavailable"]
    var sessions = []
    if (Array.isArray(obj.sessions)) {
      for (var k = 0; k < obj.sessions.length && k < 5; k++) {
        var row = obj.sessions[k]
        if (isPlainObject(row) && (row.state === "needs_input" || row.state === "active")) {
          sessions.push({
            item: k,
            title: sanitizePlainText(row.title, MAX_TITLE_LEN),
            project: sanitizePlainText(row.project, 80),
            state: row.state
          })
        }
      }
    }
    return {
      ev: "ide.results",
      id: clampNonNegInt(obj.id, -1),
      state: states.indexOf(obj.state) >= 0 ? obj.state : "unavailable",
      sessions: sessions
    }
  }

  if (ev === "results") {
    var items = []
    if (Array.isArray(obj.items)) {
      for (var j = 0; j < obj.items.length && items.length < MAX_ITEMS; j++) {
        var it = validateItem(obj.items[j])
        if (it) items.push(it)
      }
    }
    return {
      ev: "results",
      id: clampNonNegInt(obj.id, 0),
      items: items,
      micros: clampNonNegInt(obj.micros, 0),
      indexing: obj.indexing === true
    }
  }

  if (ev === "acted") {
    return {
      ev: "acted",
      id: clampNonNegInt(obj.id, 0),
      ok: obj.ok === true,
      error: typeof obj.error === "string" ? sanitizePlainText(obj.error, MAX_SUBTITLE_LEN) : ""
    }
  }

  if (ev === "status") {
    var drives = []
    if (Array.isArray(obj.drives)) {
      for (var d = 0; d < obj.drives.length && drives.length < MAX_DRIVES; d++) {
        var dr = validateDrive(obj.drives[d])
        if (dr) drives.push(dr)
      }
    }
    return {
      ev: "status",
      drives: drives,
      memory: clampNonNegInt(obj.memory, 0)
    }
  }

  if (ev === "error") {
    return {
      ev: "error",
      message: sanitizePlainText(obj.message, MAX_SUBTITLE_LEN)
    }
  }

  if (ev === "ai.state") {
    return {
      ev: "ai.state",
      state: typeof obj.state === "string" && VALID_AI_STATES[obj.state] ? obj.state : "idle",
      agent: validAgent(obj.agent),
      error: typeof obj.error === "string" ? sanitizePlainText(obj.error, MAX_SUBTITLE_LEN) : "",
      model: typeof obj.model === "string" ? sanitizePlainText(obj.model, 64) : "",
      tier: validTier(obj.tier),
      choice: validChoice(obj.choice)
    }
  }

  if (ev === "ai.snapshot") {
    var entries = []
    if (Array.isArray(obj.entries)) {
      for (var eIdx = 0; eIdx < obj.entries.length && entries.length < MAX_ENTRIES; eIdx++) {
        var en = validateEntry(obj.entries[eIdx])
        if (en) entries.push(en)
      }
    }
    var pending = []
    if (Array.isArray(obj.pending)) {
      for (var pIdx = 0; pIdx < obj.pending.length && pending.length < MAX_PENDING; pIdx++) {
        var cf = validateConfirm(obj.pending[pIdx])
        if (cf) pending.push(cf)
      }
    }
    return {
      ev: "ai.snapshot",
      agent: validAgent(obj.agent),
      state: typeof obj.state === "string" && VALID_AI_STATES[obj.state] ? obj.state : "idle",
      entries: entries,
      pending: pending,
      model: typeof obj.model === "string" ? sanitizePlainText(obj.model, 64) : "",
      tier: validTier(obj.tier),
      choice: validChoice(obj.choice),
      project: validateProject(obj.project)
    }
  }

  if (ev === "ai.text") {
    return {
      ev: "ai.text",
      delta: sanitizePlainText(obj.delta, MAX_MARKDOWN_LEN)
    }
  }

  if (ev === "ai.step") {
    var st = validateStep(obj)
    if (!st) return null
    st.ev = "ai.step"
    return st
  }

  if (ev === "ai.confirm") {
    var cfm = validateConfirm(obj)
    if (!cfm) return null
    cfm.ev = "ai.confirm"
    return cfm
  }

  if (ev === "ai.resolved") {
    var reqId = sanitizePlainText(obj.request, 128)
    if (!reqId) return null
    return {
      ev: "ai.resolved",
      request: reqId,
      allow: obj.allow === true
    }
  }

  if (ev === "ai.done") {
    return {
      ev: "ai.done",
      stopped: obj.stopped === true
    }
  }

  if (ev === "ai.notice") {
    var notice = validateEntry({ type: "notice", code: obj.code, values: obj.values })
    if (!notice) return null
    notice.ev = "ai.notice"
    return notice
  }

  if (ev === "ai.project") {
    var project = validateProject(obj)
    if (!project) return null
    project.ev = "ai.project"
    return project
  }

  return null
}

function escapeHtml(text) {
  return String(text || "")
    .replace(/&/g, "&amp;")
    .replace(/</g, "&lt;")
    .replace(/>/g, "&gt;")
    .replace(/"/g, "&quot;")
    .replace(/'/g, "&#39;")
}

function splitMatchRuns(title, matches) {
  var s = String(title || "")
  if (!s) return []
  if (!Array.isArray(matches) || matches.length === 0) {
    return [{ text: s, matched: false }]
  }

  var ranges = []
  for (var i = 0; i < matches.length; i++) {
    var m = matches[i]
    if (!Array.isArray(m) || m.length < 2) continue
    var start = Math.max(0, Math.min(s.length, Math.floor(Number(m[0]) || 0)))
    var len = Math.max(0, Math.floor(Number(m[1]) || 0))
    var end = Math.min(s.length, start + len)
    if (end > start) ranges.push([start, end])
  }

  if (ranges.length === 0) return [{ text: s, matched: false }]

  ranges.sort(function(a, b) {
    return a[0] !== b[0] ? a[0] - b[0] : a[1] - b[1]
  })

  var merged = [ranges[0]]
  for (var j = 1; j < ranges.length; j++) {
    var prev = merged[merged.length - 1]
    var cur = ranges[j]
    if (cur[0] <= prev[1]) {
      if (cur[1] > prev[1]) prev[1] = cur[1]
    } else {
      merged.push(cur)
    }
  }

  var runs = []
  var pos = 0
  for (var k = 0; k < merged.length; k++) {
    var r = merged[k]
    if (r[0] > pos) runs.push({ text: s.slice(pos, r[0]), matched: false })
    runs.push({ text: s.slice(r[0], r[1]), matched: true })
    pos = r[1]
  }
  if (pos < s.length) runs.push({ text: s.slice(pos), matched: false })
  return runs
}

function formatHighlightedTitle(title, matches, accentHex) {
  var runs = splitMatchRuns(title, matches)
  var color = String(accentHex || "#ffffff")
  var out = ""
  for (var i = 0; i < runs.length; i++) {
    var escaped = escapeHtml(runs[i].text)
    if (runs[i].matched) {
      out += "<b><font color=\"" + escapeHtml(color) + "\">" + escaped + "</font></b>"
    } else {
      out += escaped
    }
  }
  return out
}

function isSafeExternalUrl(url) {
  var s = String(url || "").replace(/^\s+|\s+$/g, "")
  return /^https?:\/\/[^\s<>"]+$/i.test(s)
}

// Text.MarkdownText fetches remote images, which would let an answer send data out. Tags and
// images need `<` + letter and `![` side by side, so an invisible space between them disarms both
// everywhere, code included, without having to parse Markdown the way Qt does.
function disarmMarkdown(s) {
  return s.replace(/<(?=[a-zA-Z\/!?])/g, "<\u200B").replace(/!(?=\[)/g, "!\u200B")
}

function sanitizeMarkdownProse(chunk, linkColor) {
  var s = chunk
  s = s.replace(/<(https?:\/\/[^\s>]+)>/gi, function(_, url) { return "[" + url + "](" + url + ")" })
  s = s.replace(/\[([^\[\]]+)\]\(([^()\s]+(?:\([^()\s]*\))?[^()\s]*)[^()]*\)/g, function(_, label, url) {
    if (!isSafeExternalUrl(url)) return label
    var shown = disarmMarkdown(label)
    // Qt ignores linkColor for Markdown.
    if (/^#[0-9a-f]{6}$/i.test(linkColor || "")) shown = "\u0001" + shown + "\u0002"
    return "[" + shown + "](" + url + ")"
  })
  return s
}

function sanitizeMarkdown(raw, linkColor) {
  var s = sanitizePlainText(raw, MAX_MARKDOWN_LEN).replace(/[\u0001\u0002]/g, "")
  if (!s) return ""
  var parts = s.split(/(```[\s\S]*?```|`[^`\n]+`)/g)
  for (var i = 0; i < parts.length; i += 2) parts[i] = sanitizeMarkdownProse(parts[i], linkColor)
  return disarmMarkdown(parts.join(""))
    .replace(/\u0001/g, "<font color=\"" + linkColor + "\">")
    .replace(/\u0002/g, "</font>")
}

function glyphForItem(kind, title) {
  if (kind === "folder") return "\u{F024B}"
  if (kind === "app") return "\u{F003B}"

  var name = String(title || "").toLowerCase()
  var dot = name.lastIndexOf(".")
  var ext = dot >= 0 ? name.slice(dot + 1) : ""

  if (/^(rs|py|js|mjs|ts|tsx|jsx|qml|c|cc|cpp|h|hpp|go|sh|bash|zsh|fish|rb|java|lua|php|vim|zig)$/.test(ext)) {
    return "\u{F0174}"
  }
  if (/^(md|txt|org|rst|pdf|doc|docx|odt|rtf|tex)$/.test(ext)) {
    return "\u{F0219}"
  }
  if (/^(json|toml|yaml|yml|xml|ini|conf|cfg|csv|tsv|sql|env)$/.test(ext)) {
    return "\u{F0626}"
  }
  if (/^(png|jpg|jpeg|gif|webp|svg|bmp|ico|avif|tiff)$/.test(ext)) {
    return "\u{F021F}"
  }
  if (/^(mp3|flac|wav|ogg|m4a|opus|aac)$/.test(ext)) {
    return "\u{F0223}"
  }
  if (/^(mp4|mkv|webm|mov|avi|m4v)$/.test(ext)) {
    return "\u{F022B}"
  }
  if (/^(zip|tar|gz|xz|bz2|zst|7z|rar)$/.test(ext)) {
    return "\u{F107A}"
  }
  return "\u{F0214}"
}

function relativeDateInfo(unixSeconds, nowMs) {
  if (unixSeconds === null || unixSeconds === undefined) return { kind: "none", days: 0 }
  var d = new Date(Number(unixSeconds) * 1000)
  if (isNaN(d.getTime())) return { kind: "none", days: 0 }
  var now = new Date(nowMs !== undefined ? nowMs : Date.now())
  var dayTarget = new Date(d.getFullYear(), d.getMonth(), d.getDate())
  var dayNow = new Date(now.getFullYear(), now.getMonth(), now.getDate())
  var days = Math.round((dayNow.getTime() - dayTarget.getTime()) / 86400000)
  if (days === 0) return { kind: "today", days: 0 }
  if (days === 1) return { kind: "yesterday", days: 1 }
  if (days >= 2 && days <= 7) return { kind: "days", days: days }
  return { kind: "absolute", days: days }
}

function nextBackoffMs(attempt) {
  var n = Math.max(0, Math.floor(Number(attempt) || 0))
  var ms = 300 * Math.pow(2, Math.min(n, 6))
  return Math.min(10000, ms)
}

var CONVERSATION_KEEP_MS = 10 * 60 * 1000

// An unfinished conversation is never old: it can hold a question that waits for an answer.
function conversationIsOld(entries, unfinished, lastActivityMs, nowMs) {
  return entries > 0 && !unfinished && nowMs - lastActivityMs > CONVERSATION_KEEP_MS
}

if (typeof module !== "undefined" && module.exports) {
  module.exports = {
    conversationIsOld: conversationIsOld,
    ideCommand: ideCommand,
    nextChoice: nextChoice,
    noticeText: noticeText,
    validateProject: validateProject,
    stepLine: stepLine,
    PROTO_VERSION: PROTO_VERSION,
    MAX_DETAIL_LEN: MAX_DETAIL_LEN,
    MAX_REASON_LEN: MAX_REASON_LEN,
    sanitizePlainText: sanitizePlainText,
    escapeControlCharsVisibly: escapeControlCharsVisibly,
    parseServerEvent: parseServerEvent,
    escapeHtml: escapeHtml,
    splitMatchRuns: splitMatchRuns,
    formatHighlightedTitle: formatHighlightedTitle,
    isSafeExternalUrl: isSafeExternalUrl,
    sanitizeMarkdown: sanitizeMarkdown,
    glyphForItem: glyphForItem,
    relativeDateInfo: relativeDateInfo,
    nextBackoffMs: nextBackoffMs
  }
}
