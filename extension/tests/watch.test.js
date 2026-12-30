import assert from "node:assert/strict";
import test from "node:test";

import { start } from "../lib/watch.js";
import { browser } from "./browser.js";

const FILE = {
	id: 7,
	url: "https://a.org/get",
	finalUrl: "https://files.a.org/castle.iso?t=1",
	referrer: "https://a.org/list",
	filename: "castle.iso",
	totalBytes: 5_000_000,
	incognito: false,
};

/** A door that answers with this status, or with nothing. */
function door(status, pages = false) {
	const heard = [];
	const fetch = async (url, options) => {
		heard.push({ url, ...options, body: options.body && JSON.parse(options.body) });
		if (!status) throw new TypeError("refused");
		if (url.endsWith("/")) return Response.json({ name: "BloodLust", version: "1", pages });
		return new Response(status === 204 ? null : "{}", { status });
	};
	return { heard, fetch };
}

/** Lets Chromium begin a download, and waits until it is decided. */
async function begins(api, item) {
	const names = [];
	await Promise.all(
		(await api.downloads.onDeterminingFilename.fire(item, (name) => names.push(name))).map((waits) => assert.equal(waits, true)),
	);
	while (names.length === 0) await new Promise((next) => setImmediate(next));
	assert.deepEqual(names, [undefined]);
}

test("a download goes to BloodLust with what the browser would have sent, and leaves the browser", async () => {
	const cookies = { "files.a.org": [{ name: "a", value: "b", path: "/" }] };
	const api = browser({ cookies });
	const { heard, fetch } = door(204);
	start(api, fetch);
	await begins(api, FILE);
	assert.equal(heard.length, 1);
	assert.equal(heard[0].url, "http://127.0.0.1:17866/offer");
	assert.equal(heard[0].headers.Authorization, `Bearer ${"k".repeat(32)}`);
	const { offer, queue } = heard[0].body;
	assert.equal(queue, null);
	assert.deepEqual(Object.keys(offer).sort(), ["folder", "links", "queue", "quiet", "start", "text", "via"]);
	const [link] = offer.links;
	assert.deepEqual([link.url, link.name, link.page], [FILE.finalUrl, "castle.iso", "https://a.org/"]);
	const headers = Object.fromEntries(link.headers.map(({ name, value }) => [name, value]));
	assert.deepEqual(headers, { "User-Agent": navigator.userAgent, Cookie: "a=b" });
	assert.deepEqual(api.called("cancel"), [[7]]);
	assert.deepEqual(api.called("erase"), [[{ id: 7 }]]);
	assert.equal(api.called("notify").length, 0);
});

test("without BloodLust the browser goes on, and it is said once", async () => {
	const api = browser();
	const closed = door();
	start(api, (...what) => closed.fetch(...what));
	await begins(api, FILE);
	await begins(api, FILE);
	assert.equal(api.called("cancel").length, 0);
	const told = api.called("notify");
	assert.equal(told.length, 1);
	assert.equal(told[0][1].message, "BloodLust is not running. The browser downloads it itself.");
	assert.deepEqual(api.called("badge"), [[{ text: "!" }]]);

	closed.fetch = door(204).fetch;
	await begins(api, FILE);
	assert.deepEqual(api.called("badge").at(-1), [{ text: "" }]);
	assert.equal(api.called("cancel").length, 1);
});

test("a click with the key keeps one download with the browser, and an answer to a form stays there", async () => {
	const api = browser();
	const { heard, fetch } = door(204);
	start(api, fetch);
	await api.runtime.onMessage.fire({ held: true });
	await begins(api, FILE);
	assert.equal(heard.length, 0);
	await api.webRequest.onBeforeRequest.fire({ method: "POST", url: FILE.finalUrl });
	while (!api.storage.session.kept.posted) await new Promise((next) => setImmediate(next));
	await begins(api, FILE);
	assert.equal(heard.length, 0);
	await begins(api, { ...FILE, finalUrl: "https://a.org/other.iso" });
	assert.equal(heard.length, 1);
});

