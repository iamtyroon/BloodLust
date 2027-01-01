// Films and music that a page plays, for the list in the popup.

import { hostOf } from "./rules.js";

const STREAMS = /^(application|audio)\/(vnd\.apple\.mpegurl|x-mpegurl|mpegurl)$/;
/** The other kind of stream. */
const DASH = "application/dash+xml";
/** Pieces of streams. The list they belong to is what is wanted. */
const PIECES = /^video\/(mp2t|iso\.segment)$/;
const PIECE_ENDINGS = /\.(ts|m4s|m4f|cmfv|cmfa|aac|vtt|key)$/;
/** Subtitles that a page loads as files. */
const TEXTS = /^(text\/vtt|application\/x-subrip|text\/srt)$/;
const TEXT_ENDINGS = /\.(srt|vtt|ass|ssa)$/;
/** A stream may have its subtitles in hundreds of pieces. */
const MOST_TEXTS = 40;
/** Sounds of buttons and the like. */
const SMALLEST = 100_000;
const MOST = 50;
/** More than so many whose addresses only differ in their numbers are pieces. */
const MOST_ALIKE = 3;
/** Whatever is larger is no piece, and may be one of several films. */
const LARGEST_PIECE = 50_000_000;
/** What servers call a file that they know nothing about. Many scripts say HTML where they send something else. */
const VAGUE = /^(|text\/(plain|html)|(application|binary)\/(octet-stream|x-binary|binary|force-download))$/;

/** Whether the address is that of the list of a stream, which is no film by itself. */
export const isPlaylist = (url) => /\.(m3u8|mpd)$/i.test(new URL(url).pathname);

