import { createSignal, For, Show } from "solid-js";
import { AccountTools, NotificationSettings, type AccountToolsAccount, type AccountUser } from "./account-tools";
import { api, type RoomDetail, type User } from "./api";
import { Button } from "~/components/ui/button";
import { Dialog, DialogClose, DialogContent, DialogTitle, DialogTrigger } from "~/components/ui/dialog";
import { Input } from "~/components/ui/input";

interface Profile {
  user: User & { email_address: string; bio?: string };
  avatar_attached: boolean;
  memberships: { room_id: number; name: string; involvement: string; direct: boolean }[];
}

interface Account extends AccountToolsAccount {
  name: string;
  restrict_room_creation_to_administrators: boolean;
}

type Text = (en: string, ru: string) => string;

export function Settings(props: {
  text: Text;
  updated: (user: User, account?: Account) => void;
  currentUserId: number;
  vapidPublicKey?: string | null;
  logout: () => void;
}) {
  const t = props.text;
  const [profile, setProfile] = createSignal<Profile>();
  const [account, setAccount] = createSignal<Account>();
  const [users, setUsers] = createSignal<AccountUser[]>([]);
  const [tab, setTab] = createSignal<"profile" | "account" | "notifications">("profile");
  const [saving, setSaving] = createSignal(false);
  const [status, setStatus] = createSignal("");
  const [showPassword, setShowPassword] = createSignal(false);

  async function load() {
    try {
      const [person, instance] = await Promise.all([
        api<Profile>("/profile"),
        api<{ account: Account; users: AccountUser[] }>("/account"),
      ]);
      setProfile(person);
      setAccount(instance.account);
      setUsers(instance.users);
    } catch { setStatus(t("Could not load settings.", "Не удалось загрузить настройки.")); }
  }

  async function update(event: SubmitEvent, endpoint: "/profile" | "/account") {
    event.preventDefault();
    const form = event.currentTarget as HTMLFormElement;
    const body = new FormData(form);
    for (const [key, value] of body) {
      if ((value instanceof File && !value.name) || (key === "user[password]" && value === "")) body.delete(key);
    }
    setSaving(true);
    setStatus("");
    try {
      await api(endpoint, { method: "PATCH", body });
      if (endpoint === "/profile") {
        const password = form.elements.namedItem("user[password]") as HTMLInputElement | null;
        const avatar = form.elements.namedItem("user[avatar]") as HTMLInputElement | null;
        if (password) password.value = "";
        if (avatar) avatar.value = "";
      }
      await load();
      if (profile()) props.updated(profile()!.user, account());
      setStatus(t("Saved", "Сохранено"));
    } catch { setStatus(t("Could not save changes.", "Не удалось сохранить изменения.")); }
    finally { setSaving(false); }
  }

  async function removeAvatar() {
    try {
      await api("/users/me/avatar", { method: "DELETE" });
      await load();
      if (profile()) props.updated(profile()!.user);
    } catch { setStatus(t("Could not remove avatar.", "Не удалось удалить аватар.")); }
  }

  return <Dialog>
    <DialogTrigger render={part => <Button {...part} variant="ghost" size="icon"
      aria-label={t("Settings", "Настройки")} onClick={event => {
        part.onClick?.(event);
        setStatus("");
        setShowPassword(false);
        void load();
      }}>⚙</Button>} />
    <DialogContent class="settings-dialog" showCloseButton={false}>
      <DialogTitle>{t("Settings", "Настройки")}</DialogTitle>
      <DialogClose aria-label={t("Close settings", "Закрыть настройки")} class="settings-close">×</DialogClose>
      <div class="settings-tabs">
        <Button type="button" variant={tab() === "profile" ? "secondary" : "ghost"} onClick={() => setTab("profile")}>
          {t("Profile", "Профиль")}
        </Button>
        <Button type="button" variant={tab() === "account" ? "secondary" : "ghost"} onClick={() => setTab("account")}>
          {t("Server", "Сервер")}
        </Button>
        <Button type="button" variant={tab() === "notifications" ? "secondary" : "ghost"} onClick={() => setTab("notifications")}>
          {t("Notifications", "Уведомления")}
        </Button>
      </div>
      <Show when={tab() === "notifications"}><NotificationSettings text={t} vapidPublicKey={props.vapidPublicKey} /></Show>
      <Show when={tab() === "profile" && profile()}>{person => <form class="settings-form" onSubmit={event => update(event, "/profile")}>
        <label>{t("Name", "Имя")}<Input name="user[name]" defaultValue={person().user.name} required /></label>
        <label>{t("Email", "Почта")}<Input name="user[email_address]" type="email" defaultValue={person().user.email_address} required /></label>
        <label>{t("New password", "Новый пароль")}<span class="password">
          <Input name="user[password]" autocomplete="new-password" type={showPassword() ? "text" : "password"} />
          <Button type="button" variant="ghost" onClick={() => setShowPassword(previous => !previous)}>
            {showPassword() ? t("Hide", "Скрыть") : t("Show", "Показать")}
          </Button>
        </span></label>
        <label>{t("Bio", "О себе")}<textarea name="user[bio]" rows={2}>{person().user.bio ?? ""}</textarea></label>
        <label>{t("Avatar", "Аватар")}<Input name="user[avatar]" type="file" accept="image/*" /></label>
        <Show when={person().avatar_attached}><Button type="button" variant="outline" onClick={removeAvatar}>
          {t("Remove avatar", "Удалить аватар")}
        </Button></Show>
        <Button type="submit" disabled={saving()}>{t("Save profile", "Сохранить профиль")}</Button>
      </form>}</Show>
      <Show when={tab() === "account" && account()}>{instance => <>
        <Show when={instance().can_administer}>
          <form class="settings-form" onSubmit={event => update(event, "/account")}>
            <label>{t("Server name", "Название сервера")}<Input name="account[name]" defaultValue={instance().name} required /></label>
            <label>{t("Server logo", "Логотип сервера")}<Input name="account[logo]" type="file" accept="image/*" /></label>
            <label>{t("Room creation", "Создание комнат")}
              <select name="account[settings][restrict_room_creation_to_administrators]"
                value={instance().restrict_room_creation_to_administrators ? "1" : "0"}>
                <option value="0">{t("All members", "Все участники")}</option>
                <option value="1">{t("Administrators only", "Только администраторы")}</option>
              </select>
            </label>
            <Button type="submit" disabled={saving()}>{t("Save server settings", "Сохранить настройки сервера")}</Button>
          </form>
        </Show>
        <AccountTools text={t} account={instance()} users={users()} currentUserId={props.currentUserId} refresh={async () => {
          await load();
          if (profile()) props.updated(profile()!.user, account());
        }} />
      </>}</Show>
      <Show when={status()}><div role="status">{status()}</div></Show>
      <Button variant="outline" onClick={props.logout}>{t("Sign out", "Выйти")}</Button>
    </DialogContent>
  </Dialog>;
}

