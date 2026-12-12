const POLL_INTERVAL = 3000
const ICE_TIMEOUT = 10000
const CONNECT_TIMEOUT = 12000
const REQUEST_TIMEOUT = 8000
const RECONNECT_LIMIT = 3
const RECOVERY_TIMEOUT = 30000
const signaling = new Map()

// serialize admission and release even across a remount of [VoiceSession]
function signalRoom(call, operation) {
  const key = JSON.stringify([call.room.url, call.user])
  const previous = signaling.get(key)
  const result = previous ? previous.then(operation) : operation()
  const settled = result.catch(() => {})
  signaling.set(key, settled)
  settled.then(() => {
    if (signaling.get(key) === settled) signaling.delete(key)
  })
  return result
}

export function text(english, russian) {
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
  const timeout = setTimeout(() => controller.abort(new DOMException("Voice request timed out", "TimeoutError")), REQUEST_TIMEOUT)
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

export class VoiceSession {
  constructor({ onChange = () => {}, focusPanel = () => {} } = {}) {
    this.onChange = onChange
    this.onFocusPanel = focusPanel
    this.room = null
    this.call = null
    this.open = false
    this.notice = ""
    this.audio = document.createElement("div")
    this.audio.hidden = true
  }

  start() {
    if (this.lifecycle) return
    this.lifecycle = new AbortController()
    const { signal } = this.lifecycle
    document.addEventListener("visibilitychange", () => {
      if (!document.hidden) this.refresh()
    }, { signal })
    window.addEventListener("online", () => {
      const call = this.call
      if (call?.phase === "reconnecting" && !call.retrying) {
        if (call.connection?.pc.connectionState === "connected") {
          // local ICE can still look connected after the server evicted this peer
          call.connection.verifying = true
          call.room.poll?.abort()
          call.room.poll = null
          this.scheduleReconnect(call, REQUEST_TIMEOUT)
        } else {
          this.scheduleReconnect(call, 0)
        }
      }
      this.refresh()
    }, { signal })
    window.addEventListener("offline", () => {
      if (this.call?.phase === "connected") this.scheduleReconnect(this.call, POLL_INTERVAL)
    }, { signal })
    window.addEventListener("pagehide", () => this.leaveCall("", false), { signal })
    window.addEventListener("pageshow", () => {
      this.render()
      this.refresh()
    }, { signal })
    this.pollTimer = setInterval(() => this.refresh(), POLL_INTERVAL)
    document.body.append(this.audio)
  }

  stop() {
    this.lifecycle?.abort()
    this.lifecycle = null
    clearInterval(this.pollTimer)
    this.cancelRoomRequests(this.call?.room)
    this.cancelRoomRequests(this.room)
    this.leaveCall("", false)
    this.room = null
    this.noticeRoom = null
    this.notice = ""
    this.open = false
    this.audio.remove()
  }

  setRoom(room) {
    if (room?.url !== this.room?.url) {
      if (this.room !== this.call?.room) this.room?.poll?.abort()
      this.room = room && room.url === this.call?.room.url ? this.call.room : room
      if (!this.call) {
        this.open = false
        this.noticeRoom = null
        this.notice = ""
      }
    }
    if (room && this.room) this.room.name = room.name
    this.render()
    this.refresh()
  }

  render() {
    this.onChange(this)
  }

  focusPanel() {
    this.onFocusPanel()
  }

  cancelRoomRequests(room) {
    room?.poll?.abort()
    room?.managing?.abort()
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
        if (peerId !== undefined && call.connection?.id === peerId) {
          if (status.peer_active === false && call.phase === "reconnecting") {
            call.connection.verifying = false
            this.scheduleReconnect(call, 0)
          } else if (status.peer_active === false) {
            this.leaveCall(text("Your voice connection was closed.", "Соединение с голосовым чатом закрыто."))
            return
          } else if (call.connection.verifying) {
            call.connection.verifying = false
            this.connectionChanged(call, call.connection)
          }
        }
        const volume = this.remoteVolume(call)
        for (const remote of call.connection?.audio.values() ?? []) {
          remote.element.volume = volume
        }
      }
    } catch (error) {
      if (!poll.signal.aborted && accessRevoked(error)) {
        room.status = null
        if (this.call?.room === room) this.leaveCall(voiceError(error))
      }
    } finally {
      if (room.poll === poll) room.poll = null
      if (!poll.signal.aborted) this.render()
    }
  }

  refresh() {
    if (this.call) this.refreshRoom(this.call.room)
    if (this.room && this.room !== this.call?.room && !document.hidden) this.refreshRoom(this.room)
  }

  async toggleRoom() {
    const room = this.call?.room ?? this.room
    if (!room?.status?.can_manage || room.managing) return
    const enabled = !room.status.enabled
    const controller = new AbortController()
    room.managing = controller
    room.poll?.abort()
    room.poll = null
    this.notice = ""
    this.render()
    try {
      await request(room.url, "PATCH", { enabled }, { controller })
      if (controller.signal.aborted) return
      room.status = { ...room.status, enabled }
      if (!enabled && this.call?.room === room) this.leaveCall(text("Voice was turned off.", "Голосовой чат выключен."))
    } catch (error) {
      if (controller.signal.aborted && controller.signal.reason?.name !== "TimeoutError") return
      if (this.room === room || this.call?.room === room) {
        this.notice = accessRevoked(error) ? voiceError(error) : text("Could not change the voice setting.", "Не удалось изменить настройку голосового чата.")
      }
    } finally {
      room.managing = null
      if (this.room === room || this.call?.room === room) {
        this.refreshRoom(room)
        this.render()
      }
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
      room, user: this.user, phase: "joining", muted: false, deafened: false, retries: 0
    }
    this.call = call
    this.noticeRoom = null
    this.notice = ""
    this.render()
    this.focusPanel()

    try {
      const audio = { channelCount: { ideal: 1 }, echoCancellation: true, noiseSuppression: true, autoGainControl: true }
      const stream = await navigator.mediaDevices.getUserMedia({ audio })
      const [track] = stream.getAudioTracks()
      if (this.call !== call) {
        stream.getTracks().forEach(track => track.stop())
        return
      }
      call.stream = stream
      track.addEventListener("ended", () => {
        if (this.call === call) this.leaveCall(text("Your microphone disconnected.", "Микрофон отключился."))
      }, { once: true })
      const echoCancellation = track.getCapabilities?.()?.echoCancellation
      if (Array.isArray(echoCancellation) && echoCancellation.includes("all")) {
        await track.applyConstraints({ ...audio, echoCancellation: { exact: "all" } }).catch(() => {})
        if (this.call !== call) return
      }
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
        const previous = connection.audio.get(slot)
        if (previous?.track === event.track) return
        if (previous) this.removeRemote(previous)
        const element = document.createElement("audio")
        element.setAttribute("playsinline", "")
        element.muted = call.deafened
        element.volume = this.remoteVolume(call)
        element.srcObject = new MediaStream([event.track])
        const remote = { element, track: event.track, listeners: new AbortController() }
        connection.audio.set(slot, remote)
        this.audio.append(element)
        event.track.addEventListener("unmute", () => {
          if (element.paused) this.playRemote(call, connection, remote)
        }, { signal: remote.listeners.signal })
        this.playRemote(call, connection, remote)
      }, { signal: connection.abort.signal })
      pc.addEventListener("connectionstatechange", () => this.connectionChanged(call, connection), { signal: connection.abort.signal })
      await pc.setLocalDescription(await pc.createOffer())
      await waitForIce(pc, connection.abort.signal)
      if (!this.isCurrent(call, connection)) return

      const peer = await signalRoom(call, async () => {
        if (!this.isCurrent(call, connection)) return
        // keep reading the response after leaving so a late [peer.id] can still be removed
        const peer = await request(`${call.room.url}/join`, "POST", { sdp: pc.localDescription.sdp })
        if (!this.isCurrent(call, connection)) {
          await this.release(call.room, peer.id)
          return
        }
        connection.id = peer.id
        connection.slot = peer.slot
        call.peerToRelease = undefined
        return peer
      })
      if (!peer || !this.isCurrent(call, connection)) return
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
      if (connection.verifying) return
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
      for (const remote of connection.audio.values()) this.removeRemote(remote)
      connection.audio.clear()
      if (connection.id !== undefined) call.peerToRelease = connection.id
    }

    const id = call.peerToRelease
    if (id !== undefined) {
      call.releasing ??= signalRoom(call, async () => {
        if (await this.release(call.room, id)) call.peerToRelease = undefined
      }).finally(() => { call.releasing = null })
      await call.releasing
    }
  }

  removeRemote(remote) {
    remote.listeners.abort()
    remote.element.pause()
    remote.element.srcObject = null
    remote.element.remove()
  }

  leaveCall(notice = "", update = true) {
    const call = this.call
    if (!call) return
    this.call = null
    clearTimeout(call.reconnect)
    clearTimeout(call.recoveryDeadline)
    this.closeConnection(call)
    call.room.poll?.abort()
    call.room.poll = null
    call.stream?.getTracks().forEach(track => track.stop())
    this.notice = notice
    this.noticeRoom = notice && this.room?.url !== call.room.url ? call.room : null
    this.open = Boolean(notice || (update && this.room?.url === call.room.url))
    if (update) {
      this.render()
      if (this.open) this.focusPanel()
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
    for (const remote of call.connection?.audio.values() ?? []) remote.element.muted = call.deafened
    this.render()
  }

  remoteVolume(call) {
    const participants = call.room.status?.participants ?? []
    const remoteCount = participants.filter(person => String(person.user_id) !== call.user).length
    // reserve peak headroom before the browser sums the separate voice streams
    return 1 / Math.max(1, remoteCount)
  }

  async playRemote(call, connection, remote) {
    if (!this.isCurrent(call, connection) || call.deafened) return
    try {
      await remote.element.play()
    } catch (error) {
      if (this.isCurrent(call, connection) && !remote.listeners.signal.aborted && error.name === "NotAllowedError") {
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
