import { writable, get } from 'svelte/store';

import { act } from '../act.js';
import { get as apiGet, post } from '../api.js';
import { report } from './session.js';

export const buddies = writable(new Map());
export const banned = writable([]);
export const ignored = writable([]);
export const userInfos = writable(new Map());
export const browses = writable(new Map());
export const ipBans = writable([]);
export const browseLoad = writable(null);
export const profileRequests = writable(new Map());
export const browseRequests = writable(new Map());

const setRequest = (store, username, failed) =>
	store.update((all) => new Map(all).set(username, { failed }));
const dropRequest = (store, username) =>
	store.update((all) => new Map([...all].filter(([name]) => name !== username)));

export const dropProfileRequest = (username) => dropRequest(profileRequests, username);
export const dropBrowseRequest = (username) => dropRequest(browseRequests, username);

export function requestProfile(username) {
	setRequest(profileRequests, username, null);
	return act(() => post(`/users/${encodeURIComponent(username)}/info`), {
		failed: `Profile of ${username} not requested`,
		where: (text) => setRequest(profileRequests, username, text),
	});
}

export function requestBrowse(username) {
	setRequest(browseRequests, username, null);
	return act(() => post(`/users/${encodeURIComponent(username)}/browse`), {
		failed: `Share list of ${username} not requested`,
		where: (text) => setRequest(browseRequests, username, text),
	});
}

export const loadIpBans = () =>
	act(() => apiGet('/ip_bans'), {
		failed: 'Banned IP addresses not loaded',
		then: (data) => ipBans.set(data.patterns),
	});

function removeKey(key) {
	return (map) => {
		map.delete(key);
		return map;
	};
}

export function applySnapshot(msg) {
	buddies.set(new Map(msg.buddies.map((b) => [b.username, b])));
	banned.set(msg.banned);
	ignored.set(msg.ignored);
	const loaded = new Map(Object.entries(msg.browses));
	const infos = new Map(msg.user_infos.map((info) => [info.username, info]));
	browses.set(loaded);
	userInfos.set(infos);
	profileRequests.update(
		(all) => new Map([...all].filter(([name, request]) => request.failed || infos.has(name))),
	);
	browseRequests.update(
		(all) => new Map([...all].filter(([name, request]) => request.failed || !loaded.has(name))),
	);
}

export const handlers = {
	buddy: (msg) => {
		buddies.update((map) => map.set(msg.buddy.username, msg.buddy));
	},
	buddy_removed: (msg) => buddies.update(removeKey(msg.username)),
	banned: (msg) => banned.set(msg.users),
	ignored: (msg) => ignored.set(msg.users),
	user_info: (msg) => {
		userInfos.update((map) => map.set(msg.info.username, msg.info));
		if (msg.info.received && get(profileRequests).get(msg.info.username)?.failed === null) {
			dropProfileRequest(msg.info.username);
		}
	},
	user_info_removed: (msg) => {
		userInfos.update(removeKey(msg.username));
		dropProfileRequest(msg.username);
	},
	browse_loaded: (msg) => {
		browses.update((map) => map.set(msg.username, msg.received_at));
		dropBrowseRequest(msg.username);
		browseLoad.set({ username: msg.username });
	},
	browse_removed: (msg) => {
		browses.update(removeKey(msg.username));
		dropBrowseRequest(msg.username);
	},
	browse_failed: (msg) => {
		if (get(browseRequests).has(msg.username)) {
			setRequest(browseRequests, msg.username, `${msg.username} did not send a share list`);
		}
	},
	folder_request_failed: (msg) => {
		report.error(`${msg.username} did not send the contents of "${msg.directory}"`);
	},
};