export function CreateRoom(props: {
  text: Text;
  currentUserId: number;
  created: (roomId: number) => void;
  room?: RoomDetail;
  removed?: () => void;
}) {
  const t = props.text;
  const [kind, setKind] = createSignal<"opens" | "closeds" | "directs">("opens");
  const [people, setPeople] = createSignal<User[]>();
  const [error, setError] = createSignal("");
  const [busy, setBusy] = createSignal(false);
  let close: HTMLButtonElement | undefined;

  async function load() {
    setError("");
    setPeople(undefined);
    setKind(props.room?.kind === "closed" ? "closeds" : props.room?.kind === "direct" ? "directs" : "opens");
    try { setPeople((await api<{ users: User[] }>("/users")).users); }
    catch { setError(t("Could not load members.", "Не удалось загрузить участников.")); }
  }

  const includesCreator = () => kind() === "closeds" && !props.room;

  async function create(event: SubmitEvent) {
    event.preventDefault();
    if (kind() !== "opens" && !people()) return;
    setBusy(true);
    setError("");
    const data = new FormData(event.currentTarget as HTMLFormElement);
    const userIds = new Set(data.getAll("user_id").map(Number));
    if (includesCreator()) userIds.add(props.currentUserId);
    const input = { room: { name: data.get("name") }, user_ids: [...userIds] };
    try {
      const room = props.room;
      const response = await api<{ room_id: number }>(`/rooms/${kind()}${room ? `/${room.id}` : ""}`, {
        method: room ? "PATCH" : "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify(input),
      });
      close?.click();
      props.created(response.room_id);
    } catch { setError(t("Could not save the room.", "Не удалось сохранить комнату.")); }
    finally { setBusy(false); }
  }

  async function setInvolvement(event: SubmitEvent) {
    event.preventDefault();
    const room = props.room;
    if (!room) return;
    try {
      await api(`/rooms/${room.id}/involvement`, { method: "PATCH", body: new FormData(event.currentTarget as HTMLFormElement) });
      close?.click();
      props.created(room.id);
    } catch { setError(t("Could not save notifications.", "Не удалось сохранить уведомления.")); }
  }

  async function remove() {
    const room = props.room;
    if (!room || !confirm(t("Remove this room?", "Удалить эту комнату?"))) return;
    try {
      await api(`/rooms/${room.kind === "direct" ? "directs/" : ""}${room.id}`, { method: "DELETE" });
      close?.click();
      props.removed?.();
    } catch { setError(t("Could not remove the room.", "Не удалось удалить комнату.")); }
  }

  const title = () => props.room ? t("Room settings", "Настройки комнаты") : t("Create room", "Создать комнату");
  return <Dialog>
    <DialogTrigger render={part => <Button {...part} variant="ghost" size="icon-sm"
      aria-label={title()} onClick={event => {
        part.onClick?.(event);
        void load();
      }}>{props.room ? "⋯" : "＋"}</Button>} />
    <DialogContent class="settings-dialog" showCloseButton={false}>
      <DialogTitle>{title()}</DialogTitle>
      <DialogClose ref={node => { close = node; }} aria-label={t("Close", "Закрыть")} class="settings-close">×</DialogClose>
      <Show when={props.room}>{room => <form class="settings-form" onSubmit={setInvolvement}>
        <label>{t("Room notifications", "Уведомления комнаты")}
          <select name="involvement" value={room().involvement || "mentions"}>
            <option value="everything">{t("All messages", "Все сообщения")}</option>
            <option value="mentions">{t("Mentions only", "Только упоминания")}</option>
            <option value="nothing">{t("Muted", "Без уведомлений")}</option>
            <option value="invisible">{t("Hide room", "Скрыть комнату")}</option>
          </select>
        </label>
        <Button type="submit" variant="outline">{t("Save notifications", "Сохранить уведомления")}</Button>
      </form>}</Show>
      <Show when={!props.room || (props.room.can_administer && props.room.kind !== "direct")}>
      <form class="settings-form" onSubmit={create}>
        <label>{t("Room type", "Тип комнаты")}<select value={kind()} onChange={event => setKind(event.currentTarget.value as ReturnType<typeof kind>)}>
          <option value="opens">{t("Open room", "Открытая комната")}</option>
          <option value="closeds">{t("Private room", "Закрытая комната")}</option>
          <Show when={!props.room}><option value="directs">{t("Direct messages", "Личные сообщения")}</option></Show>
        </select></label>
        <Show when={kind() !== "directs"}><label>{t("Name", "Название")}<Input name="name" defaultValue={props.room?.name} required /></label></Show>
        <Show when={kind() !== "opens"}><fieldset class="room-people">
          <legend>{t("Members", "Участники")}</legend>
          <For each={people()}>{person => {
            const creator = () => includesCreator() && person.id === props.currentUserId;
            return <label><input type="checkbox" name="user_id" value={person.id} disabled={creator()}
              checked={creator() || props.room?.members.some(member => member.id === person.id)} /> {person.name}</label>;
          }}</For>
        </fieldset></Show>
        <Button type="submit" disabled={busy() || (kind() !== "opens" && !people())}>{props.room ? t("Save room", "Сохранить комнату") : t("Create", "Создать")}</Button>
      </form>
      </Show>
      <Show when={props.room?.can_administer}><Button variant="destructive" onClick={remove}>
        {t("Remove room", "Удалить комнату")}
      </Button></Show>
      <Show when={error()}><div role="alert">{error()}</div></Show>
    </DialogContent>
  </Dialog>;
}
