# Native client API v1

All routes are relative to the configured Campfire base URL. Use HTTPS outside local development.
Authentication uses the existing `session_token` cookie. Send `Origin` equal to the base origin and
`Sec-Fetch-Site: same-origin` on writes. Web CSRF and login rate limits remain in force. The client
must restrict cookies and authenticated requests to this origin. JSON requests use
`Content-Type: application/json`; multipart bodies use normal form fields.

| Request | Response |
| --- | --- |
| `POST /api/v1/session` with `email_address`, `password` | `{ "user": { "id", "name", "role", "avatar_url" } }` and session cookie |
| `GET /api/v1/me` | Same user envelope |
| `DELETE /api/v1/session` | 204 |
| `GET /api/v1/rooms` | `{ "rooms": [{ "id", "name", "kind", "avatars" }] }`, kind is open, closed or direct |
| `GET /api/v1/rooms/:room_id/messages` | Message page described below |
| `POST /api/v1/rooms/:room_id/messages` | Created message with 201, repeated request with 200 |

Message pages contain `messages`, `before` and `after`. Messages are ordered by creation time,
oldest first, with increasing message ID for equal timestamps. The initial page is the latest 40
messages. Supply `?before=<message ID>` or `?after=<message ID>` to page through history.
Non-null cursors indicate that further pages exist. A cursor must belong to the room.
An empty page is 200 with an empty list. Missing/expired authentication returns 401 and inaccessible
rooms return 404.

A message contains `id`, `client_message_id`, `created_at`, `body: { plain_text, html }`,
`creator: { id, name, role, avatar_url }`, `room: { id }`, `url` and `attachment`.
`attachment` is null or `{ filename, content_type, byte_size, url }`. Attachment URLs use the
existing signed storage download routes. Native clients should display `plain_text`, and follow
attachment URLs using their ordinary same-origin download policy.

Creation accepts top-level `body` and `client_message_id`, or a multipart `attachment` plus
`client_message_id` (and optional `body`). The client ID must be a nonempty string of at most
128 bytes. Generate it once per outgoing message and reuse it on retries. Idempotency is scoped to
the author and room, and the first successful request wins. Empty messages and malformed attachment
values return 422. Optional media processing failures after persistence do not reject the native
upload: the attachment remains downloadable and the saved message is broadcast normally.

Connect to `/cable` with the session cookie and the Action Cable JSON protocol. Subscribe with
`{ "channel": "MobileRoomChannel", "room_id": 123 }` as the identifier. Each message create,
edit or deletion produces `{ "type": "messages_changed", "room_id": 123, "message_id": 456 }`.
Refetch the latest JSON page on invalidation and reconnect, replacing the displayed latest page so
edits and deletions are reconciled. Paginated older history must be reloaded when revisited.
The Android foreground client batches up to 40 distinct changed IDs. When the latest
page overlaps the loaded timeline and contains every changed ID, the client replaces the
overlapping suffix and preserves the earlier cursor. On a new subscription, an unknown
change, a missing ID or overflow it reloads the displayed range, including older pages.
Membership changes disconnect existing connections; replayed subscriptions recheck room access.
Session removal and user bans use the existing revocation behavior.

Room `avatars` is an array of `{ name, avatar_url }`. Direct rooms include up to four other
participants in the same order as the web sidebar; a conversation with only the current user
uses that user's avatar. Shared rooms return an empty array. These are participant avatars,
not separately uploaded room images. URLs use the same signed same-origin user-avatar route
as message creators; clients must apply the same download and cache policy.