test("two forms that are sent at the same time are both known", async () => {
	const api = browser();
	const { heard, fetch } = door(204);
	start(api, fetch);
	const urls = ["https://a.org/one.iso", "https://a.org/two.iso"];
	await Promise.all(urls.map((url) => api.webRequest.onBeforeRequest.fire({ method: "POST", url })));
	for (const finalUrl of urls) await begins(api, { ...FILE, finalUrl });
	assert.equal(heard.length, 0);
});

test("a browser that cannot wait goes on until BloodLust has the download", async () => {
	const early = { ...FILE, finalUrl: undefined, filename: "/downloads/castle.iso", totalBytes: -1, bytesReceived: 0, state: "in_progress" };
	const begins = { ...early, bytesReceived: 1000 };
	const sized = { ...begins, totalBytes: 5_000_000, cookieStoreId: "container-2" };
	const run = async (status, searched) => {
		const api = browser({ chromium: false, searched });
		const { heard, fetch } = door(status);
		start(api, fetch);
		await api.downloads.onCreated.fire(early);
		return { api, offers: heard.length, cancels: api.called("cancel").length };
	};
	const taken = await run(204, [early, sized]);
	assert.deepEqual([taken.offers, taken.cancels], [1, 1]);
	assert.deepEqual(taken.api.called("cookies"), [[{ url: FILE.url, storeId: "container-2" }]]);
	assert.equal(taken.api.called("erase").length, 1);

	const away = await run(undefined, [sized]);
	assert.deepEqual([away.offers, away.cancels], [1, 0]);
	const unknown = await run(204, [begins]);
	assert.deepEqual([unknown.offers, unknown.cancels], [1, 1]);
	const small = await run(204, [{ ...sized, totalBytes: 10 }]);
	assert.deepEqual([small.offers, small.cancels], [0, 0]);
	for (const over of [{ ...sized, state: "complete" }, undefined]) {
		const done = await run(204, over ? [over] : []);
		assert.deepEqual([done.offers, done.cancels], [0, 0]);
	}
});

test("the menu sends links, and the browser takes a single one when BloodLust is away", async () => {
	const page = [
		{ url: "https://a.org/1.zip", name: "" },
		{ url: "https://a.org/2.zip", name: "two.zip" },
		{ url: "https://a.org/1.zip", name: "" },
	];
	const api = browser({ page });
	const open = door(204);
	start(api, open.fetch);
	const tab = { id: 2, url: "https://a.org/list" };
	const base = { pageUrl: tab.url, frameId: 0 };
	await api.contextMenus.onClicked.fire({ ...base, menuItemId: "link", linkUrl: "https://a.org/x" }, tab);
	await api.contextMenus.onClicked.fire({ ...base, menuItemId: "media", srcUrl: "https://a.org/y.png" }, tab);
	await api.contextMenus.onClicked.fire({ ...base, menuItemId: "page" }, tab);
	await api.contextMenus.onClicked.fire({ ...base, menuItemId: "selection", selectionText: "a.org/3.zip" }, tab);
	const offers = open.heard.map(({ body }) => [body.offer.links.map(({ url }) => url), body.offer.text]);
	const both = ["https://a.org/1.zip", "https://a.org/2.zip"];
	assert.deepEqual(offers, [[["https://a.org/x"], ""], [["https://a.org/y.png"], ""], [both, ""], [both, "a.org/3.zip"]]);
	assert.equal(open.heard[0].body.offer.links[0].page, tab.url);
	const inner = "https://b.org/frame";
	await api.contextMenus.onClicked.fire({ ...base, frameUrl: inner, menuItemId: "link", linkUrl: "https://b.org/x" }, tab);
	assert.equal(open.heard.at(-1).body.offer.links[0].page, inner);
	assert.ok(api.called("cookies").every(([{ storeId }]) => storeId === "1"));

	const alone = browser({ page });
	start(alone, door().fetch);
	// The link is around a picture.
	const picture = { srcUrl: "https://a.org/y.png", mediaType: "image" };
	await alone.contextMenus.onClicked.fire({ ...base, ...picture, menuItemId: "link", linkUrl: "https://a.org/x" }, tab);
	await alone.contextMenus.onClicked.fire({ ...base, menuItemId: "page" }, tab);
	assert.deepEqual(alone.called("download"), [[{ url: "https://a.org/x" }]]);
	const told = alone.called("notify").map(([, { message }]) => message);
	assert.deepEqual(told, ["BloodLust is not running. The browser downloads it itself.", "BloodLust is not running."]);

	// The list of a stream is no film, and nobody should think that it is.
	const playlist = "https://a.org/master.m3u8";
	const film = { ...base, menuItemId: "media", mediaType: "video" };
	for (const srcUrl of ["blob:https://a.org/1", playlist]) {
		const stream = browser();
		stream.storage.session.kept["found:2"] = [{ url: playlist, kind: "stream", name: "master.m3u8" }];
		start(stream, door().fetch);
		await stream.contextMenus.onClicked.fire({ ...film, srcUrl }, tab);
		assert.equal(stream.called("download").length, 0);
		const why = "BloodLust is not running. It has to run for this stream, because the browser cannot save it by itself.";
		assert.equal(stream.called("notify")[0][1].message, why);
	}

	const empty = browser();
	start(empty, door().fetch);
	await empty.contextMenus.onClicked.fire({ ...base, menuItemId: "page" }, tab);
	assert.equal(empty.called("notify")[0][1].message, "There are no links here.");
});

