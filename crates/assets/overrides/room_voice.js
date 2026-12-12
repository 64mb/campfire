const { VoiceSession, text } = await import(RAILS_ASSET_URL("voice_session.js"))

function element(tag, text, attributes = {}) {
  const node = document.createElement(tag)
  if (text) node.textContent = text
  for (const [name, value] of Object.entries(attributes)) node.setAttribute(name, value)
  return node
}

function button(label, action) {
  const control = element("button", label, { type: "button", class: "btn" })
  control.addEventListener("click", action)
  return control
}

function currentUser() {
  return document.querySelector('meta[name="current-user-id"]')?.content
}

class RoomVoice extends VoiceSession {
  constructor() {
    super()
    this.panel = element("section", "", {
      id: "room-voice-panel",
      class: "room-voice-panel",
      "aria-labelledby": "room-voice-title",
      hidden: ""
    })
    this.title = element("h2", "", { id: "room-voice-title", tabindex: "-1" })
    this.status = element("p", "", { role: "status" })
    this.participants = element("ul", "", { "aria-label": text("Voice participants", "Участники звонка") })
    this.toggle = button(text("Voice", "Голос"), () => {
      if (this.call) {
        this.title.focus()
        return
      }
      this.open = !this.open
      this.render()
      if (this.open) this.title.focus()
    })
    this.toggle.classList.add("room-voice-toggle")
    this.toggle.setAttribute("aria-controls", this.panel.id)
    this.close = button(text("Close", "Закрыть"), () => {
      this.open = false
      this.noticeRoom = null
      this.notice = ""
      this.render()
      this.toggle.focus()
    })
    this.join = button(text("Join voice", "Войти в звонок"), () => this.joinRoom())
    this.leave = button(text("Leave voice", "Выйти из звонка"), () => this.leaveCall())
    this.mute = button(text("Mute microphone", "Выключить микрофон"), () => this.toggleMute())
    this.deafen = button(text("Deafen", "Выключить звук"), () => this.toggleDeafen())
    this.play = button(text("Play call audio", "Включить звук звонка"), () => this.playAll())
    this.manage = button(text("Enable voice", "Включить голосовой чат"), () => this.toggleRoom())
    const actions = element("div", "", { class: "room-voice-actions" })
    actions.append(this.join, this.mute, this.deafen, this.play, this.leave, this.manage, this.close)
    this.panel.append(this.title, this.status, this.participants, actions)
    this.panel.addEventListener("keydown", event => {
      if (event.key === "Escape" && this.open && !this.call) {
        event.preventDefault()
        this.close.click()
      }
    })

    document.addEventListener("turbo:before-cache", () => {
      this.audio.remove()
      this.panel.remove()
      this.toggle.remove()
    })
    document.addEventListener("turbo:load", () => this.mount())
    window.addEventListener("pageshow", () => this.mount())
    this.mount()
  }

  focusPanel() {
    this.title.focus()
  }

  mount() {
    const marker = document.querySelector("[data-room-voice-url]")
    const user = currentUser()
    if (this.user !== user) {
      this.stop()
      this.user = user
    }
    this.start()
    this.setRoom(marker ? { url: marker.dataset.roomVoiceUrl, name: marker.dataset.roomVoiceName } : null)
    if (!this.audio.isConnected) document.body.append(this.audio)
    if (!this.panel.isConnected) document.body.append(this.panel)
    if (marker) marker.before(this.toggle)
    else this.toggle.remove()
  }

  render() {
    const call = this.call
    const room = call?.room ?? this.noticeRoom ?? this.room
    const status = room?.status
    const canJoin = status?.enabled && status?.available
    const visibleStatus = this.room?.status
    this.toggle.hidden = !this.room ||
      (!call && !visibleStatus?.can_manage && !(visibleStatus?.enabled && visibleStatus.available))
    this.toggle.setAttribute("aria-expanded", String(this.open || Boolean(call)))
    this.toggle.textContent = call ? text("In voice", "В звонке") : text("Voice", "Голос")

    const show = Boolean(call || (room && this.open))
    this.panel.hidden = !show
    if (!show) return
    this.title.textContent = `${text("Voice", "Голос")} · ${room.name}`
    this.close.hidden = Boolean(call)
    this.join.hidden = Boolean(call || this.noticeRoom || !status?.enabled)
    this.join.disabled = !canJoin
    this.leave.hidden = !call
    this.mute.hidden = !call
    this.mute.setAttribute("aria-pressed", String(Boolean(call?.muted || call?.deafened)))
    this.mute.disabled = Boolean(call?.deafened)
    this.deafen.hidden = !call
    this.deafen.setAttribute("aria-pressed", String(Boolean(call?.deafened)))
    this.play.hidden = !call?.connection?.playBlocked
    this.manage.hidden = !status?.can_manage || Boolean(this.noticeRoom) || (Boolean(call) && this.room?.url !== room.url)
    this.manage.disabled = Boolean(room.managing) || (!status?.enabled && !status?.available)
    this.manage.textContent = status?.enabled ? text("Disable voice", "Выключить голосовой чат") : text("Enable voice", "Включить голосовой чат")

    const participants = status?.participants ?? []
    const state = call && {
      joining: text("Connecting…", "Подключение…"),
      reconnecting: text("Reconnecting…", "Переподключение…"),
      connected: call.deafened ? text("Deafened", "Звук выключен") : call.muted ? text("Microphone muted", "Микрофон выключен") : text("Microphone on", "Микрофон включен")
    }[call.phase]
    const message = this.notice || state || (!status?.available && text("Voice is unavailable.", "Голосовой чат недоступен.")) ||
      (!status.enabled && text("Voice is disabled for this room.", "В этой комнате голосовой чат выключен.")) ||
      (!participants.length && text("No participants", "Нет участников")) || ""
    if (this.status.textContent !== message) this.status.textContent = message
    const names = participants.map(person => String(person.user_id) === currentUser() ? `${person.name} (${text("you", "вы")})` : person.name)
    if (names.length !== this.participants.children.length ||
        names.some((name, index) => this.participants.children[index].textContent !== name)) {
      this.participants.replaceChildren(...names.map(name => element("li", name)))
    }
    this.participants.hidden = !names.length
  }
}

new RoomVoice()