/** What an answer brings, as `{ url, kind, size, name }`, or nothing when it is no film or music. */
export function media({ url, statusCode, responseHeaders = [] }) {
	if (!hostOf(url) || statusCode < 200 || statusCode > 299) return undefined;
	const header = (name) => responseHeaders.find((one) => one.name.toLowerCase() === name)?.value ?? "";
	const type = header("content-type").split(";")[0].trim().toLowerCase();
	const path = new URL(url).pathname;
	const name = fileName(path);
	if (type === DASH || /\.mpd$/i.test(path)) return { url, kind: "stream", size: null, name, dash: true };
	if (STREAMS.test(type) || isPlaylist(url)) return { url, kind: "stream", size: null, name };
	const text = TEXTS.test(type) || TEXT_ENDINGS.test(path.toLowerCase());
	const kind = text ? "text" : type.match(/^(video|audio)\//)?.[1];
	if (!kind || (!text && (PIECES.test(type) || PIECE_ENDINGS.test(path.toLowerCase())))) return undefined;
	const whole = header("content-range").match(/\/(\d+)$/)?.[1] ?? header("content-length");
	const size = whole ? Number(whole) : null;
	return !text && size !== null && size < SMALLEST ? undefined : { url, kind, size, name };
}

/** Whether the first bytes of an answer may say more than its server does. */
export function isVague({ method, type, statusCode, responseHeaders = [] }) {
	const header = (name) => responseHeaders.find((one) => one.name.toLowerCase() === name)?.value ?? "";
	// The beginning is only in the first part of a file.
	const begins = statusCode === 200 || (statusCode === 206 && /^bytes 0-/.test(header("content-range")));
	return method === "GET" && type !== "main_frame" && begins && VAGUE.test(header("content-type").split(";")[0].trim().toLowerCase());
}

/** What an answer is by its first `bytes`, in the form of `media`, or nothing when it is no film. */
export function mediaInside(answer, bytes) {
	const words = String.fromCharCode(...bytes.slice(0, 16));
	const name = fileName(new URL(answer.url).pathname);
	if (/^(\u00ef\u00bb\u00bf)?\s*#EXTM3U/.test(words)) return { url: answer.url, kind: "stream", size: null, name, inside: true };
	const ending = words.slice(4, 8) === "ftyp" ? "mp4" : words.startsWith("\u001aE\u00df\u00a3") ? "webm" : undefined;
	if (!ending) return undefined;
	const others = answer.responseHeaders.filter((own) => own.name.toLowerCase() !== "content-type");
	const one = media({ ...answer, responseHeaders: [...others, { name: "Content-Type", value: `video/${ending}` }] });
	return one && { ...one, name: /\.\w{2,4}$/.test(name) ? name : `${name || "video"}.${ending}` };
}

function fileName(path) {
	const last = path.split("/").findLast(Boolean) ?? "";
	try {
		return decodeURIComponent(last);
	} catch {
		return last;
	}
}

/** Without what comes after the question mark, which is often new each time. */
export const bare = (url) => url.split("?")[0];

/**
 * What a video plays that has `src` as its address. A page that puts the video together itself gives
 * it an address that leads nowhere, and then it is one of the streams.
 */
export function behind(list, src) {
	if (!hostOf(src)) return list.filter(({ kind }) => kind === "stream");
	const known = list.find(({ url }) => url === src);
	return [known ?? { url: src, kind: isPlaylist(src) ? "stream" : "video", size: null, name: fileName(new URL(src).pathname) }];
}

/** Whether it is what had this address. A stream may have been renewed since. Two films may differ in just that part. */
export const isAt = ({ url, kind }, address) => url === address || (kind === "stream" && bare(url) === bare(address));

/** The subtitles in a list, without the pieces of a stream. */
export const texts = (list) => whole(list.filter(({ kind }) => kind === "text"));

/** The films and the music that a page has loaded to put them together itself. */
export const loaded = (list) => whole(list.filter(({ kind }) => kind === "video" || kind === "audio"));

/** Without the pieces of a stream: those only differ in their numbers. */
function whole(all) {
	const alike = ({ url }) => bare(url).replace(/\d+/g, "0");
	return all.filter((one) => one.size >= LARGEST_PIECE || all.filter((other) => alike(other) === alike(one)).length <= MOST_ALIKE);
}

/** Whether there may be several of it. */
export const hasQualities = ({ kind }) => kind === "stream" || kind === "page";

/** The title of the page says more than `master.m3u8`. */
export const wish = ({ url, kind, name, sent, inside }, title) => ({ url, name: kind === "stream" ? title : name, sent, stream: inside });

/**
 * The list with one more, or the same list when nothing is new. Addresses that only differ after
 * the question mark are the same thing asked for once more, and the newest one works longest.
 */
export function withFound(list, one) {
	const at = list.findIndex((other) => bare(other.url) === bare(one.url));
	if (at >= 0) {
		const old = list[at];
		// Answers may come in another order than the questions were asked in.
		if (one.asked < old.asked) return list;
		// A login may have been renewed since.
		const same = old.url === one.url && JSON.stringify(old.sent) === JSON.stringify(one.sent);
		if (!same) return list.with(at, one);
		return one.asked > old.asked ? list.with(at, { ...old, asked: one.asked }) : list;
	}
	if (one.kind === "text") return list.filter(({ kind }) => kind === "text").length < MOST_TEXTS ? [...list, one] : list;
	return list.filter(({ kind }) => kind !== "text").length < MOST ? [...list, one] : list;
}

/** What each tab has played, for as long as the browser runs. */
export class Found {
	#turn = Promise.resolve();

	constructor(api) {
		this.api = api;
	}

	async of(tabId) {
		const key = `found:${tabId}`;
		return (await this.api.storage.session.get(key))[key] ?? [];
	}

	add(tabId, one) {
		return this.#inTurn(async () => {
			const list = await this.of(tabId);
			const next = withFound(list, one);
			if (next === list) return;
			await this.api.storage.session.set({ [`found:${tabId}`]: next });
			await this.api.action.setBadgeText({ tabId, text: String(next.length) });
		});
	}

	clear(tabId) {
		return this.#inTurn(() => this.api.storage.session.remove(`found:${tabId}`));
	}

	/** Answers come in crowds, and each has to see what the one before has written. */
	#inTurn(work) {
		// A tab that is gone takes no badge, and that is all that can go wrong.
		this.#turn = this.#turn.then(work).catch(() => {});
		return this.#turn;
	}
}
