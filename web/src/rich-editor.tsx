import { createSignal, onCleanup, Show } from "solid-js";
import { Icon } from "./icons";
import { Button } from "~/components/ui/button";
import { Dialog, DialogClose, DialogContent, DialogTitle, DialogTrigger } from "~/components/ui/dialog";

type Text = (en: string, ru: string) => string;

export interface EditorAssets {
  editor_module_url: string;
  editor_stylesheet_url: string;
}

export interface EditorValue {
  html: () => string;
  isBlank: () => boolean;
}

let loadingEditor: Promise<CustomElementConstructor> | undefined;

function loadEditor(moduleUrl: string, stylesheetUrl: string) {
  loadingEditor ??= Promise.all([
    import(/* @vite-ignore */ moduleUrl).then(({ configure, Extension, Lexical }) => {
      class CiteNode extends Lexical.ElementNode {
        constructor(key?: string) { super(key); }
        static getType() { return "cite"; }
        static clone(node: CiteNode) { return new CiteNode(node.__key); }
        static importJSON(serialized: unknown) { return new CiteNode().updateFromJSON(serialized); }
        static importDOM() {
          return { cite: () => ({ conversion: () => ({ node: new CiteNode() }), priority: 1 }) };
        }
        exportJSON() { return { ...super.exportJSON(), type: "cite" }; }
        createDOM() { return document.createElement("cite"); }
        updateDOM() { return false; }
        exportDOM() { return { element: document.createElement("cite") }; }
      }
      class CampfireExtension extends Extension {
        get allowedElements() {
          return [
            "cite", "figure", "figcaption", "actiontext-opengraph-embed",
            { tag: "div", attributes: ["sgid"] },
            { tag: "span", attributes: ["sgid"] },
            { tag: "img", attributes: ["alt"] },
            { tag: "a", attributes: ["rel", "target"] },
          ];
        }
        get lexicalExtension() {
          return this.defineExtension({ name: "campfire/rich-text", nodes: [CiteNode] });
        }
      }
      configure({
        global: { attachmentContentTypeNamespace: "campfire", extensions: [CampfireExtension] },
        default: { toolbar: { attachments: false }, headings: ["h1"] },
      });
      return customElements.whenDefined("lexxy-editor");
    }),
    new Promise<void>((resolve, reject) => {
      const stylesheet = document.createElement("link");
      stylesheet.rel = "stylesheet";
      stylesheet.href = stylesheetUrl;
      stylesheet.onload = () => resolve();
      stylesheet.onerror = () => {
        stylesheet.remove();
        reject(new Error("Could not load editor stylesheet."));
      };
      document.head.append(stylesheet);
    }),
  ]).then(([editor]) => editor).catch(error => {
    loadingEditor = undefined;
    throw error;
  });
  return loadingEditor;
}

export function RichEditor(props: {
  assets: EditorAssets;
  body: string;
  roomId: number;
  label: string;
  placeholder?: string;
  rows?: number;
  text: Text;
  ready: (editor: EditorValue) => void;
}) {
  const [failed, setFailed] = createSignal(false);
  let active = true;
  onCleanup(() => { active = false; });

  async function mount(host: HTMLElement) {
    try {
      await loadEditor(props.assets.editor_module_url, props.assets.editor_stylesheet_url);
      if (!active) return;
      const element = document.createElement("lexxy-editor") as HTMLElement & { value: string; isBlank: boolean };
      element.className = "lexxy-content min-w-0 rounded-lg border";
      element.setAttribute("aria-label", props.label);
      element.setAttribute("aria-multiline", "true");
      element.setAttribute("rows", String(props.rows ?? 3));
      if (props.placeholder) element.setAttribute("placeholder", props.placeholder);
      element.setAttribute("value", props.body);
      const mentions = document.createElement("lexxy-prompt");
      mentions.setAttribute("trigger", "@");
      mentions.setAttribute("name", "mention");
      mentions.setAttribute("src", `/api/v1/rooms/${props.roomId}/mentions`);
      mentions.setAttribute("remote-filtering", "true");
      mentions.setAttribute("empty-results", props.text("No matches", "Совпадений нет"));
      element.append(mentions);
      element.addEventListener("lexxy:file-accept", event => event.preventDefault());
      element.addEventListener("lexxy:initialize", () => {
        if (active) props.ready({ html: () => element.value, isBlank: () => element.isBlank });
      }, { once: true });
      host.replaceChildren(element);
    } catch { if (active) setFailed(true); }
  }

  return <>
    <div ref={host => void mount(host)} />
    <Show when={failed()}><p role="alert">{props.text("Could not open the editor.", "Не удалось открыть редактор.")}</p></Show>
  </>;
}

function draftHtml(text: string) {
  return `<p>${text.replaceAll("&", "&amp;").replaceAll("<", "&lt;").replaceAll(">", "&gt;").replace(/\r\n?|\n/g, "<br>")}</p>`;
}

export function RichComposeDialog(props: {
  text: Text;
  roomId: number;
  draft: string;
  assets: EditorAssets;
  onSubmit: (html: string) => Promise<void> | void;
}) {
  const t = props.text;
  const [draft, setDraft] = createSignal<{ body: string }>();
  const [editor, setEditor] = createSignal<EditorValue>();
  const [busy, setBusy] = createSignal(false);
  const [notice, setNotice] = createSignal("");
  let close: HTMLButtonElement | undefined;

  async function send(event: SubmitEvent) {
    event.preventDefault();
    event.stopPropagation();
    const value = editor();
    if (!value || busy()) return;
    if (value.isBlank()) {
      setNotice(t("Write a message.", "Напишите сообщение."));
      return;
    }
    setBusy(true);
    setNotice("");
    try {
      await props.onSubmit(value.html());
      close?.click();
    } catch { setNotice(t("Could not send the message.", "Не удалось отправить сообщение.")); }
    finally { setBusy(false); }
  }

  return <Dialog>
    <DialogTrigger render={part => <Button {...part} type="button" variant="ghost" size="icon"
      aria-label={t("Format message", "Форматировать сообщение")} title={t("Format message", "Форматировать сообщение")}
      onClick={event => {
        setEditor(undefined);
        setNotice("");
        setDraft({ body: draftHtml(props.draft) });
        part.onClick?.(event);
      }}><Icon name="text" /></Button>} />
    <DialogContent class="settings-dialog rich-compose-dialog" showCloseButton={false}>
      <DialogTitle>{t("Format message", "Форматировать сообщение")}</DialogTitle>
      <DialogClose ref={node => { close = node; }} class="settings-close grid place-items-center" aria-label={t("Close", "Закрыть")}>
        <Icon name="close" />
      </DialogClose>
      <form class="settings-form min-w-0" onSubmit={send}>
        <Show when={draft()} keyed>{draft =>
          <RichEditor assets={props.assets} body={draft.body} roomId={props.roomId} text={t}
            label={t("Message", "Сообщение")} placeholder={t("Write a message…", "Напишите сообщение…")}
            rows={10} ready={setEditor} />
        }</Show>
        <Show when={notice()}><p role="alert">{notice()}</p></Show>
        <div class="rich-compose-actions">
          <Button type="submit" disabled={!editor() || busy()}><Icon name="send" />{t("Send", "Отправить")}</Button>
        </div>
      </form>
    </DialogContent>
  </Dialog>;
}
