import { writable, derived, get } from 'svelte/store';

import { act } from '../act.js';
import { get as apiGet, post, del } from '../api.js';
import { persisted, isRecord } from '../persisted.js';
import { status } from './session.js';

const ROOM_MESSAGE_LIMIT = 200;
const ROOM_HISTORY = 100;
const CHAT_HISTORY = 200;
const CHAT_MESSAGE_LIMIT = 1000;

export const rooms = writable({ available: [], joined: new Map() });
export const chatPartners = writable([]);
export const conversations = writable(new Map());
export const drafts = persisted('drafts', {}, isRecord);
const readMarks = writable({});

export const roomKey = (name) => `room:${name}`;
export const chatKey = (username) => `chat:${username}`;

const KINDS = { chat: 'private', room: 'room' };
const keyOf = { private: chatKey, room: roomKey };

function addressOf(key) {
	const colon = key.indexOf(':');
	return { kind: KINDS[key.slice(0, colon)], target: key.slice(colon + 1) };
}

const wholeWord = (word) =>
	new RegExp(
		`(?<![\\p{L}\\p{N}])${word.replace(/[.*+?^${}()|[\]\\]/g, '\\$&')}(?![\\p{L}\\p{N}])`,
		'iu',
	);

export const unread = derived(
	[conversations, readMarks, status],
	([$conversations, $readMarks, $status]) => {
		const result = new Map();
		const mention = $status.username && wholeWord($status.username);
		for (const [key, messages] of $conversations) {
			if (!(key in $readMarks)) continue;
			const fresh = messages.filter(
				(m) => m.id > $readMarks[key] && m.sender !== $status.username,
			);
			if (!fresh.length) continue;
			result.set(key, {
				count: fresh.length,
				mention: Boolean(mention) && fresh.some((m) => mention.test(m.message)),
			});
		}
		return result;
	},
);

function merge(key, incoming, limit) {
	conversations.update((map) => {
		const byId = new Map();
		for (const message of map.get(key) ?? []) byId.set(message.id, message);
		for (const message of incoming) byId.set(message.id, message);
		const merged = [...byId.values()].sort((a, b) => a.id - b.id);
		return map.set(key, limit ? merged.slice(-limit) : merged);
	});
}

function advanceReadMark(key, id) {
	readMarks.update((marks) => (marks[key] >= id ? marks : { ...marks, [key]: id }));
}

const savingMarks = new Map();

export async function markRead(key) {
	const messages = get(conversations).get(key);
	const marks = get(readMarks);
	if (!messages?.length || !(key in marks)) return;
	const last = messages.at(-1).id;
	if (marks[key] >= last || savingMarks.get(key) >= last) return;
	savingMarks.set(key, last);
	const saved = await act(() => post('/read_marks', { ...addressOf(key), message_id: last }), {
		failed: 'Read position not saved',
	});
	if (savingMarks.get(key) === last) savingMarks.delete(key);
	if (saved && key in get(readMarks)) advanceReadMark(key, last);
}

async function loadRoomHistory(name) {
	const data = await apiGet(`/rooms/${encodeURIComponent(name)}/messages?limit=${ROOM_HISTORY}`);
	if (!get(rooms).joined.has(name)) return;
	advanceReadMark(roomKey(name), data.read_mark);
	merge(roomKey(name), data.messages, ROOM_MESSAGE_LIMIT);
}

async function loadChatHistory(username) {
	const data = await apiGet(`/chats/${encodeURIComponent(username)}?limit=${CHAT_HISTORY}`);
	if (!get(chatPartners).includes(username)) return;
	advanceReadMark(chatKey(username), data.read_mark);
	merge(chatKey(username), data.messages, CHAT_MESSAGE_LIMIT);
}

function addPartner(username) {
	let added = false;
	chatPartners.update((list) => {
		added = !list.includes(username);
		return added ? [...list, username] : list;
	});
	return added;
}

