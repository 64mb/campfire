import { createEffect, createSignal, For, Show } from "solid-js";
import { api } from "./api";
import { Icon } from "./icons";
import { Button } from "~/components/ui/button";

type Text = (en: string, ru: string) => string;

interface Subscription {
  id: number;
  endpoint: string;
  browser: string;
  platform: string;
}

const subscriptionPath = "/users/me/push_subscriptions";

function supported() {
  return window.isSecureContext && "serviceWorker" in navigator && "PushManager" in window && "Notification" in window;
}

function applicationServerKey(value: string) {
  const base64 = value.replace(/-/g, "+").replace(/_/g, "/");
  const padded = base64.padEnd(Math.ceil(base64.length / 4) * 4, "=");
  return Uint8Array.from(atob(padded), character => character.charCodeAt(0));
}

export async function currentSubscription() {
  if (!supported()) return undefined;
  const registration = await navigator.serviceWorker.getRegistration("/");
  return await registration?.pushManager.getSubscription() ?? undefined;
}

export function NotificationSettings(props: { text: Text; vapidPublicKey?: string | null }) {
  const t = props.text;
  const [subscriptions, setSubscriptions] = createSignal<Subscription[]>([]);
  const [local, setLocal] = createSignal<PushSubscription>();
  const [busy, setBusy] = createSignal(false);
  const [status, setStatus] = createSignal("");
  const enabled = () => subscriptions().some(subscription => subscription.endpoint === local()?.endpoint);

  async function load() {
    const [remote, browser] = await Promise.all([
      api<{ subscriptions: Subscription[] }>(subscriptionPath),
      currentSubscription(),
    ]);
    setSubscriptions(remote.subscriptions);
    setLocal(browser);
  }

  createEffect(
    () => props.vapidPublicKey,
    () => { void load().catch(() => setStatus(t("Could not load notifications.", "Не удалось загрузить уведомления."))); },
  );

  async function change(action: () => Promise<void>, success?: string) {
    setBusy(true);
    setStatus("");
    try {
      await action();
      await load();
      if (success) setStatus(success);
    } catch {
      setStatus(t("Could not update notifications.", "Не удалось изменить уведомления."));
    } finally { setBusy(false); }
  }

  async function enable() {
    const publicKey = props.vapidPublicKey;
    if (!publicKey || !supported()) return;
    if (await Notification.requestPermission() !== "granted") {
      setStatus(t("Allow notifications in your browser settings.", "Разрешите уведомления в настройках браузера."));
      return;
    }
    await change(async () => {
      await navigator.serviceWorker.register("/service-worker.js");
      const registration = await navigator.serviceWorker.ready;
      const previous = await registration.pushManager.getSubscription();
      const subscription = previous ?? await registration.pushManager.subscribe({
        userVisibleOnly: true,
        applicationServerKey: applicationServerKey(publicKey),
      });
      try {
        const { keys } = subscription.toJSON();
        await api(subscriptionPath, {
          method: "POST",
          headers: { "Content-Type": "application/json" },
          body: JSON.stringify({
            push_subscription: { endpoint: subscription.endpoint, p256dh_key: keys?.p256dh, auth_key: keys?.auth },
          }),
        });
      } catch (error) {
        if (!previous) await subscription.unsubscribe();
        throw error;
      }
    });
  }

  function remove(subscription: Subscription) {
    void change(async () => {
      await api(`${subscriptionPath}/${subscription.id}`, { method: "DELETE" });
      const browser = local();
      if (browser?.endpoint === subscription.endpoint) await browser.unsubscribe();
    });
  }

  function sendTest(subscription: Subscription) {
    void change(async () => {
      await api(`${subscriptionPath}/${subscription.id}/test_notifications`, { method: "POST" });
    }, t("Test notification sent.", "Пробное уведомление отправлено."));
  }

  return <section class="grid gap-3">
    <h3 class="font-semibold">{t("Notifications", "Уведомления")}</h3>
    <Show when={props.vapidPublicKey && supported() && !enabled()}>
      <Button type="button" class="justify-self-start" variant="outline" disabled={busy()} onClick={enable}>
        <Icon name="bell" />{t("Enable on this device", "Включить на этом устройстве")}
      </Button>
    </Show>
    <Show when={!props.vapidPublicKey || !supported()}>
      <p class="text-sm text-muted-foreground">{props.vapidPublicKey
        ? t("This browser cannot receive notifications.", "Этот браузер не поддерживает уведомления.")
        : t("This server has disabled push notifications.", "На сервере отключена отправка уведомлений.")}</p>
    </Show>
    <For each={subscriptions()}>{subscription => <div class="grid gap-2 rounded-lg border p-3">
      <span class="text-sm font-medium">{subscription.endpoint === local()?.endpoint
        ? t("This device", "Это устройство")
        : [subscription.browser, subscription.platform].filter(Boolean).join(" · ") || t("Device", "Устройство")}</span>
      <div class="flex flex-wrap gap-2">
        <Show when={props.vapidPublicKey}>
          <Button type="button" variant="outline" size="sm" disabled={busy()} onClick={() => sendTest(subscription)}>
            <Icon name="send" />{t("Send test", "Отправить пробное")}
          </Button>
        </Show>
        <Button type="button" variant="ghost" size="sm" disabled={busy()} onClick={() => remove(subscription)}>
          <Icon name="close" />{t("Disable", "Отключить")}
        </Button>
      </div>
    </div>}</For>
    <Show when={status()}><p role="status" class="text-sm">{status()}</p></Show>
  </section>;
}
