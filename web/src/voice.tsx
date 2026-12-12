import { For, Portal, Show } from "@solidjs/web";
import { createEffect, createSignal } from "solid-js";
import { VoiceSession } from "../../crates/assets/overrides/voice_session.js";
import { Icon } from "./icons";
import { Button } from "./components/ui/button";

interface VoiceControlsProps {
  roomId: number | undefined;
  roomName: string | undefined;
  userId: number;
  language: "en" | "ru";
}

export function VoiceControls(props: VoiceControlsProps) {
  const [revision, setRevision] = createSignal(0);
  let title: HTMLHeadingElement | undefined;
  let toggle: HTMLButtonElement | undefined;
  const session = new VoiceSession({
    onChange: () => setRevision(value => value + 1),
    focusPanel: () => queueMicrotask(() => title?.focus()),
  });
  const state = () => {
    revision();
    return session;
  };
  const call = () => state().call;
  const room = () => call()?.room ?? state().noticeRoom ?? state().room;
  const status = () => room()?.status;
  const visibleStatus = () => state().room?.status;
  const t = (en: string, ru: string) => props.language === "ru" ? ru : en;
  const voiceLabel = () => t("Voice", "Голос");
  const isOpen = () => Boolean(call() || state().open);
  const showToggle = () => props.roomId !== undefined && Boolean(call() || visibleStatus()?.can_manage ||
    (visibleStatus()?.enabled && visibleStatus()?.available));

  createEffect(() => undefined, () => {
    session.start();
    return () => session.stop();
  });
  createEffect(
    () => ({ roomId: props.roomId, name: props.roomName, userId: props.userId }),
    current => {
      const user = String(current.userId);
      if (session.user !== undefined && session.user !== user) {
        session.stop();
        session.start();
      }
      session.user = user;
      session.setRoom(current.roomId === undefined ? null : {
        url: `/rooms/${current.roomId}/voice`,
        name: current.name ?? "",
      });
    },
  );

  function closePanel() {
    session.open = false;
    session.notice = "";
    session.noticeRoom = null;
    session.render();
    toggle?.focus();
  }

  function togglePanel() {
    if (session.call) {
      title?.focus();
    } else if (session.open) {
      closePanel();
    } else {
      session.open = true;
      session.render();
      queueMicrotask(() => title?.focus());
    }
  }

  function message() {
    const current = call();
    if (state().notice) return state().notice;
    if (current?.phase === "joining") return t("Connecting…", "Подключение…");
    if (current?.phase === "reconnecting") return t("Reconnecting…", "Переподключение…");
    if (current?.deafened) return t("Deafened", "Звук выключен");
    if (current?.muted) return t("Microphone muted", "Микрофон выключен");
    if (current) return t("Microphone on", "Микрофон включен");
    if (!status()?.available) return t("Voice is unavailable.", "Голосовой чат недоступен.");
    if (!status()?.enabled) return t("Voice is disabled for this room.", "В этой комнате голосовой чат выключен.");
    if (!status()?.participants.length) return t("No participants", "Нет участников");
  }

  return (
    <>
      <Show when={showToggle()}>
        <Button
          ref={node => { toggle = node; }}
          type="button"
          variant="outline"
          class="voice-toggle"
          aria-label={call() ? t("In voice", "В звонке") : voiceLabel()}
          aria-controls="voice-panel"
          aria-expanded={isOpen() ? "true" : "false"}
          onClick={togglePanel}
        >
          <Icon name="headphones" />
          <span>{call() ? t("In voice", "В звонке") : voiceLabel()}</span>
        </Button>
      </Show>
      <Show when={isOpen() && room()}>
        <Portal>
          <section
            id="voice-panel"
            aria-labelledby="voice-title"
            class="fixed z-40 w-[min(22rem,calc(100vw-2rem))] right-4 bottom-4 rounded-xl border border-border bg-popover text-popover-foreground p-4 shadow-lg"
            onKeyDown={event => {
              if (event.key === "Escape" && !session.call) {
                event.preventDefault();
                closePanel();
              }
            }}
          >
            <h2 id="voice-title" ref={title} tabindex={-1} class="text-sm font-semibold">
              {voiceLabel()} · {room()?.name}
            </h2>
            <p class="mt-1 text-sm text-muted-foreground" role="status">{message()}</p>
            <Show when={status()?.participants.length}>
              <ul class="mt-2 text-sm" aria-label={t("Voice participants", "Участники звонка")}>
                <For each={status()?.participants} keyed={person => person.user_id}>
                  {person => <li>{person().name}{person().user_id === props.userId ? t(" (you)", " (вы)") : ""}</li>}
                </For>
              </ul>
            </Show>
            <div class="mt-3 flex flex-wrap gap-2">
              <Show when={!call() && !state().noticeRoom && status()?.enabled}>
                <Button type="button" disabled={!status()?.available} onClick={() => session.joinRoom()}>
                  <Icon name="headphones" />{t("Join voice", "Войти в звонок")}
                </Button>
              </Show>
              <Show when={call()}>
                <Button
                  type="button" variant="outline" aria-pressed={call()?.muted || call()?.deafened ? "true" : "false"}
                  disabled={call()?.deafened} onClick={() => session.toggleMute()}
                >
                  <Icon name={call()?.muted || call()?.deafened ? "micOff" : "mic"} />
                  {t("Mute microphone", "Выключить микрофон")}
                </Button>
                <Button
                  type="button" variant="outline" aria-pressed={call()?.deafened ? "true" : "false"}
                  onClick={() => session.toggleDeafen()}
                >
                  <Icon name={call()?.deafened ? "volumeOff" : "volume"} />
                  {t("Deafen", "Выключить звук")}
                </Button>
                <Show when={call()?.connection?.playBlocked}>
                  <Button type="button" variant="outline" onClick={() => session.playAll()}>
                    <Icon name="volume" />{t("Play call audio", "Включить звук звонка")}
                  </Button>
                </Show>
                <Button type="button" variant="destructive" onClick={() => session.leaveCall()}>
                  <Icon name="phoneOff" />{t("Leave voice", "Выйти из звонка")}
                </Button>
              </Show>
              <Show when={status()?.can_manage && !state().noticeRoom && (!call() || state().room === room())}>
                <Button type="button" variant="outline"
                  disabled={Boolean(room()?.managing) || (!status()?.enabled && !status()?.available)}
                  onClick={() => session.toggleRoom()}
                >
                  <Icon name={status()?.enabled ? "micOff" : "mic"} />
                  {status()?.enabled
                    ? t("Disable voice", "Выключить голосовой чат")
                    : t("Enable voice", "Включить голосовой чат")}
                </Button>
              </Show>
              <Show when={!call()}>
                <Button type="button" variant="ghost" onClick={closePanel}><Icon name="close" />{t("Close", "Закрыть")}</Button>
              </Show>
            </div>
          </section>
        </Portal>
      </Show>
    </>
  );
}
