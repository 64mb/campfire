import { createSignal, flush, For, Show } from "solid-js";
import { Icon } from "./icons";
import { Button } from "~/components/ui/button";
import { Dialog, DialogClose, DialogContent, DialogTitle, DialogTrigger } from "~/components/ui/dialog";
import { Input } from "~/components/ui/input";
import { api, type Message, type User } from "./api";
import { RichEditor, type EditorAssets, type EditorValue } from "./rich-editor";

interface EditableMessage extends EditorAssets {
  body: string;
}

export function MessageActions(props: {
  message: Message;
  current: User;
  text: (en: string, ru: string) => string;
  beginUpdate: () => (message: Message) => void;
  remove: (id: number) => void;
}) {
  const t = props.text;
  const [notice, setNotice] = createSignal("");
  const [busy, setBusy] = createSignal(false);
  const [confirmingDelete, setConfirmingDelete] = createSignal(false);
  let deleteTrigger: HTMLButtonElement | undefined;
  let cancelDelete: HTMLButtonElement | undefined;
  const [editable, setEditable] = createSignal<EditableMessage>();
  const [editorReady, setEditorReady] = createSignal(false);
  let close: HTMLButtonElement | undefined;
  let editor: EditorValue | undefined;
  let initialBody: string | undefined;
  const path = () => `/rooms/${props.message.room.id}/messages/${props.message.id}`;
  const canEdit = () => props.current.id === props.message.creator.id || props.current.role === "administrator";

  async function loadEditable() {
    setNotice("");
    setEditable(undefined);
    setEditorReady(false);
    initialBody = undefined;
    if (!canEdit()) return;
    try {
      const editable = await api<EditableMessage>(`${path()}/edit`);
      setEditable(editable);
    } catch { setNotice(t("Could not open the editor.", "Не удалось открыть редактор.")); }
  }

  async function mutate(event: SubmitEvent, action: "edit" | "delete" | "boost") {
    event.preventDefault();
    if (busy()) return;
    setNotice("");
    setBusy(true);
    try {
      const update = props.beginUpdate();
      const fields = new FormData(event.currentTarget as HTMLFormElement);
      if (action === "delete") {
        await api(path(), { method: "DELETE" });
        close?.click();
        props.remove(props.message.id);
      } else if (action === "edit") {
        if (!editorReady() || !editor) return;
        if (editor.html() === initialBody) {
          close?.click();
          return;
        }
        fields.set("message[body]", editor.html());
        const updated = await api<Message>(path(), { method: "PATCH", body: fields });
        update(updated);
        close?.click();
      } else {
        await api(`${path()}/boosts`, { method: "POST", body: fields });
        update(await api<Message>(path()));
        close?.click();
      }
    } catch { setNotice(t("Could not save your change.", "Не удалось сохранить изменение.")); }
    finally { setBusy(false); }
  }

  async function removeBoost(id: number) {
    const update = props.beginUpdate();
    try {
      await api(`${path()}/boosts/${id}`, { method: "DELETE" });
      update(await api<Message>(path()));
    } catch { setNotice(t("Could not remove the boost.", "Не удалось удалить реакцию.")); }
  }

  return <>
    <Show when={props.message.boosts?.length}>
      <div class="boosts">
        <For each={props.message.boosts}>{boost => boost.booster.id === props.current.id
          ? <Button type="button" size="xs" variant="outline" aria-label={t("Remove boost", "Убрать реакцию")}
            onClick={() => void removeBoost(boost.id)}>{boost.content}<Icon name="close" /></Button>
          : <span title={boost.booster.name}>{boost.content}</span>}</For>
      </div>
    </Show>
    <Dialog onOpenChange={open => { if (!open) setConfirmingDelete(false); }}>
      <DialogTrigger render={part => <Button {...part} variant="ghost" size="icon-sm"
        class="message-actions" aria-label={t("Message actions", "Действия с сообщением")} onClick={event => {
          part.onClick?.(event);
          void loadEditable();
        }}><Icon name="more" /></Button>} />
      <DialogContent class="settings-dialog" showCloseButton={false}>
        <DialogTitle>{t("Message actions", "Действия с сообщением")}</DialogTitle>
        <DialogClose ref={node => { close = node; }} class="settings-close grid place-items-center" aria-label={t("Close", "Закрыть")}>
          <Icon name="close" />
        </DialogClose>
        <Show when={canEdit()}>
          <form class="settings-form min-w-0" onSubmit={event => mutate(event, "edit")}>
            <strong>{t("Edit message", "Редактировать сообщение")}</strong>
            <Show when={editable()} keyed>
              {value => <RichEditor assets={value} body={value.body} roomId={props.message.room.id} text={t}
                label={t("Edit message", "Редактировать сообщение")} ready={value => {
                  editor = value;
                  initialBody = value.html();
                  setEditorReady(true);
                }} />}
            </Show>
            <Button type="submit" disabled={busy() || !editorReady()}><Icon name="save" />{t("Save", "Сохранить")}</Button>
          </form>
        </Show>
        <form class="settings-form" onSubmit={event => mutate(event, "boost")}>
          <label>{t("Add a boost", "Добавить реакцию")}<Input name="boost[content]" required /></label>
          <Button type="submit" variant="secondary" disabled={busy()}><Icon name="plus" />{t("Add", "Добавить")}</Button>
        </form>
        <Show when={canEdit()}>
          <Show when={confirmingDelete()} fallback={
            <Button ref={node => { deleteTrigger = node; }} type="button" variant="destructive" disabled={busy()} onClick={() => {
              setNotice("");
              setConfirmingDelete(true);
              flush();
              cancelDelete?.focus();
            }}><Icon name="trash" />{t("Delete message", "Удалить сообщение")}</Button>
          }>
            <form class="settings-form" aria-label={t("Delete this message?", "Удалить сообщение?")}
              onSubmit={event => mutate(event, "delete")}>
              <strong>{t("Delete this message?", "Удалить сообщение?")}</strong>
              <div class="flex flex-wrap gap-2">
                <Button ref={node => { cancelDelete = node; }} type="button" variant="secondary" disabled={busy()} onClick={() => {
                  setConfirmingDelete(false);
                  flush();
                  deleteTrigger?.focus();
                }}>{t("Cancel", "Отмена")}</Button>
                <Button type="submit" variant="destructive" disabled={busy()}>{t("Delete", "Удалить")}</Button>
              </div>
            </form>
          </Show>
        </Show>
        <Show when={notice()}><div role="alert">{notice()}</div></Show>
      </DialogContent>
    </Dialog>
  </>;
}