test("the menu says why it has nothing to send", async () => {
	const tab = { id: 2, url: "https://a.org/list", title: "The crypt" };
	const run = async (info, { found = [], script, page } = {}) => {
		const api = browser({ page });
		if (script) api.scripting.executeScript = async () => Promise.reject(script);
		if (found.length > 0) api.storage.session.kept["found:2"] = found;
		const { heard, fetch } = door(204);
		start(api, fetch);
		await api.contextMenus.onClicked.fire({ frameId: 0, pageUrl: tab.url, ...info }, tab);
		const links = heard.map(({ body }) => body.offer.links.map(({ url, name }) => [url, name]));
		return { links, texts: heard.map(({ body }) => body.offer.text), told: api.called("notify").map(([, { message }]) => message) };
	};
	const closed = { script: new Error("Cannot access contents of the page") };
	const shut = await run({ menuItemId: "page" }, closed);
	assert.deepEqual(shut, { links: [], texts: [], told: ["The browser lets no extension look into this page."] });
	// The words of the selection come from the browser itself.
	const words = await run({ menuItemId: "selection", selectionText: "a.org/3.zip" }, closed);
	assert.deepEqual(words, { links: [[]], texts: ["a.org/3.zip"], told: [] });

	const film = { menuItemId: "media", mediaType: "video", srcUrl: "blob:https://a.org/1" };
	const stream = { url: "https://a.org/master.m3u8", kind: "stream", name: "master.m3u8" };
	const other = { url: "https://a.org/ad.mp4", kind: "video", name: "ad.mp4" };
	const one = await run(film, { found: [other, stream] });
	assert.deepEqual(one, { links: [[[stream.url, "The crypt"]]], texts: [""], told: [] });
	const nowhere = "The page keeps this in its own memory. What it has loaded is behind the button of BloodLust in the browser.";
	for (const found of [[], [other], [stream, { ...stream, url: "https://a.org/2.m3u8" }]]) {
		assert.deepEqual(await run(film, { found }), { links: [], texts: [], told: [nowhere] });
	}
	const picture = await run({ menuItemId: "media", mediaType: "image", srcUrl: "data:image/png;base64,AA" }, { found: [stream] });
	assert.deepEqual(picture, { links: [], texts: [], told: ["The page keeps this picture in its own memory, where BloodLust cannot reach it."] });
	const mail = await run({ menuItemId: "link", linkUrl: "mailto:a@a.org" });
	assert.deepEqual(mail, { links: [], texts: [], told: ["There are no links here."] });
	const many = Array.from({ length: 2005 }, (_, at) => ({ url: `https://a.org/${at}`, name: "" }));
	assert.deepEqual((await run({ menuItemId: "page" }, { page: many })).told, ["5 links were left out. BloodLust takes 2,000 at a time."]);
	assert.deepEqual((await run({ menuItemId: "page" }, { page: many.slice(4) })).told, ["1 link was left out. BloodLust takes 2,000 at a time."]);
});

