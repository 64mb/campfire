const POLL_INTERVAL = 3000
const ICE_TIMEOUT = 10000
const CONNECT_TIMEOUT = 12000
const REQUEST_TIMEOUT = 8000
const RECONNECT_LIMIT = 3
const RECOVERY_TIMEOUT = 30000

function text(english, russian) {
  return document.documentElement.lang === "ru" ? russian : english
}

class VoiceHttpError extends Error {
  constructor(response) {
    super(`Voice request failed (${response.status})`)
    this.status = response.status
  }
}

async function request(url, method = "GET", data, { controller = new AbortController(), ...options } = {}) {
  const hasBody = data !== undefined
  const timeout = setTimeout(() => controller.abort(), REQUEST_TIMEOUT)
  try {
    const response = await fetch(url, {
      ...options,
      method,
      signal: controller.signal,
      credentials: "same-origin",
      mode: "same-origin",
      cache: "no-store",
      redirect: "error",
      headers: hasBody
        ? { Accept: "application/json", "Content-Type": "application/json" }
        : { Accept: "application/json" },
      body: hasBody ? JSON.stringify(data) : undefined
    })
    if (!response.ok) throw new VoiceHttpError(response)
    if (response.status !== 204) return await response.json()
  } finally {
    clearTimeout(timeout)
  }
}

function waitForIce(pc, signal) {
  return new Promise((resolve, reject) => {
    const timeout = setTimeout(() => {
      const hasCandidate = /^a=candidate:/m.test(pc.localDescription?.sdp ?? "")
      finish(hasCandidate ? undefined : new Error("ICE gathering timed out"))
    }, ICE_TIMEOUT)
    function finish(error) {
      clearTimeout(timeout)
      pc.removeEventListener("icegatheringstatechange", changed)
      signal.removeEventListener("abort", aborted)
      if (error) reject(error)
      else resolve()
    }
    function changed() {
      if (pc.iceGatheringState === "complete") finish()
    }
    function aborted() {
      finish(signal.reason)
    }
    pc.addEventListener("icegatheringstatechange", changed)
    signal.addEventListener("abort", aborted)
    if (signal.aborted) aborted()
    else changed()
  })
}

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

function accessRevoked(error) {
  return error instanceof VoiceHttpError && [401, 403, 404, 410].includes(error.status)
}

function voiceError(error) {
  if (error instanceof VoiceHttpError) {
    if (error.status === 409) return text("This voice room is full or the call is already open in another tab.", "Голосовая комната заполнена или звонок уже открыт в другой вкладке.")
    if (accessRevoked(error)) return text("You no longer have access to this voice room.", "У вас больше нет доступа к этой голосовой комнате.")
    if (error.status === 503) return text("Voice is temporarily unavailable.", "Голосовой чат временно недоступен.")
  }
  if (error.name === "NotAllowedError") return text("Allow microphone access in your browser and try again.", "Разрешите браузеру доступ к микрофону и попробуйте снова.")
  if (error.name === "NotFoundError") return text("Connect a microphone and try again.", "Подключите микрофон и попробуйте снова.")
  if (error.name === "NotReadableError") return text("The microphone is busy or unavailable.", "Микрофон занят или недоступен.")
  return text("Could not connect to voice. Try again.", "Не удалось подключиться к голосовому чату. Попробуйте снова.")
}

