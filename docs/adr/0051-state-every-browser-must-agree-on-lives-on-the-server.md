# 51. State every browser must agree on lives on the server

Status: Accepted (refines ADR 0020 and ADR 0042)
Nicotine+: No counterpart

## Context

One newkitine is opened from several browsers. Four pieces of state lived only in the browser that created them, in `localStorage`: which profiles were closed, the scope of each search, the read position of each chat and room, and the Statistics view. A profile closed on one host stayed open on the others, Search Again on another host turned a room or user search into a global one, and reading a chat on one host left it unread everywhere else. Share lists had no close at all, and the ones the behaviour checks request landed in the same eight slots as the ones the user asked for.

## Decision

State that decides what is open, or what a shared thing means, is owned by the server and announced to every browser. `localStorage` holds only per-viewer conveniences: the last route, unsent drafts, table sort orders and the theme copy.

Profiles and share lists close on the server: `DELETE /api/users/{username}/info` and `DELETE /api/users/{username}/browse` drop the entry and broadcast `user_info_removed` or `browse_removed`. A profile reply updates an open profile and is dropped for a closed one. The projection keeps the names whose share list the user requested; a share list or a browse failure for any other name, such as a behaviour check, is not stored and not announced, and closing a share list drops its request.

A search's scope is recorded when `POST /api/searches` starts it and carried on `SearchView`. The client reports only the token and query (libsoulseek ADR 0026), so the handler holds `list_mutation` from the client call until the scope is stored and `search_started` takes the same lock before reading it (ADR 0002). A search no request recorded a scope for is a wish, which is global.

Read positions are rows in `chat_read_marks`, one per conversation, that only advance. `POST /api/read_marks` writes one and broadcasts `read_mark`; the history responses of ADR 0020 carry the current one, so the snapshot stays bounded (ADR 0022). A conversation without a row is unread from its first message. Creating the table marks the history that already exists as read.

A route selects an open profile or share list and never requests one. Only an explicit open (the open box, a menu item, a row activation) sends the request, as ADR 0042 already required of chats and rooms; a route naming one that is not open offers a button instead. Otherwise a browser restoring an old URL would reopen what another browser closed. A pending or failed request is a tab in the browser that made it.

The Statistics view is a route item, `/statistics/<view>`, like a Preferences page (ADR 0042). The route ids follow the section names: `/profiles` and `/preferences`.

## Consequences

Closing or reading something on one host shows on all of them. A stored route with the old `user` or `settings` id restores to Search once.

Asking for a share list while a behaviour check of the same user is pending shares its answer, as the client allows one pending share list per user. A share list request the peer never answers and the client never fails keeps its name in the request set until the list is closed.

Read marks and closed conversations outlive their chat: the rows stay so a reopened chat does not show its old history as unread.
