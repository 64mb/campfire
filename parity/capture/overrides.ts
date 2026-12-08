// The Rust app's own versions of reference assets (crates/assets/overrides, README "Known
// differences") differ from the reference's on purpose, and so do their digests. Where a capture
// names one by its digested path, the digest becomes a placeholder; every other digest-named asset
// still has to match exactly, since its digest is its content.
import fs from "node:fs"
import path from "node:path"
import { REPO_DIR } from "./config.ts"

const OVERRIDES_DIR = path.join(REPO_DIR, "crates/assets/overrides")

// Logical paths under the overrides directory, e.g. "models/file_uploader.js".
export function overriddenAssets(dir = OVERRIDES_DIR): string[] {
  if (!fs.existsSync(dir)) return []
  return fs.readdirSync(dir, { recursive: true, withFileTypes: true })
    .filter((entry) => entry.isFile())
    .map((entry) => path.relative(dir, path.join(entry.parentPath, entry.name)))
}

function escape(text: string): string {
  return text.replace(/[.*+?^${}()|[\]\\]/g, "\\$&")
}

export function maskOverriddenAssets(text: string, logicalPaths: string[] = OVERRIDDEN): string {
  return logicalPaths.reduce((masked, logical) => {
    const ext = path.extname(logical)
    const stem = logical.slice(0, logical.length - ext.length)
    const digested = new RegExp(`/assets/${escape(stem)}-[0-9a-f]{7,64}${escape(ext)}`, "g")
    return masked.replace(digested, `/assets/${stem}-«override»${ext}`)
  }, text)
}

const OVERRIDDEN = overriddenAssets()

export const UI_POLISH_ASSET = /^\/assets\/z-ui-polish-[0-9a-f]{7,64}\.css$/

export function isUiPolishStylesheet(tag: string, attrs: { name: string; value: string }[]): boolean {
  const attribute = (name: string) => attrs.find((attr) => attr.name === name)?.value
  return tag === "link" && attribute("rel") === "stylesheet" && UI_POLISH_ASSET.test(attribute("href") ?? "")
}

// only successful owned stylesheet loads are omitted, failed requests remain visible
export function maskUiPolishNetwork(text: string): string {
  return text
    .replace(/^GET \/assets\/z-ui-polish-(?:[0-9a-f]{7,64}|«override»)\.css → 200\n(?: {2}[^\n]*\n)*/gm, "")
    .replace(/^GET \/assets\/web_locale-(?:[0-9a-f]{7,64}|«override»)\.js → 200\n(?: {2}[^\n]*\n)*/gm, "")
}

// mirrors the intentional visual styling on the frozen reference without masking pixels
export function referenceUiPolishScript(css: string, reference: boolean): string {
  if (!reference) return "void 0"
  return `(${installReferenceUiPolish.toString()})(${JSON.stringify(css)})`
}

function installReferenceUiPolish(css: string) {
  const timeFormatter = new Intl.DateTimeFormat(undefined, { timeStyle: "short", hourCycle: "h23" })
  const dateTimeFormatter = new Intl.DateTimeFormat(undefined, { timeStyle: "short", dateStyle: "short", hourCycle: "h23" })
  const picker = `<summary class="btn" title="Language"><span class="language-picker__flag" aria-hidden="true">🇺🇸</span><span class="for-screen-reader">Language: English</span></summary><div class="language-list-menu language-picker__menu shadow" data-popup-target="menu" aria-label="Language"><button class="language-picker__option" type="button" data-ui-language="en" lang="en" aria-current="true">🇺🇸 English</button><button class="language-picker__option" type="button" data-ui-language="ru" lang="ru">🇷🇺 Русский</button></div>`
  const alignLocaleControls = () => {
    for (const details of document.querySelectorAll('details:not([data-ui-language-picker])')) {
      if (!details.querySelector?.(":scope > .language-list-menu")) continue
      details.setAttribute("data-ui-language-picker", "")
      details.innerHTML = picker
    }
    const nav = document.querySelector("#nav:has(.room--current)")
    if (nav?.querySelector && !nav.querySelector(":scope > [data-ui-language-picker]")) {
      nav.insertAdjacentHTML("beforeend", `<details class="position-relative" data-ui-language-picker="" data-controller="popup" data-action="keydown.esc->popup#close toggle->popup#toggle click@document->popup#closeOnClickOutside" data-popup-orientation-top-class="popup-orientation-top">${picker}</details>`)
    }
    for (const input of document.querySelectorAll('input:is([name="password"], [name="user[password]"]):is([autocomplete="current-password"], [autocomplete="new-password"])')) {
      const field = input.parentElement
      const oldIcon = field?.querySelector(':scope > img[src^="/assets/password-"]')
      if (!field || !oldIcon) continue
      oldIcon.remove()
      field.insertAdjacentHTML("afterend", '<button type="button" class="btn flex-item-no-shrink" data-password-toggle data-show-label="Show password" data-hide-label="Hide password" aria-label="Show password"><svg aria-hidden="true" width="20" height="20" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M2 12s4-7 10-7 10 7 10 7-4 7-10 7S2 12 2 12Z"/><circle cx="12" cy="12" r="3"/></svg></button>')
    }
  }
  let reference: boolean | undefined
  const update = () => {
    if (!document.head) return
    reference ??= ![...document.querySelectorAll('link[rel="stylesheet"]')].some((link) =>
      /^\/assets\/z-ui-polish-[0-9a-f]{7,64}\.css$/.test(new URL((link as HTMLLinkElement).href).pathname))
    if (!reference) return
    if (!document.getElementById("parity-reference-ui-polish")) {
      const style = document.createElement("style")
      style.id = "parity-reference-ui-polish"
      style.textContent = css
      document.head.append(style)
    }
    for (const target of document.querySelectorAll('[data-local-time-target]')) {
      const kinds = (target.getAttribute("data-local-time-target") ?? "").split(/\s+/)
      if (!kinds.some((kind) => ["time", "datetime", "date"].includes(kind))) continue
      const datetime = target.getAttribute("datetime")
      if (!datetime) continue
      const date = new Date(datetime)
      if (Number.isNaN(date.getTime())) continue
      const title = dateTimeFormatter.format(date)
      if (target.getAttribute("title") !== title) target.setAttribute("title", title)
      const formatter = kinds.includes("datetime") ? dateTimeFormatter : kinds.includes("time") ? timeFormatter : undefined
      if (formatter) {
        const text = formatter.format(date)
        if (target.textContent !== text) target.textContent = text
      }
    }
    const logo = document.querySelector('a#app-logo[href="https://once.com"][target="_blank"][aria-label="Once software from 37signals home page"]')
    if (logo) {
      logo.setAttribute("href", "/")
      logo.removeAttribute("target")
      logo.setAttribute("aria-label", "Campfire home")
    }
    alignLocaleControls()
    const roomId = document.querySelector('meta[name="current-room-id"]')?.getAttribute("content")
    for (const room of document.querySelectorAll('[data-rooms-list-target~="room"]')) {
      const current = roomId && room.getAttribute("data-room-id") === roomId
      if (current) room.setAttribute("aria-current", "page")
      else room.removeAttribute("aria-current")
    }
  }
  document.addEventListener("DOMContentLoaded", () => {
    update()
    new MutationObserver(update).observe(document.documentElement, { childList: true, subtree: true, attributes: true, attributeFilter: ["content", "data-room-id", "datetime", "data-local-time-target"] })
  }, { once: true })
}

export function uiPolishCss(): string {
  return fs.readFileSync(path.join(OVERRIDES_DIR, "z-ui-polish.css"), "utf8")
}
