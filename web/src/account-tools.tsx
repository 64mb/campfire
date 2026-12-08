import { createEffect, createSignal, For, Show } from "solid-js";
import { api, type User } from "./api";
import { Icon } from "./icons";
import { UserAvatar } from "./user-avatar";
import { Button } from "~/components/ui/button";
import { Input } from "~/components/ui/input";

export { NotificationSettings } from "./notification-settings";

type Text = (en: string, ru: string) => string;

export interface AccountToolsAccount {
  invite_url: string;
  can_administer: boolean;
  logo_url?: string | null;
  logo_attached?: boolean;
  custom_styles?: string | null;
}

export interface AccountUser extends User {
  role: NonNullable<User["role"]>;
  status: string;
}

interface Bot {
  user: User;
  bot_key: string;
  rooms: { id: number; name: string }[];
  webhook_url?: string | null;
}

function qrPath(url: string) {
  const bytes = new TextEncoder().encode(url);
  const base64 = btoa(Array.from(bytes, byte => String.fromCharCode(byte)).join(""));
  return "/qr_code/" + base64.replace(/\+/g, "-").replace(/\//g, "_").replace(/=+$/, "");
}

export function AccountTools(props: {
  section: () => "account" | "members" | "bots" | "styles" | "profile" | "notifications";
  text: Text;
  account: AccountToolsAccount;
  users: AccountUser[];
  currentUserId: number;
  refresh: () => Promise<void>;
}) {
  const t = props.text;
  const [busy, setBusy] = createSignal(false);
  const [status, setStatus] = createSignal("");
  const [showQr, setShowQr] = createSignal(false);
  const [bots, setBots] = createSignal<Bot[]>();
  const [botLoadError, setBotLoadError] = createSignal(false);
  let loadingBots = false;
  const [editingBot, setEditingBot] = createSignal<number>();
  const [addingBot, setAddingBot] = createSignal(false);

  async function change(action: () => Promise<void>) {
    setBusy(true);
    setStatus("");
    try {
      await action();
      setStatus(t("Saved", "Сохранено"));
    } catch { setStatus(t("Could not save changes.", "Не удалось сохранить изменения.")); }
    finally { setBusy(false); }
  }

  async function accountChange(path: string, method: string, body?: BodyInit) {
    await change(async () => {
      await api(path, { method, body });
      await props.refresh();
    });
  }

  async function loadBots() {
    if (loadingBots) return;
    loadingBots = true;
    setBotLoadError(false);
    try {
      setBots((await api<{ bots: Bot[] }>("/account/bots")).bots);
    } catch { setBotLoadError(true); }
    finally { loadingBots = false; }
  }

  createEffect(() => props.section(), section => {
    if (section === "bots" && props.account.can_administer && !bots()) void loadBots();
  });

  function botChange(path: string, method: string, body?: BodyInit) {
    return change(async () => {
      await api(path, { method, body });
      const result = await api<{ bots: Bot[] }>("/account/bots");
      setBots(result.bots);
      setBotLoadError(false);
      setAddingBot(false);
      setEditingBot(undefined);
    });
  }

  function memberRole(user: AccountUser, role: string) {
    const body = new URLSearchParams({ "user[role]": role });
    return accountChange(`/account/users/${user.id}`, "PATCH", body);
  }

  async function copyInvite() {
    try {
      await navigator.clipboard.writeText(props.account.invite_url);
      setStatus(t("Invite link copied.", "Ссылка-приглашение скопирована."));
    } catch {
      setStatus(t("Select the invite link to copy it.", "Выделите ссылку-приглашение, чтобы скопировать ее."));
    }
  }

  function saveBot(event: SubmitEvent, bot?: Bot) {
    event.preventDefault();
    const form = event.currentTarget as HTMLFormElement;
    const body = new FormData(form);
    const avatar = body.get("user[avatar]");
    if (avatar instanceof File && !avatar.name) body.delete("user[avatar]");
    if (!bot && !body.get("user[webhook_url]")) body.delete("user[webhook_url]");
    void botChange(bot ? `/account/bots/${bot.user.id}` : "/account/bots", bot ? "PATCH" : "POST", body);
  }

  function BotForm(formProps: { bot?: Bot }) {
    return <form class="grid gap-3" onSubmit={event => saveBot(event, formProps.bot)}>
      <label class="grid gap-1">{t("Bot name", "Имя бота")}
        <Input name="user[name]" defaultValue={formProps.bot?.user.name ?? ""} required />
      </label>
      <label class="grid gap-1">{t("Webhook URL", "URL вебхука")}
        <Input name="user[webhook_url]" type="url" defaultValue={formProps.bot?.webhook_url ?? ""} />
      </label>
      <label class="grid gap-1">{t("Avatar", "Аватар")}<Input name="user[avatar]" type="file" accept="image/*" /></label>
      <Button type="submit" class="justify-self-start" disabled={busy()}><Icon name="save" />{t("Save bot", "Сохранить бота")}</Button>
    </form>;
  }

  return <div class="grid gap-5">
    <Show when={props.section() === "account"}><section class="grid gap-2">
      <label class="grid gap-1 font-semibold"><span class="flex items-center gap-2"><Icon name="link" size="compact" />{t("Invite link", "Ссылка-приглашение")}</span>
        <Input readonly value={props.account.invite_url} onFocus={event => event.currentTarget.select()} />
      </label>
      <div class="flex flex-wrap gap-2">
        <Button type="button" variant="outline" size="sm" onClick={copyInvite}><Icon name="copy" />{t("Copy", "Копировать")}</Button>
        <Button type="button" variant="outline" size="sm" aria-expanded={showQr() ? "true" : "false"} onClick={() => setShowQr(shown => !shown)}>
          <Icon name="qrCode" />{t("QR code", "QR-код")}
        </Button>
        <Show when={props.account.can_administer}>
          <Button type="button" variant="outline" size="sm" disabled={busy()} onClick={() => {
            if (confirm(t("Replace the current invite link?", "Заменить текущую ссылку-приглашение?"))) {
              void accountChange("/account/join_code", "POST");
            }
          }}><Icon name="refresh" />{t("Reset link", "Обновить ссылку")}</Button>
        </Show>
      </div>
      <Show when={showQr()}><img class="size-44 rounded-lg bg-white p-2" src={qrPath(props.account.invite_url)}
        alt={t("QR code for the invite link", "QR-код ссылки-приглашения")} /></Show>
    </section></Show>

    <Show when={props.section() === "members"}>
      <ul class="grid gap-2">
        <For each={props.users}>{person => <li class="flex flex-wrap items-center justify-between gap-2 rounded-lg border p-2">
          <div class="flex items-center gap-2"><UserAvatar person={person} /><div class="grid">
            <span class="font-medium">{person.name}</span>
            <span class="text-xs text-muted-foreground">{person.status === "banned" ? t("Banned", "Заблокирован")
              : person.role === "administrator" ? t("Administrator", "Администратор") : t("Member", "Участник")}</span>
          </div></div>
          <Show when={props.account.can_administer && person.id !== props.currentUserId}>
            <div class="flex flex-wrap gap-2">
              <Show when={person.status === "banned"} fallback={<>
                <Button type="button" variant="outline" size="sm" disabled={busy()} onClick={() => memberRole(person,
                  person.role === "administrator" ? "member" : "administrator")}>
                  <Icon name={person.role === "administrator" ? "user" : "shieldCheck"} size="compact" />
                  {person.role === "administrator" ? t("Make member", "Сделать участником") : t("Make admin", "Сделать администратором")}
                </Button>
                <Button type="button" variant="ghost" size="sm" disabled={busy()} onClick={() => {
                  if (confirm(t(`Remove ${person.name} from this server?`, `Удалить ${person.name} с сервера?`))) {
                    void accountChange(`/account/users/${person.id}`, "DELETE");
                  }
                }}><Icon name="userMinus" size="compact" />{t("Remove", "Удалить")}</Button>
                <Button type="button" variant="destructive" size="sm" disabled={busy()} onClick={() => {
                  if (confirm(t(`Ban ${person.name} and delete their messages?`, `Заблокировать ${person.name} и удалить его сообщения?`))) {
                    void accountChange(`/users/${person.id}/ban`, "POST");
                  }
                }}><Icon name="ban" size="compact" />{t("Ban", "Заблокировать")}</Button>
              </>}>
                <Button type="button" variant="outline" size="sm" disabled={busy()} onClick={() => accountChange(`/users/${person.id}/ban`, "DELETE")}>
                  <Icon name="check" size="compact" />{t("Unban", "Разблокировать")}
                </Button>
              </Show>
            </div>
          </Show>
        </li>}</For>
      </ul>
    </Show>

    <Show when={props.account.can_administer}>
      <Show when={props.section() === "account" && props.account.logo_attached}>
        <div class="flex items-center gap-3">
          <Show when={props.account.logo_url}>
            <img class="size-9 rounded-lg object-cover" src={props.account.logo_url ?? undefined} alt={t("Server logo", "Логотип сервера")} />
          </Show>
          <Button type="button" variant="outline" disabled={busy()} onClick={() => accountChange("/account/logo", "DELETE")}>
            <Icon name="trash" />{t("Remove server logo", "Удалить логотип сервера")}
          </Button>
        </div>
      </Show>

      <div hidden={props.section() !== "bots"}>
        <div class="grid gap-2">
          <Show when={botLoadError()}><p role="status">{t("Could not load bots.", "Не удалось загрузить ботов.")}</p></Show>
          <For each={bots()}>{bot => <section class="grid gap-3 rounded-lg border p-3">
            <h4 class="font-medium">{bot.user.name}</h4>
            <label class="grid gap-1 text-sm">{t("Bot key", "Ключ бота")}
              <Input readonly value={bot.bot_key} onFocus={event => event.currentTarget.select()} />
            </label>
            <Show when={bot.rooms.length}><p class="text-sm text-muted-foreground">{bot.rooms.map(room => room.name).join(", ")}</p></Show>
            <div class="flex flex-wrap gap-2">
              <Button type="button" variant="outline" size="sm" disabled={busy()} onClick={() =>
                setEditingBot(id => id === bot.user.id ? undefined : bot.user.id)}><Icon name="edit" />{t("Edit", "Изменить")}</Button>
              <Button type="button" variant="outline" size="sm" disabled={busy()} onClick={() => {
                if (confirm(t("Reset the key used by this bot?", "Обновить ключ этого бота?"))) {
                  void botChange(`/account/bots/${bot.user.id}/key`, "PATCH");
                }
              }}><Icon name="refresh" />{t("Reset key", "Обновить ключ")}</Button>
              <Button type="button" variant="ghost" size="sm" disabled={busy()} onClick={() => {
                if (confirm(t(`Remove ${bot.user.name}?`, `Удалить ${bot.user.name}?`))) {
                  void botChange(`/account/bots/${bot.user.id}`, "DELETE");
                }
              }}><Icon name="trash" />{t("Remove", "Удалить")}</Button>
            </div>
            <Show when={editingBot() === bot.user.id}><BotForm bot={bot} /></Show>
          </section>}</For>
          <Button type="button" class="justify-self-start" variant="outline" size="sm" aria-expanded={addingBot() ? "true" : "false"}
            onClick={() => setAddingBot(shown => !shown)}><Icon name="plus" />{t("Add bot", "Добавить бота")}</Button>
          <Show when={addingBot()}><BotForm /></Show>
        </div>
      </div>

      <div hidden={props.section() !== "styles"}>
        <form class="grid gap-2" onSubmit={event => {
          event.preventDefault();
          void accountChange("/account/custom_styles", "PATCH", new FormData(event.currentTarget as HTMLFormElement));
        }}>
          <label class="grid gap-1"><span class="flex items-center gap-2"><Icon name="code" size="compact" />{t("Custom CSS", "Пользовательский CSS")}</span>
            <textarea name="account[custom_styles]" class="min-h-28 rounded-lg border bg-transparent p-2 font-mono text-sm"
              value={props.account.custom_styles ?? ""} />
          </label>
          <Button type="submit" class="justify-self-start" disabled={busy()}><Icon name="save" />{t("Save styles", "Сохранить стили")}</Button>
        </form>
      </div>
    </Show>
    <Show when={status()}><p role="status" class="text-sm">{status()}</p></Show>
  </div>;
}