test("a download that is over while BloodLust hears of it stays in the list of the browser", async () => {
	const sized = { ...FILE, finalUrl: undefined, bytesReceived: 1000, state: "in_progress" };
	const api = browser({ chromium: false, searched: [sized] });
	api.downloads.cancel = async () => Promise.reject(new Error("Download 7 is already complete"));
	start(api, door(204).fetch);
	await api.downloads.onCreated.fire(sized);
	assert.equal(api.called("erase").length, 0);
});

test("a tab remembers what it played until it goes elsewhere", async () => {
	const api = browser();
	start(api, door(204).fetch);
	const answer = (url, type) => ({ tabId: 1, statusCode: 200, url, responseHeaders: [{ name: "Content-Type", value: type }] });
	const kept = () => (api.storage.session.kept["found:1"] ?? []).map(({ url }) => url);
	const until = async (count) => {
		while (kept().length !== count) await new Promise((next) => setImmediate(next));
	};
	await Promise.all([
		api.webRequest.onResponseStarted.fire(answer("https://a.org/a.mp4", "video/mp4")),
		api.webRequest.onResponseStarted.fire(answer("https://a.org/list.m3u8", "text/plain")),
		api.webRequest.onResponseStarted.fire(answer("https://a.org/page", "text/html")),
		api.webRequest.onResponseStarted.fire({ ...answer("https://a.org/b.mp4", "video/mp4"), tabId: -1 }),
	]);
	await until(2);
	assert.deepEqual(kept(), ["https://a.org/a.mp4", "https://a.org/list.m3u8"]);
	assert.deepEqual(api.called("badge").at(-1), [{ tabId: 1, text: "2" }]);
	await api.webNavigation.onCommitted.fire({ tabId: 1, frameId: 3 });
	await until(2);
	await api.webNavigation.onCommitted.fire({ tabId: 1, frameId: 0 });
	await until(0);
});

test("a new browser gets its menu, and its person the settings", async () => {
	const api = browser();
	start(api, door(204).fetch);
	await api.runtime.onInstalled.fire({ reason: "install" });
	await api.runtime.onInstalled.fire({ reason: "update" });
	assert.equal(api.called("menu").length, 8);
	assert.equal(api.called("menuGone").length, 2);
	assert.equal(api.called("options").length, 1);
});

