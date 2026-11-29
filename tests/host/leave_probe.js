// Leave probe: two players in a friend match through the public host, in silent headless Chrome. One of them
// gives up (real mouse clicks) or closes the page; the probe checks the result, the buttons of the play page and
// that the match server process is gone. It writes a screenshot of each result.
//
// Usage:
//   node tests/host/leave_probe.js <out> <scenario> <launcher-base-url> <host-out-dir> [--game NAME]
// scenario: surrender  player 0 presses Surrender and answers Yes; player 1 must see Victory
//           close      player 1 closes the page; player 0 must see Victory after the grace time of the host
//           again      like surrender, then both players press "Play again" and meet in one new lobby
// The host must run with --disconnect-grace-secs (the probe reads the time it waits from --grace, default 8).
// Sound rule: --alsa-output-device=null, --mute-audio, a null ALSA config, no pulse server. Never the user's Chrome.
"use strict";
const fs = require("node:fs");
const path = require("node:path");
const { createRequire } = require("node:module");
const requireBrowser = createRequire(path.join(__dirname, "..", "browser", "package.json"));
const { chromium } = requireBrowser("playwright-core");

const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const log = (...args) => console.log(new Date().toISOString().slice(11, 23), ...args);

async function widgets(page) {
    return page.evaluate(() => {
        try {
            const raw = window.turts_ui();
            return typeof raw === "string" ? JSON.parse(raw) : raw;
        } catch (e) { return []; }
    });
}

async function phase(page) {
    return page.evaluate(async () => {
        try {
            if (!window.turts_debug_request) return null;
            const v = await window.turts_debug_request();
            const d = typeof v === "string" ? (v ? JSON.parse(v) : null) : v;
            return d && (d.phase || (d.debug && d.debug.phase));
        } catch (e) { return null; }
    });
}

async function waitFor(what, ms, check) {
    const end = Date.now() + ms;
    while (Date.now() < end) {
        const value = await check();
        if (value) return value;
        await sleep(250);
    }
    throw new Error("timeout: " + what);
}

// A real mouse click: the pointer moves and rests on the target first (hover), then presses and releases.
async function click(page, x, y) {
    await page.mouse.move(x, y);
    await sleep(450);
    await page.mouse.down();
    await sleep(90);
    await page.mouse.up();
}

async function widgetCentre(page, id) {
    const row = (await widgets(page)).find((w) => w.id === id && w.visible);
    return row ? [row.rect[0] + row.rect[2] / 2, row.rect[1] + row.rect[3] / 2] : null;
}

function alive(pid) {
    try { process.kill(pid, 0); return true; } catch (e) { return e.code === "EPERM"; }
}

function serverPid(hostOut) {
    const root = path.join(hostOut, "matches");
    const dirs = fs.readdirSync(root);
    if (dirs.length !== 1) throw new Error("expected one match folder, found " + dirs.length);
    return Number(fs.readFileSync(path.join(root, dirs[0], "server.pid"), "utf8").trim());
}