export function openChat(username) {
	if (!addPartner(username)) return;
	act(() => post(`/chats/${encodeURIComponent(username)}/open`), {
		failed: `Chat with ${username} not opened`,
		then: () => loadChatHistory(username),
	}).then((opened) => opened || forgetChat(username));
}

function dropConversation(key) {
	conversations.update((map) => {
		map.delete(key);
		return map;
	});
	readMarks.update(({ [key]: _dropped, ...rest }) => rest);
}

function forgetChat(username) {
	chatPartners.update((list) => list.filter((user) => user !== username));
	dropConversation(chatKey(username));
}

export function closeChat(username) {
	return act(() => del(`/chats/${encodeURIComponent(username)}`), {
		failed: `Chat with ${username} not closed`,
		done: `Closed chat with ${username}`,
		action: { label: 'Undo', run: () => openChat(username) },
	});
}

export function joinRoom(room) {
	return act(() => post('/rooms/join', { room }), { failed: `Room ${room} not joined` });
}

export function leaveRoom(room) {
	return act(() => post('/rooms/leave', { room }), {
		failed: `Still in ${room}`,
		done: `Left ${room}`,
		action: { label: 'Rejoin', run: () => joinRoom(room) },
	});
}

export function sendMessage(key, where) {
	const text = (get(drafts)[key] ?? '').trim();
	if (!text) return Promise.resolve(false);
	const { kind, target } = addressOf(key);
	const path =
		kind === 'room'
			? `/rooms/${encodeURIComponent(target)}/messages`
			: `/chats/${encodeURIComponent(target)}`;
	return act(() => post(path, { message: text }), {
		failed: 'Message not sent',
		where,
		then: () =>
			drafts.update((all) => {
				if ((all[key] ?? '').trim() !== text) return all;
				const rest = { ...all };
				delete rest[key];
				return rest;
			}),
	});
}

export function applySnapshot(msg) {
	const joined = new Map(Object.entries(msg.rooms.joined));
	rooms.set({ available: msg.rooms.available, joined });
	chatPartners.set(msg.chat_partners);
	const open = new Set([...joined.keys()].map(roomKey).concat(msg.chat_partners.map(chatKey)));
	conversations.update((map) => {
		for (const key of map.keys()) if (!open.has(key)) map.delete(key);
		return map;
	});
	readMarks.update((marks) =>
		Object.fromEntries(Object.entries(marks).filter(([key]) => open.has(key))),
	);
	for (const name of joined.keys()) loadRoomHistory(name);
	for (const username of msg.chat_partners) loadChatHistory(username);
}

export const handlers = {
	private_message: (msg) => {
		if (addPartner(msg.username)) loadChatHistory(msg.username);
		merge(chatKey(msg.username), [msg.message], CHAT_MESSAGE_LIMIT);
	},
	chat_opened: (msg) => {
		if (addPartner(msg.username)) loadChatHistory(msg.username);
	},
	chat_closed: (msg) => forgetChat(msg.username),
	read_mark: (msg) => {
		advanceReadMark(keyOf[msg.kind](msg.target), msg.message_id);
	},
	room_message: (msg) => merge(roomKey(msg.room), [msg.message], ROOM_MESSAGE_LIMIT),
	room_list: (msg) => {
		rooms.update((r) => ({ ...r, available: msg.rooms }));
	},
	room_joined: (msg) => {
		rooms.update((r) => {
			r.joined.set(msg.room, { users: msg.users });
			return r;
		});
		loadRoomHistory(msg.room);
	},
	room_left: (msg) => {
		rooms.update((r) => {
			r.joined.delete(msg.room);
			return r;
		});
		dropConversation(roomKey(msg.room));
	},
	room_user: (msg) => {
		rooms.update((r) => {
			const room = r.joined.get(msg.room);
			room.users = [...room.users.filter((u) => u.username !== msg.user.username), msg.user];
			return r;
		});
	},
	room_user_left: (msg) => {
		rooms.update((r) => {
			const room = r.joined.get(msg.room);
			room.users = room.users.filter((u) => u.username !== msg.username);
			return r;
		});
	},
};
