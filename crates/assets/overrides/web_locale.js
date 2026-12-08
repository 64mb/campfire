document.addEventListener("click", (event) => {
  if (!(event.target instanceof Element)) return

  const language = event.target.closest("button[data-ui-language]")?.dataset.uiLanguage
  if (language === "en" || language === "ru") {
    const secure = location.protocol === "https:" ? "; Secure" : ""
    document.cookie = `campfire_locale=${language}; Path=/; Max-Age=31536000; SameSite=Lax${secure}`
    location.reload()
    return
  }

  const toggle = event.target.closest("button[data-password-toggle]")
  const input = toggle?.parentElement.querySelector("input:is([autocomplete='current-password'], [autocomplete='new-password'])")
  if (input) setPasswordVisible(toggle, input, input.type === "password")
})

document.addEventListener("turbo:before-cache", () => {
  for (const toggle of document.querySelectorAll("button[data-password-toggle]")) {
    const input = toggle.parentElement.querySelector("input:is([autocomplete='current-password'], [autocomplete='new-password'])")
    if (input) setPasswordVisible(toggle, input, false)
  }
})

function setPasswordVisible(toggle, input, visible) {
  input.type = visible ? "text" : "password"
  const label = visible ? toggle.dataset.hideLabel : toggle.dataset.showLabel
  toggle.setAttribute("aria-label", label)
  toggle.title = label
  toggle.classList.toggle("password-visible", visible)
}

// broadcast fragments are shared by all viewers, so localize their labels when inserting them
function translateLabels(root) {
  if (document.documentElement.lang !== "ru" || !root) return

  for (const element of root.querySelectorAll("[data-ru-label]")) {
    const label = element.dataset.ruLabel
    const hasTitle = element.hasAttribute("title")
    const hasAriaLabel = element.hasAttribute("aria-label")
    if (hasTitle) element.title = label
    if (hasAriaLabel) element.setAttribute("aria-label", label)
    if (!hasTitle && !hasAriaLabel) element.textContent = label
  }
}

translateLabels(document)
document.addEventListener("turbo:before-render", (event) => translateLabels(event.detail.newBody))
document.addEventListener("turbo:before-frame-render", (event) => translateLabels(event.detail.newFrame))
document.addEventListener("turbo:before-stream-render", (event) => translateLabels(event.target.querySelector("template")?.content))
