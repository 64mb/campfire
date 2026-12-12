import assert from "node:assert/strict"
import { test } from "node:test"
import { VoiceSession } from "../../crates/assets/overrides/voice_session.js"

const status = { enabled: true, available: true, can_manage: true, participants: [] }
const room = "/rooms/17/voice"
const flush = () => new Promise(resolve => setImmediate(resolve))

function deferred() {
  let resolve
  const promise = new Promise(done => { resolve = done })
  return { promise, resolve }
}

class Element {
  children = []
  paused = true
  srcObject = null
  setAttribute() {}
  append(node) {
    node.remove()
    this.children.push(node)
    node.parent = this
  }
  remove() {
    if (!this.parent) return
    this.parent.children = this.parent.children.filter(node => node !== this)
    this.parent = null
  }
  play() {
    this.paused = false
    this.plays = (this.plays ?? 0) + 1
    return Promise.resolve()
  }
  pause() { this.paused = true }
}

class Track extends EventTarget {
  enabled = true
  stop() { this.stopped = true }
}

class Stream {
  constructor(tracks) { this.tracks = tracks }
  getTracks() { return this.tracks }
  getAudioTracks() { return this.tracks }
}

function setup(t, { echo = [true, false], capture, configure, fetchResponse, onAnswer } = {}) {
  const document = Object.assign(new EventTarget(), {
    baseURI: "https://example.test/",
    documentElement: { lang: "en" },
    body: new Element(),
    createElement: () => new Element(),
  })
  const track = new Track()
  track.getCapabilities = () => ({ echoCancellation: echo })
  const constraints = []
  track.applyConstraints = async options => {
    constraints.push(options)
    await configure?.()
  }
  const calls = []
  const pcs = []
  class Peer extends EventTarget {
    slots = []
    connectionState = "new"
    iceGatheringState = "complete"
    constructor() {
      super()
      pcs.push(this)
    }
    addTransceiver(track) {
      const slot = {}
      if (track === "audio") this.slots.push(slot)
      return slot
    }
    async createOffer() { return { sdp: "offer" } }
    async setLocalDescription(offer) { this.localDescription = offer }
    async setRemoteDescription() {
      await onAnswer?.(this)
      if (this.connectionState === "new") this.changeState("connected")
    }
    changeState(state) {
      this.connectionState = state
      this.dispatchEvent(new Event("connectionstatechange"))
    }
    emitTrack(slot, track) {
      this.dispatchEvent(Object.assign(new Event("track"), { transceiver: this.slots[slot], track }))
    }
    close() { this.changeState("closed") }
  }
  const window = Object.assign(new EventTarget(), { RTCPeerConnection: Peer })
  const globals = {
    document, window, RTCPeerConnection: Peer, MediaStream: Stream,
    navigator: { onLine: true, mediaDevices: { getUserMedia: capture ?? (async () => new Stream([track])) } },
    fetch: async (url, options) => {
      const { method, signal, keepalive } = options
      const path = new URL(url, document.baseURI).pathname
      calls.push({ method, path, signal, keepalive })
      const override = await fetchResponse?.(method, path, signal)
      if (override) return override
      if (method === "POST") return json({ id: `peer-${pcs.length}`, slot: 0, sdp: "answer" })
      if (method === "DELETE") return { ok: true, status: 204 }
      return json(status)
    },
  }
  const restore = Object.entries(globals).map(([name, value]) => {
    const descriptor = Object.getOwnPropertyDescriptor(globalThis, name)
    Object.defineProperty(globalThis, name, { configurable: true, value })
    return () => descriptor ? Object.defineProperty(globalThis, name, descriptor) : delete globalThis[name]
  })
  const sessions = []
  const makeSession = (options) => {
    const session = new VoiceSession(options)
    sessions.push(session)
    session.user = "1"
    session.start()
    session.setRoom({ url: room, name: "Room", status })
    return session
  }
  t.after(async () => {
    for (const session of sessions) session.stop()
    await flush()
    restore.forEach(undo => undo())
  })
  return { makeSession, track, pcs, calls, constraints, window }
}

