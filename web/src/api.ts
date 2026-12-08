export interface User {
  id: number;
  name: string;
  role?: "administrator" | "member" | "bot";
  avatar_url?: string | null;
}

export interface Room {
  id: number;
  name: string;
  kind: "direct" | "open" | "closed";
  unread?: boolean;
  involvement?: string;
  avatars: Pick<User, "name" | "avatar_url">[];
}

export interface RoomDetail extends Omit<Room, "avatars"> {
  members: User[];
  can_administer: boolean;
  involvement?: string;
}

export interface Attachment {
  filename: string;
  content_type: string | null;
  byte_size: number;
  url: string;
}

export interface Message {
  id: number;
  creator: User;
  body: { plain_text: string; html: string };
  room: { id: number };
  created_at: string;
  attachment: Attachment | null;
  edited?: boolean;
  boosts?: { id: number; content: string; booster: User }[];
}

export interface MessagePage {
  messages: Message[];
  before: number | null;
  after: number | null;
}

export class RequestError extends Error {
  constructor(readonly status: number) {
    super(`Campfire returned HTTP ${status}`);
  }
}

export async function api<T>(path: string, init?: RequestInit): Promise<T> {
  const headers = new Headers(init?.headers);
  headers.set("Accept", "application/json");
  const response = await fetch(`/api/v1${path}`, { ...init, headers });
  if (!response.ok) throw new RequestError(response.status);
  if (response.status === 204) return undefined as T;
  return response.json();
}
