import { test } from "node:test"
import assert from "node:assert/strict"
import { maskOverriddenAssets, overriddenAssets } from "../overrides.ts"

test("masks the digests of overridden assets only", () => {
  const text = "GET /assets/models/file_uploader-d3a5c44b.js → 200\nGET /assets/models/message_paginator-0123abcd.js → 200\n"
  assert.equal(
    maskOverriddenAssets(text, ["models/file_uploader.js"]),
    "GET /assets/models/file_uploader-«override».js → 200\nGET /assets/models/message_paginator-0123abcd.js → 200\n",
  )
})

test("finds the repository's overrides", () => {
  assert.ok(overriddenAssets().includes("models/file_uploader.js"))
})

import { isUiPolishStylesheet, maskUiPolishNetwork, referenceUiPolishScript } from "../overrides.ts"
import { normalizeDocument } from "../normalize.ts"
import vm from "node:vm"

test("normalizes only the owned stylesheet link and successful network entry", () => {
  const href = "/assets/z-ui-polish-0123abcd.css"
  const attrs = [{ name: "rel", value: "stylesheet" }, { name: "href", value: href }]
  assert.ok(isUiPolishStylesheet("link", attrs))
  assert.ok(!isUiPolishStylesheet("a", attrs))
  assert.ok(!isUiPolishStylesheet("link", [{ name: "rel", value: "preload" }, attrs[1]]))
  const doc = (head: string) => `<html><head>${head}</head><body><a aria-current="page">Room</a></body></html>`
  assert.equal(normalizeDocument(doc(`<link rel="stylesheet" href="${href}">`)), normalizeDocument(doc("")))
  assert.notEqual(normalizeDocument(doc('<link rel="stylesheet" href="/assets/other-0123abcd.css">')), normalizeDocument(doc("")))
  assert.notEqual(normalizeDocument(doc("")), normalizeDocument(doc("").replace(' aria-current="page"', "")))
  const entry = `GET ${href} → 200\n  headers: content-type\n  body: named by its digest\n`
  assert.equal(maskUiPolishNetwork(entry + "GET /up → 200\n  body: ok\n"), "GET /up → 200\n  body: ok\n")
  assert.equal(maskUiPolishNetwork(entry.replace("→ 200", "→ 404")), entry.replace("→ 200", "→ 404"))
  assert.equal(maskUiPolishNetwork(entry.replace("z-ui-polish", "other")), entry.replace("z-ui-polish", "other"))
})

test("reference overlay follows current-room metadata while leaving Rust markers alone", () => {
  function run(ownedStylesheet: boolean) {
    let ready: () => void = () => {}
    let observe: () => void = () => {}
    let current = "1"
    const styles = new Map<string, any>()
    const room = (id: string) => {
      const attrs = new Map([["data-room-id", id]])
      return { attrs, getAttribute: (name: string) => attrs.get(name), setAttribute: (name: string, value: string) => attrs.set(name, value), removeAttribute: (name: string) => attrs.delete(name) }
    }
    const rooms = [room("1"), room("2")]
    const document = {
      documentElement: {},
      head: { append: (style: any) => styles.set(style.id, style) },
      getElementById: (id: string) => styles.get(id),
      createElement: () => ({}),
      addEventListener: (_event: string, callback: () => void) => { ready = callback },
      querySelector: (selector: string) => selector.startsWith("a#app-logo") ? null : ({ getAttribute: () => current }),
      querySelectorAll: (selector: string) => selector === "[data-local-time-target]" ? [] : selector.startsWith("link") ? (ownedStylesheet ? [{ href: "https://campfire.test/assets/z-ui-polish-0123abcd.css" }] : []) : rooms,
    }
    vm.runInNewContext(referenceUiPolishScript("body { color: red }", true), { document, URL, MutationObserver: class { constructor(callback: () => void) { observe = callback } observe() {} } })
    ready()
    if (ownedStylesheet) {
      assert.equal(styles.size, 0)
      assert.equal(rooms[0].attrs.get("aria-current"), undefined)
    } else {
      assert.equal(styles.get("parity-reference-ui-polish").textContent, "body { color: red }")
      assert.equal(rooms[0].attrs.get("aria-current"), "page")
      current = "2"
      observe()
      assert.equal(rooms[0].attrs.get("aria-current"), undefined)
      assert.equal(rooms[1].attrs.get("aria-current"), "page")
      assert.equal(styles.size, 1)
    }
  }
  run(false)
  run(true)
})


test("actual captures never receive the reference styling or markers even if their stylesheet is missing", () => {
  assert.equal(referenceUiPolishScript("body { color: red }", false), "void 0")
  assert.doesNotThrow(() => vm.runInNewContext(referenceUiPolishScript("body {}", false), {}))
})