function json(value, status = 200) {
  return { ok: status < 400, status, json: async () => value }
}

for (const echo of [true, [true, false], [true, false, "all"]]) {
  test(`joins with echoCancellation capability ${JSON.stringify(echo)}`, async t => {
    const { makeSession, constraints, calls } = setup(t, {
      echo,
      configure: async () => { throw new DOMException("unsupported", "OverconstrainedError") },
    })
    const session = makeSession()
    await session.joinRoom()
    assert.equal(session.call.phase, "connected")
    assert.equal(calls.filter(call => call.method === "POST").length, 1)
    assert.deepEqual(constraints.map(options => options.echoCancellation),
      Array.isArray(echo) && echo.includes("all") ? [{ exact: "all" }] : [])
  })
}

test("skips self, owns one audio element per remote slot, and detaches replaced tracks", async t => {
  const { makeSession, pcs } = setup(t)
  const session = makeSession()
  await session.joinRoom()
  const [pc] = pcs
  const first = new Track()
  pc.emitTrack(0, new Track())
  pc.emitTrack(1, first)
  pc.emitTrack(1, first)
  first.dispatchEvent(new Event("unmute"))
  const [old] = session.audio.children
  assert.equal(session.audio.children.length, 1)
  assert.equal(old.plays, 1)
  session.toggleDeafen()
  const replacement = new Track()
  pc.emitTrack(1, replacement)
  const [current] = session.audio.children
  assert.equal(session.audio.children.length, 1)
  assert.equal(old.srcObject, null)
  assert.equal(old.paused, true)
  first.dispatchEvent(new Event("unmute"))
  assert.equal(old.plays, 1)
  assert.equal(current.muted, true)
  assert.equal(current.plays, undefined)
  session.toggleDeafen()
  assert.equal(current.plays, 1)
  session.stop()
  replacement.dispatchEvent(new Event("unmute"))
  assert.equal(current.plays, 1)
  assert.equal(current.srcObject, null)
  assert.equal(pc.connectionState, "closed")
})

test("pagehide stops capture and releases a late admission before another session rejoins", async t => {
  const firstJoin = deferred()
  const firstDelete = deferred()
  const operations = []
  const { makeSession, track, pcs, calls, window } = setup(t, {
    fetchResponse(method) {
      if (method === "GET") return
      operations.push(method)
      if (operations.length === 1) return firstJoin.promise
      if (operations.length === 2) return firstDelete.promise
    },
  })
  const session = makeSession()
  const joining = session.joinRoom()
  await flush()
  assert.deepEqual(operations, ["POST"])
  window.dispatchEvent(new Event("pagehide"))
  assert.equal(session.call, null)
  assert.equal(track.stopped, true)
  assert.equal(pcs[0].connectionState, "closed")
  session.stop()
  const next = makeSession()
  const rejoining = next.joinRoom()
  await flush()
  assert.deepEqual(operations, ["POST"])
  firstJoin.resolve(json({ id: "late/peer", slot: 0, sdp: "answer" }))
  await flush()
  assert.deepEqual(operations, ["POST", "DELETE"])
  const deletion = calls.find(call => call.method === "DELETE")
  assert.equal(deletion.path, `${room}/peers/late%2Fpeer`)
  assert.equal(deletion.keepalive, true)
  firstDelete.resolve({ ok: true, status: 204 })
  await Promise.all([joining, rejoining])
  assert.deepEqual(operations, ["POST", "DELETE", "POST"])
  assert.equal(next.call.phase, "connected")
})

test("leaving while permission is pending stops every track delivered afterward", async t => {
  const permission = deferred()
  const { makeSession, pcs } = setup(t, { capture: () => permission.promise })
  const session = makeSession()
  const joining = session.joinRoom()
  session.stop()
  const tracks = [new Track(), new Track()]
  permission.resolve(new Stream(tracks))
  await joining
  assert.ok(tracks.every(track => track.stopped))
  assert.equal(pcs.length, 0)
})