test("the bar over a video offers what plays there, and sends it", async () => {
	const film = { url: "https://cdn.org/film.mp4?t=1", kind: "video", size: 48_000_000, name: "film.mp4" };
	const stream = { url: "https://cdn.org/master.m3u8?t=1", kind: "stream", size: null, name: "master.m3u8" };
	const sender = { tab: { id: 2, url: "https://a.org/watch", title: "The crypt" }, url: "https://player.org/frame" };
	const run = async (message, { settings, status = 204 } = {}) => {
		const api = browser({ settings });
		api.storage.session.kept["found:2"] = [film, stream];
		const { heard, fetch } = door(status);
		start(api, fetch);
		const answer = await new Promise((next) => api.runtime.onMessage.fire(message, sender, next));
		return { answer, sent: heard.flatMap(({ body }) => body.offer.links.map(({ url, name, page }) => [url, name, page])) };
	};
	const blob = "blob:https://a.org/1";
	assert.deepEqual((await run({ playing: film.url })).answer, [{ url: film.url, name: "film.mp4", size: "48.0 MB", many: false }]);
	assert.deepEqual((await run({ playing: blob })).answer, [{ url: stream.url, name: "master.m3u8", size: "", many: true }]);
	// Two films may differ only after the question mark, and one may come from elsewhere.
	const other = "https://cdn.org/film.mp4?t=2";
	assert.deepEqual((await run({ playing: other })).answer, [{ url: other, name: "film.mp4", size: "", many: false }]);
	for (const settings of [{ bar: false }, { key: "" }, { spared: ["a.org"] }, { spared: ["player.org"] }]) {
		assert.deepEqual((await run({ playing: film.url }, { settings })).answer, []);
	}
	// The page may be fine while the files come from a site that is left alone.
	const settings = { spared: ["cdn.org"] };
	for (const playing of [film.url, blob]) assert.deepEqual((await run({ playing }, { settings })).answer, []);
	assert.deepEqual((await run({ playing: film.url, take: film.url }, { settings })).sent, []);

	const page = "https://player.org/";
	assert.deepEqual(await run({ playing: film.url, take: film.url }), { answer: "", sent: [[film.url, "film.mp4", page]] });
	// The address of a stream may have been renewed since the bar was drawn.
	const older = "https://cdn.org/master.m3u8?t=0";
	assert.deepEqual(await run({ playing: blob, take: older }), { answer: "", sent: [[stream.url, "The crypt", page]] });
	const gone = await run({ playing: blob, take: "https://cdn.org/else.mp4" });
	assert.deepEqual(gone, { answer: "The page plays something else by now.", sent: [] });
	assert.equal((await run({ playing: film.url, take: film.url }, { status: 401 })).answer, "BloodLust does not know this browser. Enter the key from its settings.");
});

test("a page that puts its video together itself goes to BloodLust, if that can load it", async () => {
	const tab = { id: 2, url: "https://www.youtube.com/watch?v=1", title: "The crypt" };
	const cookies = { "www.youtube.com": [{ name: "a", value: "b", path: "/" }], "a.org": [{ name: "a", value: "b", path: "/" }] };
	const run = async (page, { pages = true, take } = {}) => {
		const api = browser({ cookies });
		const { heard, fetch } = door(204, pages);
		start(api, fetch);
		const message = { playing: "blob:https://a.org/1", page, take };
		const answer = await new Promise((next) => api.runtime.onMessage.fire(message, { tab, url: page }, next));
		return { answer, offers: heard.filter(({ url }) => url.endsWith("/offer")).map(({ body }) => body.offer.links[0]) };
	};
	for (const page of [tab.url, "https://www.youtube.com/shorts/1", "https://a.org/film"]) {
		assert.deepEqual((await run(page)).answer, [{ url: page, name: "", size: "", many: true }]);
		assert.deepEqual((await run(page, { pages: false })).answer, []);
	}
	assert.deepEqual((await run("https://www.youtube.com/")).answer, []);
	const sent = async (page) => {
		const { answer, offers } = await run(page, { take: page });
		assert.equal(answer, "");
		return [offers[0].url, offers[0].headers.map(({ name }) => name)];
	};
	// An account that loads videos may be locked, and there it needs none.
	assert.deepEqual(await sent(tab.url), [tab.url, ["User-Agent"]]);
	assert.deepEqual(await sent("https://a.org/film"), ["https://a.org/film", ["User-Agent", "Cookie"]]);
});

