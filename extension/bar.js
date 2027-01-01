// Runs in every page and lays a bar over a video that plays. A click on it hands the video to
// BloodLust. Like the controls of a player it goes away when the pointer rests.

(() => {
	const api = globalThis.browser ?? globalThis.chrome;
	/** Smaller ones are previews and decoration. */
	const SMALLEST = { width: 240, height: 135 };
	const STAYS = 3000;
	/** Whoever reads a list needs longer. */
	const LIST_STAYS = 15000;
	/** Between two questions about the same video, in case its stream is not known yet. */
	const PAUSE = 1000;
	const GAP = 12;
	/** How BloodLust names subtitles: the language, and whether a machine has written them. */
	const SUBTITLES = /^Subtitles \(([\w-]+)(.*)\)$/;
	const DROP = "M8 1C9.600 6.200 14 8.600 14 13A6 6 0 0 1 2 13C2 8.600 6.400 6.200 8 1Z";
	/** The colours are those of `look.css`, which a page cannot see. */
	const LOOK = `
		.bar {
			--cut: 7px;
			position: relative;
			max-width: 300px;
			padding: 1px;
			color: #efded0;
			background: #80715f;
			font: 700 15px/1.2 "Alegreya Sans", Candara, Optima, sans-serif;
			font-variant-numeric: tabular-nums lining-nums;
		}
		.bar, .bar::before {
			clip-path: polygon(var(--cut) 0, calc(100% - var(--cut)) 0, 100% var(--cut), 100% calc(100% - var(--cut)),
				calc(100% - var(--cut)) 100%, var(--cut) 100%, 0 calc(100% - var(--cut)), 0 var(--cut));
		}
		.bar::before { content: ""; position: absolute; inset: 1px; background: #13110f; }
		.line { position: relative; display: flex; }
		button {
			display: flex;
			align-items: center;
			gap: 9px;
			min-width: 0;
			min-height: 36px;
			margin: 0;
			padding: 6px 12px;
			border: 0;
			color: inherit;
			background: none;
			font: inherit;
			text-align: left;
			cursor: pointer;
		}
		button:hover { color: #fcf3e2; background: #8f0808; }
		button:focus-visible { outline: 2px solid #d41a16; outline-offset: -4px; }
		button:hover:focus-visible { outline-color: #fcf3e2; }
		button:disabled { color: inherit; background: none; cursor: default; }
		.take { flex: 1; }
		small { color: #b8a998; font-size: 13px; font-weight: 400; white-space: nowrap; }
		button:hover small { color: inherit; }
		svg { flex: none; width: 16px; height: 20px; }
		.drop { fill: #d41a16; }
		.take:hover:enabled .drop { fill: #fcf3e2; }
		.close { flex: none; padding: 6px 11px; border-left: 1px solid #2b231f; }
		.close svg { width: 10px; height: 10px; stroke: currentColor; stroke-width: 1.5; }
		.list { position: relative; max-height: 292px; overflow-y: auto; border-top: 1px solid #2b231f; scrollbar-width: thin; }
		.list button { width: 100%; min-height: 32px; font-weight: 400; justify-content: space-between; }
		.list span { overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
		.list p { margin: 0; padding: 8px 12px 2px; border-top: 1px solid #2b231f; color: #b8a998; font-size: 13px; font-weight: 400; }
		[hidden] { display: none; }`;

	const played = new Set();
	/** With what they played: many sites play one film after another in the same video. */
	const closed = new WeakMap();
	let shown;
	let hideAt = 0;
	/** The one that played or was pointed at last. An answer about another one comes too late. */
	let meant;
	/** For each video what was asked about it last, and when. */
	const asked = new WeakMap();

	addEventListener("playing", ({ target, isTrusted }) => {
		// A script can say so of thousands of videos, and a picture has no place for the bar.
		if (!isTrusted || !(target instanceof HTMLVideoElement) || !(document.documentElement instanceof HTMLElement)) return;
		forgetGone();
		played.delete(target);
		played.add(target);
		show(target);
	}, true);
	addEventListener("pointermove", (event) => {
		if (played.size === 0) return;
		forgetGone();
		// Players may lie on top of each other, and the one that played last is the one that is meant.
		const over = [...played].findLast((video) => isSeen(video) && isIn(event, video.getBoundingClientRect()));
		if (over || event.target === shown?.host) show(over ?? shown.video);
	}, { capture: true, passive: true });

	/** Some sites show one film after another without loading a new page, or in the same video. */
	const placeOf = (video) => `${location.href} ${video.currentSrc}`;
	/** Nothing is laid over what fills the screen. */
	const isSeen = (video) => !document.fullscreenElement && video.checkVisibility({ visibilityProperty: true, opacityProperty: true });
	const isIn = ({ clientX: x, clientY: y }, box) => x >= box.left && x <= box.right && y >= box.top && y <= box.bottom;

	/** Long pages throw away what is out of sight, and nothing here may keep it. */
	function forgetGone() {
		for (const video of played) if (!video.isConnected) played.delete(video);
	}

	async function show(video) {
		const place = placeOf(video);
		if (shown?.video === video) {
			if (shown.place === place) {
				meant = video;
				hideAt = Math.max(hideAt, Date.now() + STAYS);
				return;
			}
			drop();
		}
		const { width, height } = video.getBoundingClientRect();
		// What repeats without a sound is a moving picture of the page.
		const decoration = video.muted && video.loop;
		if (closed.get(video) === place || !isSeen(video) || decoration || width < SMALLEST.width || height < SMALLEST.height) return;
		meant = video;
		const last = asked.get(video);
		if (last?.place === place && Date.now() < last.at + PAUSE) return;
		const own = { place, at: Date.now() };
		asked.set(video, own);
		const choices = await ask({ playing: video.currentSrc, page: location.href });
		if (meant !== video) {
			// Nobody has seen this answer, so whoever comes back may ask again at once.
			if (asked.get(video) === own) asked.delete(video);
			return;
		}
		// It may have gone on to something else meanwhile, or somebody has closed the bar that another
		// answer has brought.
		if (!choices?.length || placeOf(video) !== place || closed.get(video) === place) return;
		drop();
		shown = { video, place, ...draw(video, choices) };
		hideAt = Date.now() + STAYS;
		follow(shown);
	}

	function drop() {
		shown?.host.remove();
		shown = undefined;
	}

	/** After an update of the extension this copy is an orphan, and nobody answers. */
	async function ask(what) {
		return api.runtime?.id ? api.runtime.sendMessage(what).catch(() => undefined) : undefined;
	}

	/** Keeps the bar in the corner of its video, wherever the page moves that. */
	function follow(bar) {
		if (shown !== bar) return;
		const { video, host, root } = bar;
		const box = video.getBoundingClientRect();
		const gone = !isSeen(video) || box.width === 0;
		if (host.matches(":hover") || root.querySelector(":focus-visible") || bar.isBusy()) hideAt = Math.max(hideAt, Date.now() + STAYS);
		if (gone || Date.now() > hideAt) {
			drop();
			return;
		}
		const right = document.documentElement.clientWidth - Math.min(box.right, document.documentElement.clientWidth);
		host.style.setProperty("top", `${Math.max(box.top, 0) + GAP}px`, "important");
		host.style.setProperty("right", `${right + GAP}px`, "important");
		host.style.setProperty("visibility", box.bottom < GAP * 4 ? "hidden" : "visible", "important");
		requestAnimationFrame(() => follow(bar));
	}

	function draw(video, choices) {
		/** A stream may come in several qualities, and nobody has asked for them yet. */
		const many = choices.some((one) => one.many);
		let rows = choices;
		const host = document.createElement("div");
		// `all` leaves the direction as the page has it, and the words here are English.
		for (const [name, value] of [["all", "initial"], ["direction", "ltr"], ["position", "fixed"], ["z-index", "2147483647"]]) {
			host.style.setProperty(name, value, "important");
		}
		const bar = element("div", "bar");
		const words = element("span", "", "Download video");
		words.setAttribute("role", "status");
		const take = element("button", "take");
		take.append(picture("drop", "0 0 16 20", DROP), words);
		const size = element("small", "", choices.length === 1 ? choices[0].size : "");
		size.hidden = !size.textContent;
		take.append(size);
		const close = element("button", "close");
		close.setAttribute("aria-label", "Close");
		close.append(picture("", "0 0 10 10", "M1 1 9 9M9 1 1 9"));
		const list = element("div", "list");
		const fold = (away) => {
			list.hidden = away;
			if (many || rows.length > 1) take.setAttribute("aria-expanded", String(!away));
			if (!away) hideAt = Date.now() + LIST_STAYS;
		};
		fold(true);

		// Only a person may press these, and not a script of the page.
		const press = (button, act) => button.addEventListener("click", (event) => event.isTrusted && act());
		const send = async ({ url, quality = "" }) => {
			take.disabled = true;
			fold(true);
			const trouble = await ask({ playing: video.currentSrc, page: location.href, take: url, quality });
			words.textContent = trouble === "" ? "Sent to BloodLust" : (trouble ?? "Reload the page and try again.");
			size.hidden = true;
			take.disabled = trouble === "";
			hideAt = Date.now() + STAYS;
		};
		const fill = () => {
			const made = (all) => all.map((one) => {
				const row = element("button");
				const name = inWords(one.name);
				row.title = one.quality ? name : one.url;
				row.append(element("span", "", name), element("small", "", one.size));
				press(row, () => send(one));
				return row;
			});
			const isText = ({ name, text }) => text || SUBTITLES.test(name);
			const texts = rows.filter(isText);
			list.replaceChildren(...made(rows.filter((one) => !isText(one))));
			if (texts.length === 0) return;
			// Those that a person wrote are in the film already.
			const inside = texts.some(({ name }) => SUBTITLES.test(name) && !name.includes("automatic"));
			list.append(element("p", "", inside ? "Subtitles, also inside the video" : "Subtitles"), ...made(texts));
		};
		fill();
		/** Asks once which qualities there are. It begins when the pointer comes near, so that the list is there sooner. */
		let looked;
		let nothing = "";
		const look = () => {
			looked ??= many
				? ask({ playing: video.currentSrc, page: location.href, look: true }).then((found) => {
						nothing = typeof found === "string" ? found : "";
						if (nothing || !found?.length) return;
						rows = found;
						fill();
					})
				: Promise.resolve();
			return looked;
		};
		press(close, () => {
			closed.set(video, placeOf(video));
			drop();
		});
		press(take, async () => {
			if (!list.hidden) {
				fold(true);
				return;
			}
			const said = words.textContent;
			const wait = setTimeout(() => {
				words.textContent = "Looking for qualities";
				bar.busy = true;
			}, 150);
			await look();
			clearTimeout(wait);
			bar.busy = false;
			// Somebody has closed it, or something else plays by now.
			if (shown?.host !== host) return;
			if (placeOf(video) !== shown.place) {
				drop();
				return;
			}
			if (nothing) {
				words.textContent = nothing;
				hideAt = Date.now() + STAYS;
				// The next press asks again.
				looked = undefined;
				return;
			}
			words.textContent = said;
			if (rows.length === 1) send(rows[0]);
			else fold(false);
		});
		take.addEventListener("pointerenter", look);

		const line = element("div", "line");
		line.append(take, close);
		bar.append(line, list);
		const root = host.attachShadow({ mode: "closed" });
		root.append(element("style", "", LOOK), bar);
		document.documentElement.append(host);
		return { host, root, isBusy: () => bar.busy };
	}

	/** `Subtitles (de)` is `German`, in the language of the browser. */
	function inWords(name) {
		const [, code, rest] = name.match(SUBTITLES) ?? [];
		if (!code) return name;
		try {
			return `${new Intl.DisplayNames(undefined, { type: "language" }).of(code.replaceAll("_", "-"))}${rest}`;
		} catch {
			return `${code}${rest}`;
		}
	}

	function element(kind, name = "", text = "") {
		const made = document.createElement(kind);
		made.className = name;
		made.textContent = text;
		return made;
	}

	function picture(name, box, line) {
		const [svg, path] = ["svg", "path"].map((kind) => document.createElementNS("http://www.w3.org/2000/svg", kind));
		svg.setAttribute("class", name);
		svg.setAttribute("viewBox", box);
		svg.setAttribute("aria-hidden", "true");
		path.setAttribute("d", line);
		svg.append(path);
		return svg;
	}
})();