class RoomVoice {
  constructor() {
    this.room = null
    this.call = null
    this.open = false
    this.notice = ""
    this.audio = element("div", "", { hidden: "" })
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
      if (event.key === "Escape" && this.open) {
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
    document.addEventListener("visibilitychange", () => {
      if (!document.hidden) this.refresh()
    })
    window.addEventListener("online", () => {
      if (this.call?.phase === "reconnecting") this.scheduleReconnect(this.call, 0)
      this.refresh()
    })
    window.addEventListener("offline", () => {
      if (this.call?.phase === "connected") this.scheduleReconnect(this.call, POLL_INTERVAL)
    })
    window.addEventListener("pagehide", () => this.leaveCall("", false))
    window.addEventListener("pageshow", () => this.mount())
    setInterval(() => this.refresh(), POLL_INTERVAL)
    this.mount()
  }

  mount() {
    const marker = document.querySelector("[data-room-voice-url]")
    if (this.call && this.call.user !== currentUser()) this.leaveCall("", false)
    if (this.room?.marker !== marker) {
      this.room?.poll?.abort()
      this.room = marker ? {
        marker, url: marker.dataset.roomVoiceUrl, name: marker.dataset.roomVoiceName
      } : null
      if (!this.call) {
        this.open = false
        this.noticeRoom = null
        this.notice = ""
      }
    }
    if (!this.audio.isConnected) document.body.append(this.audio, this.panel)
    if (marker) marker.before(this.toggle)
    else this.toggle.remove()
    this.render()
    this.refresh()
  }

  async refreshRoom(room) {
    if (room.poll || room.managing) return
    const poll = new AbortController()
    room.poll = poll
    const call = this.call?.room === room ? this.call : null
    const peerId = call?.connection?.id
    const url = new URL(room.url, document.baseURI)
    if (peerId !== undefined) url.searchParams.set("peer_id", peerId)
    try {
      const status = await request(url, "GET", undefined, { controller: poll })
      if (poll.signal.aborted) return
      room.status = status
      if (call && this.call === call) {
        if (!status.enabled || !status.available) {
          this.leaveCall(text("Voice was turned off or became unavailable.", "Голосовой чат выключен или недоступен."))
          return
        }
        if (peerId !== undefined && call.connection?.id === peerId && status.peer_active === false) {
          this.leaveCall(text("Your voice connection was closed.", "Соединение с голосовым чатом закрыто."))
        }
      }
    } catch (error) {
      if (accessRevoked(error)) {
        room.status = null
        if (this.call?.room === room) this.leaveCall(voiceError(error))
      }
    } finally {
      if (room.poll === poll) room.poll = null
      this.render()
    }
  }

  refresh() {
    if (this.call) this.refreshRoom(this.call.room)
    if (this.room && this.room !== this.call?.room && !document.hidden) this.refreshRoom(this.room)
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

  async toggleRoom() {
    const room = this.call?.room ?? this.room
    if (!room?.status?.can_manage || room.managing) return
    const enabled = !room.status.enabled
    room.managing = true
    room.poll?.abort()
    this.notice = ""
    this.render()
    try {
      await request(room.url, "PATCH", { enabled })
      room.status = { ...room.status, enabled }
      if (!enabled && this.call?.room === room) this.leaveCall(text("Voice was turned off.", "Голосовой чат выключен."))
    } catch (error) {
      this.notice = accessRevoked(error) ? voiceError(error) : text("Could not change the voice setting.", "Не удалось изменить настройку голосового чата.")
    } finally {
      room.managing = false
      this.refreshRoom(room)
      this.render()
    }
  }

  async joinRoom() {
    const room = this.room
    if (this.call || !room?.status?.enabled || !room.status.available) return
    if (!navigator.mediaDevices?.getUserMedia || !window.RTCPeerConnection) {
      this.notice = text("Voice requires WebRTC and microphone access over HTTPS.", "Для голосового чата нужны WebRTC, доступ к микрофону и HTTPS.")
      this.render()
      return
    }
    const call = {
      room, user: currentUser(), phase: "joining", muted: false, deafened: false, retries: 0
    }
    this.call = call
    this.noticeRoom = null
    this.notice = ""
    this.render()
    this.title.focus()

    try {
      const stream = await navigator.mediaDevices.getUserMedia({
        audio: { echoCancellation: true, noiseSuppression: true }
      })
      const [track] = stream.getAudioTracks()
      if (this.call !== call) {
        stream.getTracks().forEach(track => track.stop())
        return
      }
      call.stream = stream
      track.addEventListener("ended", () => {
        if (this.call === call) this.leaveCall(text("Your microphone disconnected.", "Микрофон отключился."))
      }, { once: true })
      this.applyAudioState()
      await this.connect(call)
    } catch (error) {
      if (this.call === call) this.leaveCall(voiceError(error))
    }
  }

  async connect(call) {
    const pc = new RTCPeerConnection({ iceServers: call.room.status?.ice_servers ?? [] })
    const connection = { pc, abort: new AbortController(), audio: new Map(), playBlocked: false }
    call.connection = connection
    try {
      const [track] = call.stream.getAudioTracks()
      pc.addTransceiver(track, { direction: "sendonly", streams: [call.stream] })
      const slots = Array.from({ length: 4 }, () => pc.addTransceiver("audio", { direction: "recvonly" }))
      pc.addEventListener("track", event => {
        const slot = slots.indexOf(event.transceiver)
        if (slot < 0 || !this.isCurrent(call, connection) || slot === connection.slot) return
        const remote = element("audio", "", { autoplay: "", playsinline: "" })
        remote.muted = call.deafened
        remote.srcObject = new MediaStream([event.track])
        this.audio.append(remote)
        connection.audio.set(slot, remote)
        event.track.addEventListener("unmute", () => this.playRemote(call, connection, remote))
        this.playRemote(call, connection, remote)
      })
      pc.addEventListener("connectionstatechange", () => this.connectionChanged(call, connection))
      await pc.setLocalDescription(await pc.createOffer())
      await waitForIce(pc, connection.abort.signal)
      if (!this.isCurrent(call, connection)) return

      // keep reading the response after leaving so a late [peer.id] can still be removed
      const peer = await request(`${call.room.url}/join`, "POST", { sdp: pc.localDescription.sdp })
      if (!this.isCurrent(call, connection)) {
        this.release(call.room, peer.id)
        return
      }
      connection.id = peer.id
      connection.slot = peer.slot
      call.peerToRelease = undefined
      await pc.setRemoteDescription({ type: "answer", sdp: peer.sdp })
      if (!this.isCurrent(call, connection)) return
      connection.deadline = setTimeout(() => this.scheduleReconnect(call, 0), CONNECT_TIMEOUT)
      this.connectionChanged(call, connection)
    } catch (error) {
      if (this.isCurrent(call, connection)) {
        this.closeConnection(call)
        throw error
      }
    }
  }

  isCurrent(call, connection) {
    return this.call === call && call.connection === connection
  }

  connectionChanged(call, connection) {
    if (!this.isCurrent(call, connection)) return
    if (connection.pc.connectionState === "connected") {
      clearTimeout(call.reconnect)
      clearTimeout(connection.deadline)
      clearTimeout(call.recoveryDeadline)
      call.recoveryDeadline = null
      call.phase = "connected"
      call.retries = 0
      this.applyAudioState()
      this.refresh()
    } else if (connection.pc.connectionState === "failed") {
      this.scheduleReconnect(call, 0)
    } else if (connection.pc.connectionState === "disconnected") {
      this.scheduleReconnect(call, 3000)
    }
  }

  scheduleReconnect(call, delay) {
    if (this.call !== call) return
    clearTimeout(call.reconnect)
    if (!call.recoveryDeadline) {
      call.recoveryDeadline = setTimeout(() => {
        if (this.call === call) this.leaveCall(text("Voice connection lost. Join again to reconnect.", "Связь потеряна. Войдите в звонок снова."))
      }, RECOVERY_TIMEOUT)
    }
    call.phase = "reconnecting"
    this.applyAudioState()
    call.reconnect = setTimeout(async () => {
      if (this.call !== call || call.retrying || !navigator.onLine) return
      if (call.retries >= RECONNECT_LIMIT) {
        this.leaveCall(text("Voice connection lost. Join again to reconnect.", "Связь потеряна. Войдите в звонок снова."))
        return
      }
      call.retrying = true
      call.retries += 1
      try {
        await this.closeConnection(call)
        if (this.call === call) await this.connect(call)
      } catch (error) {
        if (this.call !== call) return
        if (accessRevoked(error) || (error?.status === 409 && call.peerToRelease === undefined)) {
          this.leaveCall(voiceError(error))
        } else {
          this.scheduleReconnect(call, POLL_INTERVAL)
        }
      } finally {
        call.retrying = false
      }
    }, delay)
  }

  async release(room, id) {
    try {
      await request(`${room.url}/peers/${encodeURIComponent(id)}`, "DELETE", undefined, { keepalive: true })
      return true
    } catch {
      return false
    }
  }

  async closeConnection(call) {
    const connection = call.connection
    if (connection) {
      call.connection = null
      connection.abort.abort()
      clearTimeout(connection.deadline)
      connection.pc.close()
      for (const remote of connection.audio.values()) {
        remote.pause()
        remote.srcObject = null
        remote.remove()
      }
      if (connection.id !== undefined) call.peerToRelease = connection.id
    }

    const id = call.peerToRelease
    if (id !== undefined && await this.release(call.room, id) && call.peerToRelease === id) {
      call.peerToRelease = undefined
    }
  }

  leaveCall(notice = "", update = true) {
    const call = this.call
    if (!call) return
    this.call = null
    clearTimeout(call.reconnect)
    clearTimeout(call.recoveryDeadline)
    this.closeConnection(call)
    call.stream?.getTracks().forEach(track => track.stop())
    this.notice = notice
    this.noticeRoom = notice && this.room?.url !== call.room.url ? call.room : null
    this.open = Boolean(notice || (update && this.room?.url === call.room.url))
    if (update) {
      this.render()
      if (this.open) this.title.focus()
      this.refresh()
    }
  }

  toggleMute() {
    this.call.muted = !this.call.muted
    this.applyAudioState()
  }

  toggleDeafen() {
    this.call.deafened = !this.call.deafened
    this.applyAudioState()
    if (!this.call.deafened) this.playAll()
  }

  applyAudioState() {
    const call = this.call
    for (const track of call.stream?.getAudioTracks() ?? []) {
      track.enabled = !call.muted && !call.deafened && call.phase !== "reconnecting"
    }
    for (const remote of call.connection?.audio.values() ?? []) remote.muted = call.deafened
    this.render()
  }

  async playRemote(call, connection, remote) {
    if (!this.isCurrent(call, connection) || call.deafened) return
    try {
      await remote.play()
    } catch (error) {
      if (this.isCurrent(call, connection) && error.name === "NotAllowedError") {
        connection.playBlocked = true
        this.render()
      }
    }
  }

  playAll() {
    const call = this.call
    const connection = call?.connection
    if (!connection) return
    connection.playBlocked = false
    this.render()
    for (const remote of connection.audio.values()) this.playRemote(call, connection, remote)
  }
}

new RoomVoice()