test("stop cancels management and suppresses a late result", async t => {
  const patch = deferred()
  const { makeSession, calls } = setup(t, {
    fetchResponse: method => method === "PATCH" ? patch.promise : undefined,
  })
  let renders = 0
  const session = makeSession({ onChange: () => renders++ })
  const changing = session.toggleRoom()
  session.stop()
  const atStop = renders
  assert.ok(calls.filter(call => call.method === "GET" || call.method === "PATCH")
    .every(call => call.signal.aborted))
  patch.resolve(json({}, 403))
  await changing
  await flush()
  assert.equal(renders, atStop)
  assert.equal(session.notice, "")
  assert.equal(calls.length, 2)
})

test("a short offline/online transition does not replace a still-connected peer", async t => {
  t.mock.timers.enable({ apis: ["setTimeout", "setInterval"] })
  const { makeSession, pcs, track, window } = setup(t)
  const session = makeSession()
  await session.joinRoom()
  window.dispatchEvent(new Event("offline"))
  assert.equal(track.enabled, false)
  window.dispatchEvent(new Event("online"))
  assert.equal(track.enabled, false)
  await flush()
  assert.equal(session.call.phase, "connected")
  assert.equal(track.enabled, true)
  t.mock.timers.tick(3000)
  await flush()
  assert.equal(pcs.length, 1)
})

for (const state of ["connected", "disconnected"]) test(`online recovery replaces a ${state} peer lost by the server`, async t => {
  t.mock.timers.enable({ apis: ["setTimeout", "setInterval"] })
  let missing = false
  const { makeSession, pcs, window } = setup(t, {
    fetchResponse: method => method === "GET" ? json({ ...status, peer_active: !missing }) : undefined,
  })
  const session = makeSession()
  await session.joinRoom()
  await flush()
  window.dispatchEvent(new Event("offline"))
  if (state === "disconnected") pcs[0].changeState(state)
  missing = true
  window.dispatchEvent(new Event("online"))
  await flush()
  missing = false
  t.mock.timers.tick(1)
  await flush()
  assert.equal(pcs.length, 2)
  assert.equal(session.call.phase, "connected")
})

test("switching rooms does not cancel a submitted settings change", async t => {
  const patch = deferred()
  const { makeSession, calls } = setup(t, {
    fetchResponse: method => method === "PATCH" ? patch.promise : undefined,
  })
  const session = makeSession()
  const changing = session.toggleRoom()
  session.setRoom({ url: "/rooms/18/voice", name: "Other", status })
  assert.equal(calls.find(call => call.method === "PATCH").signal.aborted, false)
  patch.resolve(json({}, 403))
  await changing
  assert.equal(session.notice, "")
})

test("an online event does not replace an in-flight reconnect", async t => {
  t.mock.timers.enable({ apis: ["setTimeout", "setInterval"] })
  const answer = deferred()
  const { makeSession, pcs, window } = setup(t, {
    onAnswer(pc) {
      if (pc !== pcs[1]) return
      pc.changeState("connecting")
      return answer.promise
    },
  })
  const session = makeSession()
  await session.joinRoom()
  pcs[0].changeState("failed")
  t.mock.timers.tick(1)
  await flush()
  assert.equal(pcs.length, 2)
  assert.equal(session.call.phase, "reconnecting")
  window.dispatchEvent(new Event("online"))
  t.mock.timers.tick(1)
  await flush()
  assert.equal(pcs.length, 2)
  answer.resolve()
  await flush()
  t.mock.timers.tick(1)
  await flush()
  assert.equal(pcs.length, 2)
  assert.equal(pcs[1].connectionState, "connecting")
  pcs[1].changeState("connected")
  assert.equal(session.call.phase, "connected")
})