async function main() {
    const [out, scenario, base, hostOut, ...rest] = process.argv.slice(2);
    if (!out || !scenario || !base || !hostOut) throw new Error("usage: see the top of leave_probe.js");
    const game = rest[0] === "--game" ? rest[1] : "holdfast";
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
    const report = { scenario, checks: {} };
    const check = (name, ok, detail) => { report.checks[name] = { ok: !!ok, detail }; log(ok ? "PASS" : "FAIL", name, detail === undefined ? "" : JSON.stringify(detail)); };
    try {
        const newPlayer = async () => {
            const context = await browser.newContext({ viewport: { width: 1280, height: 720 } });
            return context.newPage();
        };
        const p0 = await newPlayer();
        await p0.goto(base + "/", { waitUntil: "domcontentloaded" });
        const id = '.card[data-game="' + game + '"] button[data-mode="friend"]';
        await p0.waitForSelector(id + ":not([disabled])", { timeout: 30000 });
        await p0.click(id);
        await p0.waitForSelector("#friendbox:not([hidden])", { timeout: 30000 });
        const share = await p0.inputValue("#link");
        await Promise.all([p0.waitForURL(/play\.html/), p0.click("#go")]);
        const p1 = await newPlayer();
        await p1.goto(share, { waitUntil: "domcontentloaded" });
        const pid = serverPid(hostOut);
        log("match server pid", pid);
        await waitFor("both in the lobby", 90000, async () => (await phase(p0)) === "Lobby" && (await phase(p1)) === "Lobby");
        for (const page of [p0, p1]) {
            const centre = await waitFor("ready button", 30000, () => widgetCentre(page, "lobby.ready"));
            await page.mouse.click(centre[0], centre[1]);
        }
        await waitFor("both joined", 60000, async () => String(await phase(p0)).startsWith("Joined") && String(await phase(p1)).startsWith("Joined"));
        await sleep(5000);
        await p0.screenshot({ path: path.join(out, "0-playing-p0.png") });
        check("both players are in the running match", true);

        const resultText = async (page) => {
            const row = (await widgets(page)).find((w) => w.id === "result_title" && w.visible);
            return row ? row.text : null;
        };
        let winner;
        let loser;
        let resultAt;
        if (scenario === "surrender" || scenario === "again") {
            const button = await waitFor("surrender button", 20000, () => widgetCentre(p0, "surrender_button"));
            check("the package button is on the screen", true, button);
            await click(p0, button[0], button[1]);
            await sleep(700);
            await p0.screenshot({ path: path.join(out, "1-question-p0.png") });
            // The question is drawn by the engine (Bevy UI): Yes is the left button of the centred box.
            check("the match goes on while the question is open", (await resultText(p0)) === null);
            await click(p0, 543, 399);
            resultAt = Date.now();
            loser = p0;
            winner = p1;
        } else {
            await p1.context().close();
            resultAt = Date.now();
            loser = p1;
            winner = p0;
        }
        const winText = await waitFor("a result for the winner", 120000, () => resultText(winner));
        const seenAfter = (Date.now() - resultAt) / 1000;
        check("the other player sees Victory", winText === "Victory", { text: winText, seconds: seenAfter });
        report.result_seconds = seenAfter;
        await winner.screenshot({ path: path.join(out, "2-result-winner.png") });
        if (scenario !== "close") {
            const lossText = await waitFor("a result for the loser", 30000, () => resultText(loser));
            check("the player who gave up sees Defeat", lossText === "Defeat", { text: lossText });
            await loser.screenshot({ path: path.join(out, "3-result-loser.png") });
            const detail = (await widgets(loser)).find((w) => w.id === "surrender_detail" && w.visible);
            check("the result says that the player surrendered", !!detail, detail && detail.text);
        }
        for (const [name, page] of [["winner", winner], ...(scenario !== "close" ? [["loser", loser]] : [])]) {
            await page.waitForSelector("#play-again:visible", { timeout: 30000 }).catch(() => {});
            const shown = await page.evaluate(() => ["play-again", "back-to-games"].map((id) => { const e = document.getElementById(id); return !!e && !document.getElementById("after-match").hidden; }));
            check(name + " sees Play again and Back to games", shown[0] && shown[1], shown);
        }
        const goneAt = await waitFor("the match server to exit", 60000, async () => (alive(pid) ? null : Date.now()));
        const gone = (goneAt - resultAt) / 1000;
        check("the match server process is gone", true, { seconds_after_the_result: gone });
        report.server_gone_seconds = gone;
        const status = await (await fetch(base + "/api/status")).json();
        await sleep(6000);
        const status2 = await (await fetch(base + "/api/status")).json();
        check("the host freed the table", status2.busy === 0, { before: status, after: status2 });

        if (scenario === "again") {
            await Promise.all([p0.waitForURL(/play\.html/), p0.click("#play-again")]);
            await Promise.all([p1.waitForURL(/play\.html/), p1.click("#play-again")]);
            const urls = [p0.url(), p1.url()];
            const ids = urls.map((u) => new URL(u).searchParams.get("match"));
            check("both players are in the same new match", ids[0] && ids[0] === ids[1], { same: ids[0] === ids[1] });
            await waitFor("both in the new lobby", 90000, async () => (await phase(p0)) === "Lobby" && (await phase(p1)) === "Lobby");
            await p0.screenshot({ path: path.join(out, "4-again-lobby-p0.png") });
            check("both players reach the lobby of the new match", true);
        } else {
            const back = scenario === "close" ? winner : loser;
            await Promise.all([back.waitForURL((u) => new URL(u).pathname === "/"), back.click("#back-to-games")]);
            check("Back to games opens the landing page", true, back.url());
            await back.screenshot({ path: path.join(out, "5-back-to-games.png") });
        }
    } catch (error) {
        log("ERROR", String(error));
        report.error = String(error);
    } finally {
        await browser.close();
    }
    fs.writeFileSync(path.join(out, "report.json"), JSON.stringify(report, null, 2));
    const failed = Object.values(report.checks).some((c) => !c.ok) || report.error;
    process.exitCode = failed ? 1 : 0;
}
main().catch((e) => { console.error(e); process.exit(2); });
