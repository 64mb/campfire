import { Icon } from "./icons";
import { createEffect, createSignal, flush, For, onCleanup, Show } from "solid-js";
import { render } from "@solidjs/web";
import { Button } from "~/components/ui/button";
import { UserAvatar } from "./user-avatar";
import { Input } from "~/components/ui/input";
import { api, RequestError, type Attachment, type Message, type MessagePage, type Room, type RoomDetail, type User } from "./api";
import { RichComposeDialog } from "./rich-editor";
import { currentSubscription } from "./notification-settings";
import { MessageBody } from "./message-body";
import { MessageActions } from "./message-actions";
import { CreateRoom, Settings } from "./settings";
import { VoiceControls } from "./voice";
import { HistoryWindow, messageOrder, overlapsOpeningPage, refreshExtensions, TimelineRequests } from "./timeline";
import "./style.css";

type Language = "en" | "ru";
const initialLanguage = (): Language =>
  localStorage.getItem("campfire-language") === "ru" ||
    (!localStorage.getItem("campfire-language") && /^ru\b/i.test(navigator.language)) ? "ru" : "en";

function App() {
  const [darkTheme, setDarkTheme] = createSignal(localStorage.getItem("campfire-theme") !== "light");
  function applyTheme(dark: boolean) {
    document.documentElement.classList.toggle("dark", dark);
    document.querySelector('meta[name="theme-color"]')?.setAttribute("content", dark ? "#171717" : "#ffffff");
  }
  applyTheme(darkTheme());

  const [language, setLanguage] = createSignal(initialLanguage());
  const text = (en: string, ru: string) => language() === "ru" ? ru : en;
  const [server, setServer] = createSignal<{ initialized: boolean; name: string | null; logo_url: string | null; logo_attached?: boolean; custom_styles?: string | null; vapid_public_key?: string | null; editor_module_url?: string; editor_stylesheet_url?: string }>();
  const invite = location.pathname.match(/^\/join\/([^/]+)\/?$/)?.[1];
  const [inviteName, setInviteName] = createSignal<string>();
  const editorAssets = () => {
    const { editor_module_url, editor_stylesheet_url } = server() ?? {};
    if (editor_module_url && editor_stylesheet_url) return { editor_module_url, editor_stylesheet_url };
  };
  const registering = () => server()?.initialized === false || Boolean(invite && inviteName());
  const accountName = () => inviteName() || server()?.name || "Campfire";
  const logo = () => <Show when={server()?.logo_attached && server()?.logo_url} fallback={<span class="brand-mark brand-symbol"><Icon name="flame" /></span>}>
    {url => {
      const thumbnail = () => {
        const path = new URL(url(), document.baseURI);
        path.searchParams.set("size", "small");
        return path.href;
      };
      return <img class="brand-mark" src={thumbnail()} alt="" width="29" height="29" />;
    }}
  </Show>;
  const [user, setUser] = createSignal<User>();
  const [ready, setReady] = createSignal(false);
  const [busy, setBusy] = createSignal(false);
  const [error, setError] = createSignal("");
  const [showPassword, setShowPassword] = createSignal(false);
  const [rooms, setRooms] = createSignal<Room[]>([]);
  const [selected, setSelected] = createSignal<number>();
  const [messages, setMessages] = createSignal<Message[]>([]);
  const [before, setBefore] = createSignal<number | null>(null);
  const [after, setAfter] = createSignal<number | null>(null);
  const [socketRoom, setSocketRoom] = createSignal<number>();
  const [nav, setNav] = createSignal(false);
  const [detail, setDetail] = createSignal<RoomDetail>();
  const members = () => detail()?.members ?? [];
  const [preview, setPreview] = createSignal<Attachment>();
  const [drafts, setDrafts] = createSignal<Record<number, string>>({});
  const pendingSends = new Map<number, { key: string; body: string; file?: File }>();
  const [attachment, setAttachment] = createSignal<File>();
  const [searchOpen, setSearchOpen] = createSignal(false);
  const [results, setResults] = createSignal<Message[]>();
  let session = 0;
  let loadingInitialRooms = false;
  let request = 0;
  let searchRequest = 0;
  let timeline: HTMLDivElement | undefined;
  let navTrigger: HTMLButtonElement | undefined;
  let navClose: HTMLButtonElement | undefined;
  let upload: HTMLInputElement | undefined;

  const room = () => rooms().find(item => item.id === selected());
  const locale = () => language() === "ru" ? "ru-RU" : "en-GB";
  const localTime = (date: string) => new Date(date).toLocaleTimeString(locale(), {
    hour: "2-digit", minute: "2-digit", hourCycle: "h23",
  });

  function selectLanguage(next: Language) {
    setLanguage(next);
    document.documentElement.lang = next;
    localStorage.setItem("campfire-language", next);
  }

  function report(cause: unknown) {
    setError(cause instanceof RequestError && cause.status === 401
      ? text("Sign-in required", "Войдите в аккаунт")
      : text("Could not complete the request. Try again.", "Не удалось выполнить запрос. Попробуйте ещё раз."));
  }

  async function loadRooms() {
    const token = session;
    const data = await api<{ rooms: Room[]; last_room_id?: number }>("/rooms");
    if (token !== session) return;
    setRooms(data.rooms);
    return data;
  }

  async function historyPage(id: number, anchor?: number) {
    const endpoint = `/rooms/${id}/messages`;
    if (anchor) {
      try {
        return await api<MessagePage>(`${endpoint}?around=${anchor}`);
      } catch (cause) {
        if (!(cause instanceof RequestError && cause.status === 404)) throw cause;
      }
    }
    return api<MessagePage>(endpoint);
  }

  let requests = new TimelineRequests();
  let historyWindow = new HistoryWindow();
  function updateCursors() {
    setBefore(historyWindow.before);
    setAfter(historyWindow.after);
    const id = selected();
    if (historyWindow.needsReload && id !== undefined) void openRoom(id, false, roomAnchor).catch(report);
  }

  function removeMessage(id: number) {
    historyWindow.remove(id);
    setMessages(items => items.filter(item => item.id !== id));
    updateCursors();
  }

  let roomAnchor: number | undefined;
  async function openRoom(id: number, navigate = true, anchor?: number) {
    const token = ++request;
    const previous = selected();
    if (previous !== undefined && pendingSends.get(previous)?.file) pendingSends.delete(previous);
    requests = new TimelineRequests();
    historyWindow = new HistoryWindow();
    roomAnchor = anchor;
    setSelected(id);
    setMessages([]);
    setBefore(null);
    setAfter(null);
    setSocketRoom(undefined);
    setAttachment(undefined);
    setDetail(undefined);
    closeNav();
    if (navigate) history.pushState(null, "", `/rooms/${id}${anchor ? `#message-${anchor}` : ""}`);
    const version = requests.begin();
    const [page, detail] = await Promise.all([
      historyPage(id, anchor),
      api<{ room: RoomDetail }>(`/rooms/${id}`).catch(() => undefined),
    ]);
    if (token !== request) return;
    append(historyWindow.apply(page).filter(message => requests.current(version, message.id)));
    updateCursors();
    setDetail(detail?.room);
    setSocketRoom(id);
    if (detail) {
      void api(`/rooms/${id}/read`, { method: "POST" }).then(() => {
        if (token !== request) return;
        setRooms(previous => previous.map(item => item.id === id ? { ...item, unread: false } : item));
      }).catch(() => undefined);
    }
    requestAnimationFrame(() => {
      if (token !== request) return;
      const target = anchor && document.getElementById(`message-${anchor}`);
      if (target) target.scrollIntoView({ block: "center" });
      else if (timeline) timeline.scrollTop = timeline.scrollHeight;
    });
  }

  const roomFromPath = () => Number(location.pathname.match(/^\/rooms\/(\d+)/)?.[1]);
  const anchorFromPath = () => Number(location.hash.match(/^#message-(\d+)$/)?.[1] ??
    location.pathname.match(/^\/rooms\/\d+\/messages\/(\d+)\/?$/)?.[1]) || undefined;
  const firstRoom = (available: Room[]) => available.find(item => item.involvement !== "invisible")?.id;
  async function enter(current: User) {
    const token = ++session;
    loadingInitialRooms = true;
    setUser(current);
    const data = await loadRooms().finally(() => {
      if (token === session) loadingInitialRooms = false;
    });
    if (!data) return;
    const pathRoom = data.rooms.find(item => item.id === roomFromPath())?.id;
    const remembered = data.rooms.find(item => item.id === data.last_room_id && item.involvement !== "invisible")?.id;
    const id = pathRoom ?? remembered ?? firstRoom(data.rooms);
    if (id !== undefined) await openRoom(id, false, pathRoom === id ? anchorFromPath() : undefined);
  }

  async function login(event: SubmitEvent) {
    event.preventDefault();
    setBusy(true);
    setError("");
    try {
      const body = new FormData(event.currentTarget as HTMLFormElement);
      const endpoint = registering() ? invite ? `/join/${invite}` : "/first_run" : "/session";
      const data = await api<{ user: User }>(endpoint, { method: "POST", body });
      if (registering()) {
        setServer(previous => previous ? { ...previous, initialized: true } : previous);
        setInviteName(undefined);
        history.replaceState(null, "", "/");
      }
      await enter(data.user);
    } catch (cause) {
      if (cause instanceof RequestError && cause.status === 401) {
        setError(text("Incorrect email or password", "Неверная почта или пароль"));
      } else report(cause);
    } finally { setBusy(false); }
  }

  async function logout() {
    try {
      const subscription = await currentSubscription().catch(() => undefined);
      const body = subscription ? new URLSearchParams({ push_subscription_endpoint: subscription.endpoint }) : undefined;
      await api("/session", { method: "DELETE", body });
      if (subscription) void subscription.unsubscribe().catch(() => undefined);
      ++session;
      ++request;
      ++searchRequest;
      setSearchOpen(false);
      setResults(undefined);
      setPreview(undefined);
      setError("");
      closeNav();
      setUser(undefined);
      setSelected(undefined);
      setSocketRoom(undefined);
      setRooms([]);
      setMessages([]);
      setDetail(undefined);
      setDrafts({});
      pendingSends.clear();
      setBusy(false);
      setAttachment(undefined);
      setShowPassword(false);
      history.replaceState(null, "", "/");
    } catch (cause) { report(cause); }
  }

  function append(incoming: Message[], keep: (message: Message) => boolean = () => true) {
    setMessages(previous => {
      const byId = new Map(previous.filter(keep).map(message => [message.id, message]));
      for (const message of incoming) byId.set(message.id, message);
      return [...byId.values()].sort(messageOrder);
    });
  }

  function rememberReadingPosition() {
    const log = timeline;
    if (!log) return;
    const viewport = log.getBoundingClientRect();
    const visible: { id: string; bottom: number }[] = [];
    for (const row of log.querySelectorAll(":scope > article")) {
      const bounds = row.getBoundingClientRect();
      if (bounds.top >= viewport.bottom) break;
      if (bounds.bottom > viewport.top) visible.push({ id: row.id, bottom: bounds.bottom });
    }
    return () => {
      flush();
      // the refreshed page can replace nodes, delete a row or hide its author header
      for (const { id, bottom } of visible) {
        const row = document.getElementById(id);
        if (row && log.contains(row)) {
          log.scrollTop += row.getBoundingClientRect().bottom - bottom;
          break;
        }
      }
    };
  }

  async function paginate(direction: "before" | "after") {
    const id = selected();
    const current = direction === "before" ? before : after;
    const cursor = current();
    if (id === undefined || cursor === null || !timeline) return;
    const token = request;
    const valid = requests.beginPagination();
    try {
      const page = await api<MessagePage>(`/rooms/${id}/messages?${direction}=${cursor}`);
      if (token !== request || !valid() || id !== selected() || cursor !== current() || !timeline) return;
      const restore = direction === "before" ? rememberReadingPosition() : undefined;
      append(historyWindow.apply(page, direction).filter(message => valid(message.id)));
      updateCursors();
      restore?.();
    } catch (cause) {
      if (token !== request || !valid() || id !== selected() || cursor !== current()) return;
      if (cause instanceof RequestError && cause.status === 404) {
        requests.begin(cursor);
        removeMessage(cursor);
      } else report(cause);
    }
  }

  const draft = () => drafts()[selected() ?? 0] ?? "";
  function saveDraft(id: number, value: string) {
    setDrafts(previous => ({ ...previous, [id]: value }));
  }
  function beginUpdate() {
    const live = requests;
    const commit = live.beginMutation();
    return (message: Message) => {
      if (live === requests && selected() === message.room.id && commit(message.id)) append([message]);
    };
  }

  async function sendBody(bodyText: string) {
    const id = selected();
    const previousDraft = draft();
    const file = attachment();
    if (id === undefined || busy() || (!bodyText.trim() && !file)) {
      throw new Error("Cannot submit the draft");
    }
    setBusy(true);
    setError("");
    const update = beginUpdate();
    const token = session;
    try {
      const body = new FormData();
      // the server may have saved the message before its response was lost
      let pending = pendingSends.get(id);
      if (!pending || pending.body !== bodyText || pending.file !== file) {
        const bytes = crypto.getRandomValues(new Uint8Array(16));
        const key = Array.from(bytes, octet => octet.toString(16).padStart(2, "0")).join("");
        pending = { key, body: bodyText, file };
        pendingSends.set(id, pending);
      }
      body.set("client_message_id", pending.key);
      body.set("body", bodyText);
      if (file) body.set("attachment", file);
      const message = await api<Message>(`/rooms/${id}/messages`, { method: "POST", body });
      if (token !== session) return;
      pendingSends.delete(id);
      if (drafts()[id] === previousDraft) saveDraft(id, "");
      if (id === selected()) {
        if (attachment() === file) setAttachment(undefined);
        update(message);
        requestAnimationFrame(() => { if (timeline && selected() === id) timeline.scrollTop = timeline.scrollHeight; });
      }
    } finally { if (token === session) setBusy(false); }
  }

  function send(event: SubmitEvent) {
    event.preventDefault();
    const plain = draft().trim();
    if (busy() || (!plain && !attachment())) return;
    const escaped = plain.replaceAll("&", "&amp;").replaceAll("<", "&lt;").replaceAll(">", "&gt;");
    void sendBody(escaped).catch(report);
  }

  queueMicrotask(() => {
    document.documentElement.lang = language();
    const bootstrap = api<NonNullable<ReturnType<typeof server>>>("/bootstrap").then(setServer).catch(cause => {
      if (!(cause instanceof RequestError && cause.status === 404)) report(cause);
    });
    const restore = api<{ user: User }>("/me").then(result => enter(result.user)).catch(cause => {
      if (!(cause instanceof RequestError && cause.status === 401)) report(cause);
    });
    const invitation = invite ? api<{ name: string }>(`/join/${invite}`).then(result => setInviteName(result.name)).catch(report) : undefined;
    void Promise.all([bootstrap, restore, invitation]).finally(() => setReady(true));
  });
  const onPop = () => {
    const id = roomFromPath() || rooms()[0]?.id;
    if (id !== undefined && rooms().some(item => item.id === id)) void openRoom(id, false, anchorFromPath()).catch(report);
  };
  addEventListener("popstate", onPop);
  onCleanup(() => removeEventListener("popstate", onPop));

  createEffect(
    () => ({ id: socketRoom(), userId: user()?.id }),
    ({ id, userId }) => {
      if (userId === undefined) return;
      let active = true;
      let socket: WebSocket | undefined;
      let retry: ReturnType<typeof setTimeout>;
      let delay = 300;
      const roomChannels = ["RoomsListChannel", "ReadRoomsChannel", "UnreadRoomsChannel"].map(channel => JSON.stringify({ channel }));
      const messageSubscription = id === undefined ? undefined : JSON.stringify({ channel: "MobileRoomChannel", room_id: id });
      const identifiers = messageSubscription ? [...roomChannels, messageSubscription] : roomChannels;
      const anchor = roomAnchor;
      const live = requests;
      // reserve the first snapshot before the user can extend the initial page
      let initial = id === undefined ? undefined : {
        version: live.begin(), before: before(), after: after(), ids: new Set(messages().map(message => message.id)),
      };
      let detailRequest = 0;
      let appliedDetail = 0;
      let roomsRequest = 0;
      let appliedRooms = 0;
      const syncDetail = async () => {
        if (id === undefined || selected() !== id) return;
        const version = ++detailRequest;
        try {
          const { room } = await api<{ room: RoomDetail }>(`/rooms/${id}?background=1`);
          if (active && selected() === id && version > appliedDetail) {
            appliedDetail = version;
            setDetail(room);
          }
        } catch {
          // retry on the next room event or reconnect
        }
      };
      const syncRooms = async () => {
        const version = ++roomsRequest;
        try {
          const data = await api<{ rooms: Room[] }>("/rooms");
          if (!active || version <= appliedRooms) return;
          appliedRooms = version;
          setRooms(data.rooms);
          if (!loadingInitialRooms && selected() === id && !data.rooms.some(item => item.id === id)) {
            const next = firstRoom(data.rooms);
            if (next !== undefined) await openRoom(next);
            else {
              setSelected(undefined);
              setSocketRoom(undefined);
              setMessages([]);
              setDetail(undefined);
              setBefore(null);
              history.replaceState(null, "", "/");
            }
          }
        } catch {
          // retry on the next room event or reconnect
        }
      };
      async function refresh(messageId?: number) {
        if (id === undefined) return;
        const opening = messageId === undefined ? initial : undefined;
        if (opening) initial = undefined;
        const version = opening?.version ?? live.begin(messageId);
        const current = () => active && selected() === id && live === requests && live.current(version, messageId);
        const nearEnd = () => !!timeline && timeline.scrollHeight - timeline.scrollTop - timeline.clientHeight < 80;
        let shouldFollow: boolean;
        try {
          if (messageId) {
            const message = await api<Message>(`/rooms/${id}/messages/${messageId}`);
            if (!current()) return;
            shouldFollow = nearEnd();
            append([message]);
          } else {
            const page = await historyPage(id, anchor);
            if (!current()) return;
            const refreshed = opening && overlapsOpeningPage(opening.ids, page.messages, anchor)
              ? await refreshExtensions(page,
                () => current() && opening.before !== historyWindow.before ? historyWindow.rows[0] : undefined,
                () => current() && opening.after !== historyWindow.after ? historyWindow.rows.at(-1) : undefined,
                (direction, cursor) => api<MessagePage>(`/rooms/${id}/messages?${direction}=${cursor}`))
              : page;
            if (!current() || !live.reconcile(version)) return;
            shouldFollow = !anchor && nearEnd();
            const restore = shouldFollow ? undefined : rememberReadingPosition();
            append(historyWindow.apply(refreshed).filter(message => live.current(version, message.id)),
              message => !live.current(version, message.id));
            updateCursors();
            restore?.();
          }
          if (shouldFollow) {
            requestAnimationFrame(() => { if (timeline && current()) timeline.scrollTop = timeline.scrollHeight; });
          }
        } catch (cause) {
          if (messageId && current() && cause instanceof RequestError && cause.status === 404) {
            removeMessage(messageId);
          }
        }
      }
      function connect() {
        const url = new URL("/cable", location.href);
        url.protocol = location.protocol === "https:" ? "wss:" : "ws:";
        socket = new WebSocket(url, "actioncable-v1-json");
        socket.onopen = () => {
          for (const identifier of identifiers) socket?.send(JSON.stringify({ command: "subscribe", identifier }));
        };
        socket.onclose = () => {
          if (!active) return;
          retry = setTimeout(connect, delay);
          delay = Math.min(delay * 2, 8000);
        };
        socket.onmessage = event => {
          const data = JSON.parse(event.data);
          if (data.type === "confirm_subscription") {
            delay = 300;
            if (messageSubscription && data.identifier === messageSubscription) {
              // cover deletions between the initial history response and subscription confirmation
              void refresh();
            }
            if (data.identifier === roomChannels[0]) {
              void syncRooms();
              void syncDetail();
            }
          }
          if (data.message?.type === "messages_changed") {
            void refresh(data.message.message_id);
            if (id !== undefined && document.visibilityState === "visible") void api(`/rooms/${id}/read`, { method: "POST" }).catch(() => undefined);
          }
          if (data.message?.type === "rooms_changed") {
            void syncRooms();
            void syncDetail();
          } else if (data.message?.type === "open_room_members_changed" && detail()?.kind === "open") {
            void syncDetail();
          } else if (data.message?.room_id && roomChannels.slice(1).includes(data.identifier)) void syncRooms();
        };
      }
      connect();
      return () => {
        active = false;
        clearTimeout(retry);
        socket?.close();
      };
    },
  );

  async function search(event: SubmitEvent) {
    event.preventDefault();
    const q = String(new FormData(event.currentTarget as HTMLFormElement).get("q") ?? "").trim();
    if (!q) return;
    const token = ++searchRequest;
    try {
      const result = await api<{ messages: Message[] }>("/searches", { method: "POST", body: new URLSearchParams({ q }) });
      if (token === searchRequest) setResults(result.messages);
    } catch (cause) { if (token === searchRequest) report(cause); }
  }

  function openNav() {
    setNav(true);
    queueMicrotask(() => navClose?.focus());
  }
  function closeNav() {
    if (!nav()) return;
    setNav(false);
    queueMicrotask(() => navTrigger?.focus());
  }
  const compact = matchMedia("(max-width: 550px)");
  const resizeNav = () => { if (!compact.matches) closeNav(); };
  compact.addEventListener("change", resizeNav);
  onCleanup(() => compact.removeEventListener("change", resizeNav));

  const languageControl = () => <Button variant="ghost" size="icon"
    aria-label={text("Switch to Russian", "Переключить на английский")}
    onClick={() => selectLanguage(language() === "ru" ? "en" : "ru")}>
    <span class="language-flag" aria-hidden="true">{language() === "ru" ? "🇷🇺" : "🇺🇸"}</span>
  </Button>;

  const appearanceControls = () => <div class="flex shrink-0 items-center gap-0.5">
    {languageControl()}
    <Button type="button" variant="ghost" size="icon"
      aria-label={darkTheme() ? text("Switch to light theme", "Включить светлую тему") : text("Switch to dark theme", "Включить тёмную тему")}
      onClick={() => {
        const dark = !darkTheme();
        setDarkTheme(dark);
        applyTheme(dark);
        localStorage.setItem("campfire-theme", dark ? "dark" : "light");
      }}>
      <Icon name={darkTheme() ? "sun" : "moon"} />
    </Button>
  </div>;

  const avatar = (person: User) => <UserAvatar person={person} />;

  const visibleRooms = () => rooms().filter(room => room.involvement !== "invisible");
  const roomIcon = (item: Room) => item.kind === "direct" ? "message" : item.kind === "closed" ? "lock" : "hash";
  const roomLink = (item: Room) => <Button variant="ghost" class="room-link" aria-current={item.id === selected() ? "page" : undefined}
    onClick={() => void openRoom(item.id).catch(report)}>
    <Icon name={roomIcon(item)} />
    <span class="room-name">{item.name}</span>
    <Show when={item.unread}><i class="unread-dot" aria-label={text("Unread", "Непрочитанное")} /></Show>
  </Button>;

  return <>
    <Show when={server()?.custom_styles}>{styles => <style>{styles()}</style>}</Show>
    <Show when={error()}><div class="notice" role="alert">
      {error()} <Button variant="ghost" size="icon" aria-label={text("Dismiss", "Закрыть")} onClick={() => setError("")}><Icon name="close" /></Button>
    </div></Show>
    <Show when={ready()} fallback={<div class="startup" role="status">{text("Connecting…", "Подключаемся…")}</div>}>
      <Show when={user()} fallback={
        <main class="auth">
          <div class="auth-card">
            <header><span class="brand">{logo()} {accountName()}</span>{appearanceControls()}</header>
            <h1>{registering() ? text("Create an account", "Создание аккаунта") : text("Sign in", "Вход")}</h1>
            <form onSubmit={login}>
              <Show when={registering()}><label>{text("Name", "Имя")}<Input name="user[name]" autocomplete="name" required /></label></Show>
              <label>{text("Email", "Почта")}<Input type="email" name={registering() ? "user[email_address]" : "email_address"} autocomplete="username" required /></label>
              <label>{text("Password", "Пароль")}<span class="password">
                <Input type={showPassword() ? "text" : "password"} name={registering() ? "user[password]" : "password"} autocomplete={registering() ? "new-password" : "current-password"} required />
                <Button type="button" variant="ghost" size="icon" aria-label={showPassword() ? text("Hide password", "Скрыть пароль") : text("Show password", "Показать пароль")} aria-pressed={showPassword() ? "true" : "false"} onClick={() => setShowPassword(value => !value)}>
                  <Icon name={showPassword() ? "eyeOff" : "eye"} />
                </Button>
              </span></label>
              <Button type="submit" disabled={busy()}><Icon name={registering() ? "user" : "login"} />{registering() ? text("Create account", "Создать аккаунт") : text("Sign in", "Войти")}</Button>
            </form>
          </div>
        </main>
      }>
        <div class={nav() ? "workspace nav-open" : "workspace"}>
          <aside class="sidebar" onKeyDown={event => { if (event.key === "Escape") closeNav(); }}>
            <header class="brand">{logo()}<span>{accountName()}</span>
              <Button ref={node => { navClose = node; }} class="nav-close" variant="ghost" size="icon"
                aria-label={text("Close rooms", "Закрыть комнаты")} onClick={closeNav}><Icon name="close" /></Button>
            </header>
            <nav aria-label={text("Rooms", "Комнаты")}>
              <div class="room-list-head"><h2>{text("Channels", "Каналы")}</h2>
                <CreateRoom text={text} currentUserId={user()!.id} created={id => void loadRooms().then(data => data && openRoom(id)).catch(report)} />
              </div>
              <For each={visibleRooms().filter(item => item.kind !== "direct")}>{item => <div class="channel-row">
                {roomLink(item)}
                <Show when={item.id === selected() && members().length}>
                  <ul class="channel-members" aria-label={text("Channel members", "Участники канала")}>
                    <For each={members()}>{person => <li>{avatar(person)}<span title={person.name}>{person.name}</span></li>}</For>
                  </ul>
                </Show>
              </div>}</For>
              <Show when={visibleRooms().some(item => item.kind === "direct")}>
                <h2 class="direct-heading">{text("Direct messages", "Личные сообщения")}</h2>
                <For each={visibleRooms().filter(item => item.kind === "direct")}>{roomLink}</For>
              </Show>
            </nav>
            <footer>{avatar(user()!)} <span>{user()?.name}</span>
              <Settings text={text} logout={logout} currentUserId={user()!.id} vapidPublicKey={server()?.vapid_public_key}
                updated={(current, account) => {
                if (user()?.id !== current.id) return;
                setUser(current);
                if (account) setServer(previous => previous ? { ...previous, ...account } : previous);
              }} />
            </footer>
          </aside>
          <Show when={nav()}><button class="scrim" aria-label={text("Close rooms", "Закрыть комнаты")} onClick={closeNav} /></Show>
          <main class="chat" inert={nav()}>
            <header class="chat-head">
              <Button ref={node => { navTrigger = node; }} class="nav-trigger" variant="ghost" size="icon" aria-label={text("Open rooms", "Открыть комнаты")} onClick={openNav}><Icon name="menu" /></Button>
              <strong><Show when={room()} fallback={text("Rooms", "Комнаты")}>{item => <>
                <Icon name={roomIcon(item())} size="compact" /><span>{item().name}</span>
              </>}</Show></strong>
              <Show when={detail()}>{current => <CreateRoom text={text} currentUserId={user()!.id} room={current()} created={id =>
                void loadRooms().then(data => data && openRoom(id, false)).catch(report)} removed={() => void loadRooms().then(data => {
                  if (!data) return;
                  const next = firstRoom(data.rooms);
                  if (next !== undefined) return openRoom(next);
                  setSelected(undefined);
                  setSocketRoom(undefined);
                  setDetail(undefined);
                  setMessages([]);
                }).catch(report)} />}</Show>
              <VoiceControls roomId={selected()} roomName={room()?.name} userId={user()!.id} language={language()} />
              <Button variant="ghost" size="icon" aria-label={text("Search messages", "Поиск по сообщениям")}
                aria-expanded={searchOpen() ? "true" : "false"} onClick={() => setSearchOpen(value => !value)}><Icon name="search" /></Button>
              {appearanceControls()}
            </header>
            <Show when={searchOpen()}>
              <div class="search-panel">
                <form onSubmit={search}>
                  <Input name="q" autofocus autocomplete="off" required placeholder={text("Search all rooms", "Поиск по всем комнатам")}
                    aria-label={text("Search all rooms", "Поиск по всем комнатам")} />
                  <Button type="submit"><Icon name="search" />{text("Search", "Найти")}</Button>
                </form>
                <Show when={results()}>{items => <ul>
                  <Show when={!items().length}><li>{text("No messages found", "Сообщения не найдены")}</li></Show>
                  <For each={items()}>{result => <li><Button variant="ghost" class="search-result" onClick={() => {
                    setSearchOpen(false);
                    void openRoom(result.room.id, true, result.id).catch(report);
                  }}><strong>{result.creator.name}</strong> {result.body.plain_text || result.attachment?.filename}</Button></li>}</For>
                </ul>}</Show>
              </div>
            </Show>
            <div class="timeline" ref={timeline} role="log" aria-label={text("Messages", "Сообщения")}>
              <Show when={before() !== null}><Button variant="ghost" onClick={() => paginate("before")}>{text("Earlier messages", "Предыдущие сообщения")}</Button></Show>
              <For each={messages()}>{(message, index) => {
                const previous = () => messages()[index() - 1];
                const grouped = () => previous()?.creator.id === message.creator.id &&
                  new Date(message.created_at).getTime() - new Date(previous().created_at).getTime() < 5 * 60 * 1000;
                return <article id={`message-${message.id}`} class={grouped() ? "message grouped" : "message"}>
                  <Show when={!grouped()}><div>{avatar(message.creator)}</div></Show>
                  <div class="message-content">
                    <Show when={!grouped()}><header><strong>{message.creator.name}</strong>
                      <time datetime={message.created_at}>{localTime(message.created_at)}</time></header></Show>
                    <MessageBody message={message} />
                    <Show when={message.edited}><span class="edited">{text("edited", "изменено")}</span></Show>
                    <Show when={message.attachment}>{file =>
                      file().content_type?.startsWith("image/") ?
                        <button class="preview" type="button" onClick={() => setPreview(file())}>
                          <img src={file().url} alt={file().filename} loading="lazy" />
                        </button> :
                        <a class="file" href={file().url} download><Icon name="file" />{file().filename}<Icon name="download" /></a>
                    }</Show>
                    <MessageActions message={message} current={user()!} text={text}
                      beginUpdate={beginUpdate}
                      remove={id => {
                        if (selected() !== message.room.id) return;
                        requests.begin(id);
                        removeMessage(id);
                      }} />
                  </div>
                </article>;
              }}</For>
              <Show when={after() !== null}><Button variant="ghost" onClick={() => paginate("after")}>
                {text("Newer messages", "Следующие сообщения")}
              </Button></Show>
            </div>
            <Show when={room()}>
              <Show when={attachment()}>{file => <div class="attachment-draft">
                <span>{file().name}</span>
                <Button type="button" size="icon-sm" variant="ghost" aria-label={text("Remove attachment", "Убрать вложение")}
                  onClick={() => setAttachment(undefined)}><Icon name="close" /></Button>
              </div>}</Show>
              <form class="compose" onSubmit={send}>
                <input type="file" hidden ref={upload} onChange={event => {
                  setAttachment(event.currentTarget.files?.[0]);
                  event.currentTarget.value = "";
                }} />
                <Button variant="ghost" size="icon" type="button" aria-label={text("Attach file", "Прикрепить файл")} onClick={() => upload?.click()}><Icon name="paperclip" /></Button>
                <Input value={draft()} onValueChange={value => saveDraft(selected()!, value)}
                  placeholder={text(`Message #${room()?.name}`, `Сообщение в #${room()?.name}`)}
                  aria-label={text("Message", "Сообщение")} />
                <Show when={editorAssets()}>{assets => <RichComposeDialog text={text} roomId={selected()!}
                  draft={draft()} assets={assets()} onSubmit={sendBody} />}</Show>
                <Button type="submit" size="icon" disabled={busy() || (!draft().trim() && !attachment())}
                  aria-label={text("Send", "Отправить")}><Icon name="send" /></Button>
              </form>
            </Show>
          </main>

        </div>
      </Show>
    </Show>
    <Show when={preview()}>{file => <dialog class="image-dialog" aria-label={text("Image preview", "Просмотр изображения")} ref={dialog => queueMicrotask(() => dialog.showModal())} onClose={() => setPreview(undefined)}>
      <form method="dialog"><Button type="submit" variant="ghost" size="icon" aria-label={text("Close", "Закрыть")}><Icon name="close" /></Button></form>
      <img src={file().url} alt={file().filename} />
      <a href={file().url} download>{file().filename}</a>
    </dialog>}</Show>
  </>;
}

render(() => <App />, document.getElementById("app")!);
