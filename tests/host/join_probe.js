// Join probe: drive the landing page (or open play addresses) in a silent headless Chrome and report whether the
// pages joined their match.
// Usage:
//   node tests/host/join_probe.js <out> <seconds> --flow computer|friend [--game NAME] <launcher-base-url>
//   node tests/host/join_probe.js <out> <seconds> <play-url> [<play-url> ...]
// Flow "computer": open the landing page, press "Play against the computer", wait for the join.
// Flow "friend": press "Play with a friend", open the game, then a second player opens the shared link.
// Each player has its own browser context (the client keeps its identity in sessionStorage per tab).
// Sound rule: --alsa-output-device=null, --mute-audio, a null ALSA config, no pulse server.
// Profile: Playwright makes its own temporary profile folder for launch() and deletes it at close.
// WebGPU on this Linux computer: --enable-unsafe-webgpu --enable-features=Vulkan --use-angle=vulkan.
"use strict";
const fs = require("node:fs");
const path = require("node:path");
const { createRequire } = require("node:module");
const requireBrowser = createRequire(path.join(__dirname, "..", "browser", "package.json"));
const { chromium } = requireBrowser("playwright-core");

const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

async function watch(context, url, index, out) {
    const page = await context.newPage();
    const record = { url, errors: [], failed: [], console: [] };
    page.on("console", (m) => { if (record.console.length < 10 && ["error", "warning"].includes(m.type())) record.console.push(m.text().slice(0, 300)); });
    page.on("pageerror", (e) => record.errors.push(String(e).slice(0, 300)));
    page.on("response", (r) => { if (r.status() >= 400) record.failed.push(r.status() + " " + r.url().slice(0, 150)); });
    if (url) await page.goto(url, { waitUntil: "domcontentloaded" });
    return { page, record, index, out };
}

async function poll(player) {
    const { page, record } = player;
    const debug = await page.evaluate(async () => {
        try {
            if (window.turts_error) return { error: String(window.turts_error) };
            if (!window.turts_debug_request) return null;
            const v = await window.turts_debug_request();
            return typeof v === "string" ? (v ? JSON.parse(v) : null) : v;
        } catch (e) { return { error: String(e) }; }
    });
    record.phase = debug && (debug.phase || (debug.debug && debug.debug.phase));
    if (debug && debug.error) record.debug_error = debug.error;
    record.page_url = page.url().replace(/\?.*/, "?...");
    record.joined = typeof record.phase === "string" && record.phase.startsWith("Joined");
}

async function main() {
    const args = process.argv.slice(2);
    const [out, seconds] = args;
    let flow = null;
    let rest = args.slice(2);
    let game = null;
    if (rest[0] === "--flow") { flow = rest[1]; rest = rest.slice(2); }
    if (rest[0] === "--game") { game = rest[1]; rest = rest.slice(2); }
    if (!out || !seconds || rest.length === 0) throw new Error("usage: see the top of join_probe.js");
    fs.mkdirSync(out, { recursive: true });
    const alsa = path.join(out, "alsa-null.conf");
    fs.writeFileSync(alsa, "</usr/share/alsa/alsa.conf>\npcm.!default { type null }\n");
    const browser = await chromium.launch({
        executablePath: process.env.CHROME_BIN || "/usr/bin/google-chrome",
        headless: true,
        args: ["--alsa-output-device=null", "--mute-audio", "--enable-gpu", "--enable-unsafe-webgpu",
               "--enable-features=Vulkan", "--use-angle=vulkan"],
        ignoreDefaultArgs: ["--enable-unsafe-swiftshader"],
        env: { ...process.env, PULSE_SERVER: "unix:/nonexistent/no-pulse", ALSA_CONFIG_PATH: alsa },
    });
    const players = [];
    const notes = {};
    try {
        const newPlayer = async (url) => {
            const context = await browser.newContext({ viewport: { width: 1280, height: 720 } });
            const player = await watch(context, url, players.length, out);
            players.push(player);
            return player;
        };
        if (flow) {
            const base = rest[0];
            const first = await newPlayer(base + "/");
            const page = first.page;
            // One card for each game, built from /api/games. The default is the first card.
            await page.waitForSelector(".card", { timeout: 20000 });
            notes.cards = await page.$$eval(".card", (cards) => cards.map((c) => c.dataset.game + ": " + c.querySelector("h2").textContent));
            game = game || await page.$eval(".card", (c) => c.dataset.game);
            notes.game = game;
            const id = '.card[data-game="' + game + '"] button[data-mode="' + flow + '"]';
            await page.waitForSelector(id + ":not([disabled])", { timeout: 20000 });
            notes.nogpu_box_hidden = await page.evaluate(() => document.getElementById("nogpu").hidden);
            await page.click(id);
            if (flow === "friend") {
                await page.waitForSelector("#friendbox:not([hidden])", { timeout: 30000 });
                notes.share_link = await page.inputValue("#link");
                await Promise.all([page.waitForURL(/play\.html/), page.click("#go")]);
                await newPlayer(notes.share_link);
            } else {
                await page.waitForURL(/play\.html/, { timeout: 30000 });
            }
        } else {
            for (const url of rest) await newPlayer(url);
        }
        const deadline = Date.now() + Number(seconds) * 1000;
        const pressed = new Set();
        while (Date.now() < deadline && !players.every((p) => p.record.joined)) {
            for (const player of players) await poll(player);
            // Friend flow: when both players are in the lobby, each presses Ready (the button rectangle comes
            // from the client's widget list, in window pixels), then the match counts down and starts.
            if (flow === "friend" && players.length === 2 && players.every((p) => p.record.phase === "Lobby")) {
                for (const player of players) {
                    if (pressed.has(player.index)) continue;
                    const rect = await player.page.evaluate(() => {
                        const raw = window.turts_ui();
                        const rows = typeof raw === "string" ? JSON.parse(raw) : raw;
                        const ready = rows.find((row) => row.id === "lobby.ready" && row.visible);
                        return ready ? ready.rect : null;
                    });
                    if (!rect) continue;
                    await player.page.mouse.click(rect[0] + rect[2] / 2, rect[1] + rect[3] / 2);
                    pressed.add(player.index);
                    notes["ready_pressed_player" + player.index] = true;
                }
            }
            await sleep(500);
        }
        for (const player of players) {
            await player.page.screenshot({ path: path.join(out, "player" + player.index + ".png") });
        }
    } finally {
        await browser.close();
    }
    const result = { notes, players: players.map((p) => p.record) };
    console.log(JSON.stringify(result, null, 2));
    process.exitCode = players.length > 0 && players.every((p) => p.record.joined) ? 0 : 1;
}
main().catch((e) => { console.error(e); process.exit(2); });