test("reference times use 24-hour US formatting including midnight without observer churn", () => {
  let ready: () => void = () => {}
  let observe: () => void = () => {}
  let writes = 0
  const node = (kind: string, date: string) => {
    const attrs = new Map([["data-local-time-target", kind], ["datetime", date]])
    let text = "original"
    return {
      attrs,
      getAttribute: (name: string) => attrs.get(name),
      setAttribute: (name: string, value: string) => { attrs.set(name, value); writes++ },
      get textContent() { return text },
      set textContent(value: string) { text = value; writes++ },
    }
  }
  const times = [node("time", "2024-06-01T23:09:00Z"), node("datetime", "2024-06-01T00:05:00Z"), node("date", "2024-06-01T23:09:00Z")]
  const styles = new Map<string, any>()
  const document = {
    documentElement: {}, head: { append: (style: any) => styles.set(style.id, style) },
    getElementById: (id: string) => styles.get(id), createElement: () => ({}),
    addEventListener: (_event: string, callback: () => void) => { ready = callback },
    querySelector: () => null,
    querySelectorAll: (selector: string) => selector === "[data-local-time-target]" ? times : [],
  }
  class USFormatter extends Intl.DateTimeFormat {
    constructor(_locale: unknown, options: Intl.DateTimeFormatOptions) { super("en-US", { ...options, timeZone: "UTC" }) }
  }
  vm.runInNewContext(referenceUiPolishScript("body {}", true), { document, URL, Intl: { DateTimeFormat: USFormatter }, MutationObserver: class { constructor(callback: () => void) { observe = callback } observe() {} } })
  ready()
  assert.equal(times[0].textContent, "23:09")
  assert.equal(times[1].textContent, "6/1/24, 00:05")
  assert.equal(times[2].textContent, "original")
  assert.equal(times[2].attrs.get("title"), "6/1/24, 23:09")
  const initialWrites = writes
  observe()
  assert.equal(writes, initialWrites)
  times[0].attrs.set("datetime", "2024-06-01T00:00:00Z")
  observe()
  assert.equal(times[0].textContent, "00:00")
})


test("only the exact reference app logo normalizes to same-tab Campfire home", () => {
  const oldLogo = '<a href="https://once.com" id="app-logo" target="_blank" aria-label="Once software from 37signals home page">Logo</a>'
  const homeLogo = '<a href="/" id="app-logo" aria-label="Campfire home">Logo</a>'
  assert.equal(normalizeDocument(oldLogo, { referenceHomeLogo: true }), normalizeDocument(homeLogo))
  assert.notEqual(normalizeDocument(oldLogo), normalizeDocument(homeLogo))
  for (const changed of [oldLogo.replace('id="app-logo"', 'id="footer-logo"'), oldLogo.replace("https://once.com", "https://other.example"), oldLogo.replace('target="_blank"', 'target="_self"')]) {
    assert.equal(normalizeDocument(changed, { referenceHomeLogo: true }), normalizeDocument(changed))
  }
})

test("reference overlay changes only the exact old logo anchor", () => {
  let ready: () => void = () => {}
  const attrs = new Map([["href", "https://once.com"], ["target", "_blank"], ["aria-label", "Once software from 37signals home page"]])
  const logo = { setAttribute: (name: string, value: string) => attrs.set(name, value), removeAttribute: (name: string) => attrs.delete(name) }
  let selector = ""
  const document = {
    documentElement: {}, head: { append: () => {} }, getElementById: () => ({}),
    addEventListener: (_event: string, callback: () => void) => { ready = callback },
    querySelector: (value: string) => { if (value.startsWith("a#app-logo")) { selector = value; return logo } return null },
    querySelectorAll: () => [],
  }
  vm.runInNewContext(referenceUiPolishScript("body {}", true), { document, URL, MutationObserver: class { observe() {} } })
  ready()
  assert.equal(selector, 'a#app-logo[href="https://once.com"][target="_blank"][aria-label="Once software from 37signals home page"]')
  assert.equal(attrs.get("href"), "/")
  assert.equal(attrs.get("target"), undefined)
  assert.equal(attrs.get("aria-label"), "Campfire home")
})

test("only successful locale script loads are omitted from network parity", () => {
  const script = "GET /assets/web_locale-abcd1234.js → 200\n  body: named by its digest\n"
  assert.equal(maskUiPolishNetwork(script), "")
  assert.equal(maskUiPolishNetwork(script.replace("→ 200", "→ 404")), script.replace("→ 200", "→ 404"))
})