test("the bar lists every quality once, and the one that is picked goes along", async () => {
	const tab = { id: 2, url: "https://a.org/watch", title: "The crypt" };
	const kept = [
		{ url: "https://cdn.org/master.m3u8", kind: "stream", size: null, name: "master.m3u8" },
		{ url: "https://cdn.org/1080.m3u8", kind: "stream", size: null, name: "1080.m3u8" },
	];
	const FROM_PAGE = [
		{ label: "Best quality (MP4)", size: 90_000_000 },
		{ label: "1080p MP4", size: 90_000_000 },
		{ label: "720p MP4", size: null },
		{ label: "Audio only (MP3)", size: 4_000_000 },
	];
	const run = async (message, list, answers) => {
		const api = browser();
		api.storage.session.kept["found:2"] = list;
		const offers = [];
		const fetch = async (url, { body }) => {
			if (url.endsWith("/qualities")) return answers ? Response.json(answers(JSON.parse(body).url)) : new Response("", { status: 503 });
			if (url.endsWith("/offer")) offers.push(...JSON.parse(body).offer.links);
			return url.endsWith("/offer") ? new Response(null, { status: 204 }) : Response.json({ pages: true });
		};
		start(api, fetch);
		const answer = await new Promise((next) => api.runtime.onMessage.fire({ playing: "blob:https://a.org/1", page: tab.url, ...message }, { tab, url: tab.url }, next));
		return { answer, offers };
	};
	const names = ({ answer }) => answer.map(({ name, size }) => [name, size]);
	assert.deepEqual(names(await run({ look: true }, [], () => FROM_PAGE)), [
		["Best quality (MP4)", "90.0 MB"],
		["1080p MP4", "90.0 MB"],
		["720p MP4", ""],
		["Audio only (MP3)", "4.0 MB"],
	]);
	// Nothing is on the page, or nobody could say.
	assert.equal((await run({ look: true }, [], () => [])).answer, "BloodLust found no video on this page.");
	assert.deepEqual((await run({ look: true }, [])).answer, []);
	assert.deepEqual((await run({ look: true }, [kept[0]], () => [])).answer, []);
	// The page has loaded the list of all and one of them, and a stream has no other kinds of file.
	const streams = await run({ look: true }, kept, (url) => (url.endsWith("master.m3u8") ? FROM_PAGE : [FROM_PAGE[0]]));
	assert.deepEqual(names(streams), [["1080p", "90.0 MB"], ["720p", ""]]);
	assert.deepEqual(names(await run({ look: true }, kept)), []);
	// Subtitles that the page has loaded, but not the pieces of a stream.
	const text = (name) => ({ url: `https://cdn.org/${name}`, kind: "text", size: 40_000, name });
	const withTexts = [kept[0], text("english.srt"), ...[1, 2, 3, 4, 5].map((nth) => text(`part${nth}.vtt`))];
	const listed = await run({ look: true }, withTexts, () => FROM_PAGE);
	assert.deepEqual(names(listed), [["1080p", "90.0 MB"], ["720p", ""], ["english.srt", "40.0 KB"]]);
	assert.deepEqual(names(await run({ look: true }, withTexts)), [["master.m3u8", ""], ["english.srt", "40.0 KB"]]);
	const file = await run({ take: text("english.srt").url }, withTexts);
	assert.deepEqual([file.offers[0].url, file.offers[0].name], ["https://cdn.org/english.srt", "english.srt"]);

	const { offers } = await run({ take: tab.url, quality: "720p MP4" }, []);
	assert.deepEqual([offers[0].url, offers[0].quality], [tab.url, "720p MP4"]);
});

test("what the browser has sent for a stream is sent once more, and nothing that was for one question", async () => {
	const api = browser({ settings: { bar: true } });
	const { heard, fetch } = door(204);
	start(api, fetch);
	const url = "https://cdn.org/live/master.m3u8";
	const requestHeaders = Object.entries({
		Host: "cdn.org", "User-Agent": "Zen", Referer: "https://player.org/", Origin: "https://player.org", Cookie: "seen=1",
		"X-Token": "abc", Range: "bytes=0-", "Accept-Encoding": "br", "Sec-Fetch-Mode": "cors", "If-None-Match": "x",
	}).map(([name, value]) => ({ name, value }));
	await api.webRequest.onSendHeaders.fire({ tabId: 1, requestId: "5", url, requestHeaders });
	await api.webRequest.onResponseStarted.fire({ tabId: 1, requestId: "5", url, statusCode: 200, responseHeaders: [] });
	await new Promise((next) => setTimeout(next, 20));
	const tab = { id: 1, url: "https://a.org/film", title: "The crypt" };
	const answer = await new Promise((next) => api.runtime.onMessage.fire({ playing: "blob:https://a.org/1", page: tab.url, take: url }, { tab, url: tab.url }, next));
	assert.equal(answer, "");
	const [link] = heard.at(-1).body.offer.links;
	assert.equal(link.page, "https://player.org/");
	const kept = Object.fromEntries(link.headers.map(({ name, value }) => [name, value]));
	assert.deepEqual(kept, { "User-Agent": "Zen", Origin: "https://player.org", Cookie: "seen=1", "X-Token": "abc" });
});

