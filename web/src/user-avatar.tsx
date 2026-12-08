import { Show } from "solid-js";
import { Avatar, AvatarFallback, AvatarImage } from "~/components/ui/avatar";
import type { User } from "./api";

const neutralAvatar = (value: string) => {
  const url = new URL(value, document.baseURI);
  if (url.origin === location.origin) url.searchParams.set("theme", "neutral-v2");
  return url.href;
};

export function UserAvatar(props: { person: Pick<User, "name" | "avatar_url"> }) {
  return <Avatar class="avatar" aria-hidden="true">
    <Show when={props.person.avatar_url}>{url => <AvatarImage src={neutralAvatar(url())} alt="" class="rounded-[9px]" />}</Show>
    <AvatarFallback class="rounded-[9px]">{props.person.name.split(/\s+/).slice(0, 2).map(name => name[0]).join("").toUpperCase()}</AvatarFallback>
  </Avatar>;
}
