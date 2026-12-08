import { Show } from "solid-js";
import type { Message } from "./api";
import "../../crates/assets/vendor/lexxy/app/assets/stylesheets/lexxy-content.css";

const presentationClass = /^(?:lexxy-content|attachment(?:--(?:preview|video|content|og)|__(?:caption|name|size))?|attachment-gallery(?:--[0-9]+)?|og-embed(?:__[a-z-]+)?|token(?:-[a-z-]+)?|mention)$/;

function presentationHtml(html: string) {
  const template = document.createElement("template");
  template.innerHTML = html;
  for (const element of template.content.querySelectorAll("embed")) element.remove();
  for (const element of template.content.querySelectorAll<HTMLElement>("[class], [style]")) {
    const classes = [...element.classList].filter(name => presentationClass.test(name));
    if (classes.length) element.className = classes.join(" ");
    else element.removeAttribute("class");

    const formats = ["color", "background-color", "text-align"].map(property =>
      [property, element.style.getPropertyValue(property)] as const);
    element.removeAttribute("style");
    for (const [property, value] of formats) {
      if (value) element.style.setProperty(property, value);
    }
  }
  return template.innerHTML;
}

export function MessageBody(props: { message: Message }) {
  // the server applies the Action Text safelist to [body.html] after resolving attachments
  return <Show when={props.message.body.html} fallback={
    <Show when={props.message.body.plain_text}><p>{props.message.body.plain_text}</p></Show>
  }>
    <div class="min-w-0 wrap-anywhere [&_a]:underline [&_img]:max-w-full [&_pre]:overflow-x-auto [&_table]:max-w-full"
      innerHTML={presentationHtml(props.message.body.html)} />
  </Show>;
}
