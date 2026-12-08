import { createEffect, createSignal, createUniqueId, For, Show } from "solid-js";
import { AccountTools, NotificationSettings, type AccountToolsAccount, type AccountUser } from "./account-tools";
import { api, type RoomDetail, type User } from "./api";
import { Icon } from "./icons";
import { UserAvatar } from "./user-avatar";
import { Button } from "~/components/ui/button";
import { Checkbox } from "~/components/ui/checkbox";
import { Dialog, DialogClose, DialogContent, DialogTitle, DialogTrigger } from "~/components/ui/dialog";
import { Input } from "~/components/ui/input";
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from "~/components/ui/select";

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

function SettingsSelect<T extends string>(props: {
  label: string;
  icon?: Parameters<typeof Icon>[0]["name"];
  options: { value: T; label: string; icon?: Parameters<typeof Icon>[0]["name"] }[];
  name?: string;
  defaultValue?: T;
  value?: T;
  onValueChange?: (value: T) => void;
}) {
  const id = createUniqueId();
  return <div class="grid gap-[.45rem]">
    <label id={`${id}-label`} for={id}><span class="flex items-center gap-2"><Show when={props.icon}>{icon => <Icon name={icon()} size="compact" />}</Show>{props.label}</span></label>
    <Select<T> name={props.name} multiple={false} defaultValue={props.defaultValue} value={props.value}
      itemToLabel={value => props.options.find(option => option.value === value)?.label ?? ""}
      onValueChange={value => { if (value !== null) props.onValueChange?.(value); }}>
      <SelectTrigger id={id} aria-labelledby={`${id}-label`} class="w-full">
        <SelectValue>{state => <>
          <Show when={props.options.find(option => option.value === state.value)?.icon}>{icon => <Icon name={icon()} />}</Show>
          {state.label}
        </>}</SelectValue>
      </SelectTrigger>
      <SelectContent>
        <For each={props.options}>{option => <SelectItem value={option.value} label={option.label}><Show when={option.icon}>{icon => <Icon name={icon()} />}</Show>{option.label}</SelectItem>}</For>
      </SelectContent>
    </Select>
  </div>;
}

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
  const [tab, setTab] = createSignal<"profile" | "account" | "notifications" | "members" | "bots" | "styles">("profile");
  const [saving, setSaving] = createSignal(false);
  const [status, setStatus] = createSignal("");
  const [showPassword, setShowPassword] = createSignal(false);
  const [avatarFileName, setAvatarFileName] = createSignal("");
  const avatarFileStatus = createUniqueId();
  let avatarInput: HTMLInputElement | undefined;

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
        setAvatarFileName("");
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

  return <Dialog container={document.body}>
    <DialogTrigger render={part => <Button {...part} variant="ghost" size="icon"
      aria-label={t("Settings", "Настройки")} onClick={event => {
        part.onClick?.(event);
        setStatus("");
        setShowPassword(false);
        void load();
      }}><Icon name="settings" /></Button>} />
    <DialogContent class="settings-dialog settings-dialog-wide" showCloseButton={false}>
      <DialogTitle>{t("Settings", "Настройки")}</DialogTitle>
      <DialogClose aria-label={t("Close settings", "Закрыть настройки")} class="settings-close grid place-items-center">
        <Icon name="close" />
      </DialogClose>
      <div class="settings-tabs flex-wrap">
        <Button type="button" variant={tab() === "profile" ? "secondary" : "ghost"} aria-pressed={tab() === "profile" ? "true" : "false"} onClick={() => setTab("profile")}>
          <Icon name="user" />{t("Profile", "Профиль")}
        </Button>
        <Button type="button" variant={tab() === "account" ? "secondary" : "ghost"} aria-pressed={tab() === "account" ? "true" : "false"} onClick={() => setTab("account")}>
          <Icon name="globe" />{t("Server", "Сервер")}
        </Button>
        <Button type="button" variant={tab() === "notifications" ? "secondary" : "ghost"} aria-pressed={tab() === "notifications" ? "true" : "false"} onClick={() => setTab("notifications")}>
          <Icon name="bell" />{t("Notifications", "Уведомления")}
        </Button>
        <Show when={account()}>
          <Button type="button" variant={tab() === "members" ? "secondary" : "ghost"} aria-pressed={tab() === "members" ? "true" : "false"} onClick={() => setTab("members")}>
            <Icon name="users" />{t("Members", "Участники")}
          </Button>
        </Show>
        <Show when={account()?.can_administer}>
          <Button type="button" variant={tab() === "bots" ? "secondary" : "ghost"} aria-pressed={tab() === "bots" ? "true" : "false"} onClick={() => setTab("bots")}>
            <Icon name="bot" />{t("Bots", "Боты")}
          </Button>
          <Button type="button" variant={tab() === "styles" ? "secondary" : "ghost"} aria-pressed={tab() === "styles" ? "true" : "false"} onClick={() => setTab("styles")}>
            <Icon name="code" />{t("Custom styles", "Пользовательские стили")}
          </Button>
        </Show>
      </div>
      <Show when={tab() === "notifications"}><NotificationSettings text={t} vapidPublicKey={props.vapidPublicKey} /></Show>
      <Show when={tab() === "profile" && profile()}>{person => <form class="settings-form" onSubmit={event => update(event, "/profile")}>
        <label><span class="flex items-center gap-2"><Icon name="user" size="compact" />{t("Name", "Имя")}</span><Input name="user[name]" defaultValue={person().user.name} required /></label>
        <label><span class="flex items-center gap-2"><Icon name="mail" size="compact" />{t("Email", "Почта")}</span><Input name="user[email_address]" type="email" defaultValue={person().user.email_address} required /></label>
        <label><span class="flex items-center gap-2"><Icon name="lock" size="compact" />{t("New password", "Новый пароль")}</span><span class="password">
          <Input name="user[password]" autocomplete="new-password" type={showPassword() ? "text" : "password"} />
          <Button type="button" variant="ghost" size="icon" aria-label={showPassword() ? t("Hide password", "Скрыть пароль") : t("Show password", "Показать пароль")} aria-pressed={showPassword() ? "true" : "false"} onClick={() => setShowPassword(previous => !previous)}>
            <Icon name={showPassword() ? "eyeOff" : "eye"} />
          </Button>
        </span></label>
        <label><span class="flex items-center gap-2"><Icon name="text" size="compact" />{t("Bio", "О себе")}</span><textarea name="user[bio]" rows={2}>{person().user.bio ?? ""}</textarea></label>
        <div class="grid gap-[.45rem]">
          <span class="flex items-center gap-2"><Icon name="image" size="compact" />{t("Avatar", "Аватар")}</span>
          <input type="file" name="user[avatar]" accept="image/*" hidden
            ref={input => { avatarInput = input; setAvatarFileName(""); }}
            onChange={event => setAvatarFileName(event.currentTarget.files?.[0]?.name ?? "")} />
          <div class="flex flex-wrap items-center gap-2">
            <Button type="button" variant="outline" disabled={saving()} aria-describedby={avatarFileStatus} onClick={() => avatarInput?.click()}>
              <Icon name="image" size="compact" />{t("Choose photo", "Выбрать фото")}
            </Button>
            <Show when={person().avatar_attached}><Button type="button" variant="outline" disabled={saving()} onClick={removeAvatar}>
              <Icon name="trash" size="compact" />{t("Remove avatar", "Удалить аватар")}
            </Button></Show>
          </div>
          <span id={avatarFileStatus} class={avatarFileName() ? "break-all text-sm text-muted-foreground" : "sr-only"}
            role="status">{avatarFileName()}</span>
        </div>
        <Button type="submit" disabled={saving()}><Icon name="save" />{t("Save profile", "Сохранить профиль")}</Button>
      </form>}</Show>
      <Show when={tab() !== "profile" && tab() !== "notifications" && account()}>{instance => <>
        <Show when={instance().can_administer}><div hidden={tab() !== "account"}>
          <form class="settings-form" onSubmit={event => update(event, "/account")}>
            <label><span class="flex items-center gap-2"><Icon name="globe" size="compact" />{t("Server name", "Название сервера")}</span><Input name="account[name]" defaultValue={instance().name} required /></label>
            <label><span class="flex items-center gap-2"><Icon name="image" size="compact" />{t("Server logo", "Логотип сервера")}</span><Input name="account[logo]" type="file" accept="image/*" /></label>
            <SettingsSelect icon="plus" label={t("Room creation", "Создание комнат")}
              name="account[settings][restrict_room_creation_to_administrators]"
              defaultValue={instance().restrict_room_creation_to_administrators ? "1" : "0"}
              options={[
                { value: "0", label: t("All members", "Все участники") },
                { value: "1", label: t("Administrators only", "Только администраторы") },
              ]} />
            <Button type="submit" disabled={saving()}><Icon name="save" />{t("Save server settings", "Сохранить настройки сервера")}</Button>
          </form>
        </div></Show>
        <AccountTools section={tab} text={t} account={instance()} users={users()} currentUserId={props.currentUserId} refresh={async () => {
          await load();
          if (profile()) props.updated(profile()!.user, account());
        }} />
      </>}</Show>
      <Show when={status()}><div role="status">{status()}</div></Show>
      <Button variant="outline" onClick={props.logout}><Icon name="logout" />{t("Sign out", "Выйти")}</Button>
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
  const [roomTab, setRoomTab] = createSignal<"general" | "members">("general");
  const [error, setError] = createSignal("");
  const [busy, setBusy] = createSignal(false);
  let close: HTMLButtonElement | undefined;

  async function load() {
    setError("");
    setPeople(undefined);
    setRoomTab("general");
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
  const hasMembersTab = () => Boolean(props.room?.can_administer && props.room.kind !== "direct" && kind() !== "opens");
  const roomTypes = () => {
    const options: { value: ReturnType<typeof kind>; label: string; icon: "hash" | "lock" | "message" }[] = [
      { value: "opens", label: t("Open room", "Открытая комната"), icon: "hash" },
      { value: "closeds", label: t("Private room", "Закрытая комната"), icon: "lock" },
    ];
    if (!props.room) options.push({ value: "directs", label: t("Direct messages", "Личные сообщения"), icon: "message" });
    return options;
  };
  return <Dialog container={document.body}>
    <DialogTrigger render={part => <Button {...part} variant="ghost" size="icon-sm"
      aria-label={title()} onClick={event => {
        part.onClick?.(event);
        void load();
      }}><Icon name={props.room ? "more" : "plus"} /></Button>} />
    <DialogContent class="settings-dialog" showCloseButton={false}>
      <DialogTitle class="flex items-center gap-2"><Icon name={props.room ? "settings" : "plus"} />{title()}</DialogTitle>
      <DialogClose ref={node => { close = node; }} aria-label={t("Close", "Закрыть")} class="settings-close grid place-items-center">
        <Icon name="close" />
      </DialogClose>
      <Show when={hasMembersTab()}>
        <div class="settings-tabs flex-wrap">
          <Button type="button" variant={roomTab() === "general" ? "secondary" : "ghost"} aria-pressed={roomTab() === "general" ? "true" : "false"} onClick={() => setRoomTab("general")}>
            <Icon name="settings" />{t("General", "Общие")}
          </Button>
          <Button type="button" variant={roomTab() === "members" ? "secondary" : "ghost"} aria-pressed={roomTab() === "members" ? "true" : "false"} onClick={() => setRoomTab("members")}>
            <Icon name="users" />{t("Members", "Участники")}
          </Button>
        </div>
      </Show>
      <Show when={props.room}>{room => <div hidden={roomTab() === "members"}><form class="settings-form" onSubmit={setInvolvement}>
        <SettingsSelect icon="bell" label={t("Room notifications", "Уведомления комнаты")} name="involvement"
          defaultValue={room().involvement || "mentions"}
          options={[
            { value: "everything", label: t("All messages", "Все сообщения"), icon: "bell" },
            { value: "mentions", label: t("Mentions only", "Только упоминания"), icon: "at" },
            { value: "nothing", label: t("Muted", "Без уведомлений"), icon: "bellOff" },
            { value: "invisible", label: t("Hide room", "Скрыть комнату"), icon: "eyeOff" },
          ]} />
        <Button type="submit" variant="outline"><Icon name="save" />{t("Save notifications", "Сохранить уведомления")}</Button>
      </form></div>}</Show>
      <Show when={!props.room || (props.room.can_administer && props.room.kind !== "direct")}>
      <form class="settings-form" onSubmit={create}>
        <div hidden={roomTab() === "members"}><div class="settings-form">
          <SettingsSelect icon="hash" label={t("Room type", "Тип комнаты")} value={kind()} onValueChange={setKind} options={roomTypes()} />
          <Show when={kind() !== "directs"}><label><span class="flex items-center gap-2"><Icon name="text" size="compact" />{t("Name", "Название")}</span><Input name="name" defaultValue={props.room?.name} required onInvalid={() => setRoomTab("general")} /></label></Show>
        </div></div>
        <Show when={kind() !== "opens"}><div hidden={hasMembersTab() && roomTab() !== "members"}><fieldset class="room-people">
          <legend><span class="flex items-center gap-2"><Icon name="users" size="compact" />{t("Members", "Участники")}</span></legend>
          <For each={people()}>{person => {
            const id = createUniqueId();
            const creator = () => includesCreator() && person.id === props.currentUserId;
            const initialChecked = () => creator() || Boolean(props.room?.members.some(member => member.id === person.id));
            const [checked, setChecked] = createSignal(initialChecked());
            createEffect(initialChecked, value => { setChecked(value); });
            return <label for={id}>
              <Checkbox id={id} name="user_id" value={String(person.id)} disabled={creator()}
                checked={checked()} onCheckedChange={setChecked} />
              <UserAvatar person={person} />
              {person.name}
            </label>;
          }}</For>
        </fieldset></div></Show>
        <Button type="submit" disabled={busy() || (kind() !== "opens" && !people())}>
          <Icon name={props.room ? "save" : "plus"} />
          {props.room ? t("Save room", "Сохранить комнату") : t("Create", "Создать")}
        </Button>
      </form>
      </Show>
      <Show when={props.room?.can_administer && roomTab() === "general"}><Button variant="destructive" onClick={remove}>
        <Icon name="trash" />{t("Remove room", "Удалить комнату")}
      </Button></Show>
      <Show when={error()}><div role="alert">{error()}</div></Show>
    </DialogContent>
  </Dialog>;
}