test("a film that a page puts together itself is found by its files, but not by its pieces", async () => {
	const api = browser({ settings: { bar: true } });
	start(api, door(204).fetch);
	const heads = [{ name: "Content-Type", value: "video/mp4" }, { name: "Content-Length", value: "9000000" }];
	for (const name of ["film.mp4", "p1.mp4", "p2.mp4", "p3.mp4", "p4.mp4"])
		await api.webRequest.onResponseStarted.fire({ tabId: 1, requestId: name, url: `https://cdn.org/${name}`, statusCode: 200, responseHeaders: heads });
	await new Promise((next) => setTimeout(next, 20));
	const tab = { id: 1, url: "https://a.org/film", title: "The crypt" };
	const answer = await new Promise((next) => api.runtime.onMessage.fire({ playing: "blob:https://a.org/1", page: tab.url }, { tab, url: tab.url }, next));
	assert.deepEqual(answer.map(({ name }) => name), ["film.mp4"]);
});

test("a film is known by its first bytes, and the page gets all of it", async () => {
	const api = browser({ settings: { bar: true } });
	const filters = [];
	api.webRequest.filterResponseData = () => {
		const own = { written: [], write: (data) => own.written.push(data), disconnect: () => (own.gone = true) };
		filters.push(own);
		return own;
	};
	const { heard, fetch } = door(204);
	start(api, fetch);
	const comes = async (url, type, text, more = {}) => {
		const answer = { tabId: 1, requestId: url, url, method: "GET", type: "xmlhttprequest", statusCode: 200, responseHeaders: [{ name: "Content-Type", value: type }], ...more };
		const before = filters.length;
		await api.webRequest.onHeadersReceived.fire(answer);
		if (filters.length === before) return false;
		const data = Uint8Array.from(text, (one) => one.charCodeAt(0)).buffer;
		filters.at(-1).ondata({ data });
		assert.deepEqual([filters.at(-1).written, filters.at(-1).gone], [[data], true]);
		return true;
	};
	assert.equal(await comes("https://a.org/get?list=1", "text/html; charset=utf-8", "\u00ef\u00bb\u00bf#EXTM3U\n#EXTINF:4,\n"), true);
	assert.equal(await comes("https://a.org/words", "text/plain", "What is #EXTM3U?"), true);
	assert.equal(await comes("https://a.org/film", "application/octet-stream", "\0\0\0\u0020ftypisom"), true);
	// What says plainly what it is, and what does not begin at its beginning, is left alone.
	assert.equal(await comes("https://a.org/data", "application/json", "#EXTM3U"), false);
	assert.equal(await comes("https://a.org/sent", "text/plain", "#EXTM3U", { method: "POST" }), false);
	assert.equal(await comes("https://a.org/later", "text/plain", "#EXTM3U", { statusCode: 206, responseHeaders: [{ name: "Content-Range", value: "bytes 100-200/300" }] }), false);
	await new Promise((next) => setTimeout(next, 20));
	const kept = api.storage.session.kept["found:1"].map(({ url, kind, name }) => [url, kind, name]);
	assert.deepEqual(kept, [["https://a.org/get?list=1", "stream", "get"], ["https://a.org/film", "video", "film.mp4"]]);
	const tab = { id: 1, url: "https://a.org/film", title: "The crypt" };
	await new Promise((next) => api.runtime.onMessage.fire({ playing: "blob:https://a.org/1", page: tab.url, take: "https://a.org/get?list=1" }, { tab, url: tab.url }, next));
	const [link] = heard.at(-1).body.offer.links;
	assert.deepEqual([link.name, link.stream], ["The crypt", true]);
});
