// turts-test-role: unit
"use strict";

// A test Chrome must never open its window on the desktop of the operator (T-87). In a session with `WAYLAND_DISPLAY`, a
// headed Chrome under xvfb-run opened on the Wayland desktop and not on the Xvfb display (7 runs of T-72). The rule:
//   - a JavaScript start of a Chrome that can be headed (`.launch(`, `launchPersistentContext(`, or `spawn(`/`execFile(` of
//     the Chrome binary) shows `silentEnv(` (it removes the Wayland variables) and `SILENT_ARGS` (it has
//     `--ozone-platform=x11`) in its own call text. A start with a literal `--headless` or `headless: true` cannot open a
//     window and is out of this rule (the sound rule of silent-chrome-scan.test.js still applies to it);
//   - a shim that execs the Chrome binary without `--headless` carries `--ozone-platform=x11` on its exec line;
//   - a shell script that starts a Chrome itself passes `--ozone-platform=x11`.
// Scope: every JavaScript file under tests/browser, scripts and docs/measurements/probes, and every shell script under
// scripts and docs/measurements/probes. Known gap, as for the sound scan: a Chrome that a helper function starts out of
// sight of the scan (the call text is in another file) passes; review must catch it.
const assert = require("node:assert/strict");
const fs = require("node:fs");
const os = require("node:os");
const path = require("node:path");
const test = require("node:test");
const vm = require("node:vm");
const { spawnSync } = require("node:child_process");
const { createRequire } = require("node:module");
const { silentEnv, SILENT_ARGS, WAYLAND_VARIABLES } = require("./silent-chrome.js");
const { callText, walk } = require("./source-scan.js");

const REPO_ROOT = path.resolve(__dirname, "../../..");
const SCOPE = ["tests/browser", "scripts", "docs/measurements/probes"];
const OWN = ["display-isolation.test.js", "silent-chrome-scan.test.js", "silent-chrome.js", "source-scan.js"].map((name) => path.join(__dirname, name));
const X11 = "--ozone-platform=x11";

const headlessOnly = (text) => /--headless/.test(text) || /headless\s*:\s*true\b/.test(text);

// The starts of a JavaScript source that can open a window on the desktop: a list of short descriptions.
function exposedStarts(source) {
    const found = [];
    const check = (text, what) => {
        if (headlessOnly(text)) return;
        if (!/silentEnv\(/.test(text) || !/SILENT_ARGS/.test(text)) found.push(`${what} has no silentEnv and SILENT_ARGS`);
    };
    for (const match of source.matchAll(/\b(spawn|spawnSync|execFile|execFileSync)\(/g)) {
        const text = callText(source, match.index + match[0].length - 1);
        const first = text.slice(1).split(",")[0];
        if (/chrome/i.test(first)) check(text, `${match[1]}(${first.trim()})`);
    }
    for (const match of source.matchAll(/(\.launch|launchPersistentContext)\(/g)) {
        check(callText(source, match.index + match[0].length - 1), `${match[1].replace(/^\./, "")}(`);
    }
    for (const line of source.split("\n")) {
        if (/exec\s+'?\$\{CHROME\}/.test(line) && !/--headless/.test(line) && !line.includes(X11)) found.push(`a shim execs a headed Chrome with no ${X11}: ${line.trim().slice(0, 60)}`);
    }
    return found;
}

// The problem of a shell script that starts a Chrome itself without the flag (the start forms of the sound scan).
function scriptExposed(source) {
    const code = source.split("\n").filter((line) => !/^\s*#/.test(line)).join("\n");
    const starts = /"\$CHROME_BIN"\s+"\$\{|\b(?:exec\s+)?(?:google-chrome|chromium)(?:-browser)?\s+--(?!version\b)[a-z]/.test(code);
    return starts && !code.includes(X11) ? [`starts a Chrome and never gives ${X11}`] : [];
}

function scopeFiles(pattern) {
    return SCOPE.flatMap((dir) => walk(path.join(REPO_ROOT, dir), pattern)).filter((file) => !OWN.includes(file));
}

// `[relative path, problem]` for every file in scope. `read(file)` gives the source (a test can plant one).
function scopeProblems(read = (file) => fs.readFileSync(file, "utf8")) {
    const js = scopeFiles(/\.(?:js|mjs|cjs)$/).flatMap((file) => exposedStarts(read(file)).map((what) => [path.relative(REPO_ROOT, file), what]));
    const sh = scopeFiles(/\.sh$/).flatMap((file) => scriptExposed(read(file)).map((what) => [path.relative(REPO_ROOT, file), what]));
    return [...js, ...sh];
}

test("silentEnv removes the Wayland variables and keeps DISPLAY; SILENT_ARGS forces X11", () => {
    const folder = fs.mkdtempSync(path.join(os.tmpdir(), "display-isolation-"));
    try {
        const env = silentEnv(folder, { DISPLAY: ":99", WAYLAND_DISPLAY: "wayland-0", WAYLAND_SOCKET: "7", KEEP: "1" });
        assert.equal(env.DISPLAY, ":99");
        assert.equal(env.KEEP, "1");
        for (const name of ["WAYLAND_DISPLAY", "WAYLAND_SOCKET"]) assert.ok(!(name in env), `${name} is removed`);
        assert.deepEqual(WAYLAND_VARIABLES, ["WAYLAND_DISPLAY", "WAYLAND_SOCKET"]);
        assert.ok(SILENT_ARGS.includes(X11));
    } finally { fs.rmSync(folder, { recursive: true, force: true }); }
});

// Load harness/run.js as checkpoint-run.test.js does, with a fake playwright that records the launch options and stops.
async function harnessLaunchOptions(sandboxEnv) {
    const output = fs.mkdtempSync(path.join(os.tmpdir(), "display-isolation-run-"));
    const saved = process.env.WAYLAND_DISPLAY;
    process.env.WAYLAND_DISPLAY = "wayland-of-the-operator";
    try {
        const paramsPath = path.join(output, "params.json");
        fs.writeFileSync(paramsPath, "{}");
        const filename = path.join(__dirname, "run.js");
        const localRequire = createRequire(filename);
        const driverPath = path.join(output, "driver.js");
        const oraclePath = path.join(output, "oracle.js");
        let options = null;
        const requireForRun = (name) => {
            if (name === "playwright-core") return { chromium: { launch: async (given) => { options = given; throw new Error("stop after the launch"); } } };
            if (name === driverPath) return { drive: async () => {} };
            if (name === oraclePath) return { judge: async () => {} };
            return localRequire(name);
        };
        const sandbox = { __dirname: path.dirname(filename), require: requireForRun, module: { exports: {} }, process: { env: sandboxEnv }, console: { log() {}, error() {} } };
        vm.runInNewContext(fs.readFileSync(filename, "utf8") + "\nmodule.exports.runForTest = run;", sandbox, { filename });
        await assert.rejects(sandbox.module.exports.runForTest({ paramsPath, driverPath, oraclePath, outDir: output, url: "http://fixture.invalid", width: 1280, height: 720, deviceScaleFactor: 1 }), /stop after the launch/);
        assert.ok(options, "the harness called chromium.launch");
        return options;
    } finally {
        if (saved === undefined) delete process.env.WAYLAND_DISPLAY; else process.env.WAYLAND_DISPLAY = saved;
        fs.rmSync(output, { recursive: true, force: true });
    }
}

test("the harness launch has no WAYLAND_DISPLAY and has --ozone-platform=x11, headed, headless, and with its own argument list", async () => {
    for (const env of [{ MC_BROWSER_HEADED: "1" }, {}, { MC_BROWSER_HEADED: "1", MC_CHROME_ARGS_JSON: '["--enable-gpu"]' }]) {
        const options = await harnessLaunchOptions(env);
        assert.equal(options.headless, env.MC_BROWSER_HEADED !== "1", JSON.stringify(env));
        assert.ok(!("WAYLAND_DISPLAY" in options.env), `no WAYLAND_DISPLAY: ${JSON.stringify(env)}`);
        assert.ok(options.args.includes(X11), `the flag: ${JSON.stringify(env)}`);
    }
});

test("every file in scope that can start a headed Chrome keeps it away from the desktop", () => {
    const files = scopeFiles(/\.(?:js|mjs|cjs|sh)$/).map((file) => path.relative(REPO_ROOT, file));
    for (const known of ["tests/browser/harness/run.js", "tests/browser/damage-win.js", "tests/browser/terrain-group/focus-pointer.test.js", "scripts/mp1-play.sh"]) {
        assert.ok(files.includes(known), `${known} is in the scope`);
    }
    assert.deepEqual(scopeProblems(), []);
});

test("the scan is red on the launch forms of before T-87", () => {
    const planted = {
        "tests/browser/damage-win.js": "browser=await chromium.launchPersistentContext(result.profile,{executablePath:'/usr/bin/google-chrome',headless:false,viewport:{width:1280,height:720},args:['--enable-gpu','--alsa-output-device=null']});",
        "tests/browser/utilities.js": "context = await chromium.launchPersistentContext(profile, {executablePath, headless: false, env: {...process.env, DISPLAY: display}, args: ['--alsa-output-device=null']});",
        "scripts/mp1-play.sh": "printf '%s\\n' --alsa-output-device=null\nexport PULSE_SERVER=x\n\"$CHROME_BIN\" \"${ARGS[@]}\" \"$URL\" >\"$PROFILE.chrome.log\" 2>&1 &\n",
    };
    const found = scopeProblems((file) => planted[path.relative(REPO_ROOT, file)] ?? fs.readFileSync(file, "utf8"));
    assert.deepEqual(found, [
        ["tests/browser/damage-win.js", "launchPersistentContext( has no silentEnv and SILENT_ARGS"],
        ["tests/browser/utilities.js", "launchPersistentContext( has no silentEnv and SILENT_ARGS"],
        ["scripts/mp1-play.sh", `starts a Chrome and never gives ${X11}`],
    ]);
});

test("the scan finds each headed form and passes the helper and the headless forms", () => {
    assert.equal(exposedStarts("await chromium.launch({ executablePath: C, headless, args: ['--alsa-output-device=null'], env: silentEnv(d) });").length, 1, "env alone is not enough");
    assert.equal(exposedStarts("await chromium.launch({ executablePath: C, headless, args: SILENT_ARGS, env: process.env });").length, 1, "args alone are not enough");
    assert.equal(exposedStarts("await chromium.launch({ executablePath: C, headless, args: SILENT_ARGS, env: silentEnv(d) });").length, 0);
    assert.equal(exposedStarts("await chromium.launch({ executablePath: C, headless: true, args: [] });").length, 0, "headless only");
    assert.equal(exposedStarts("spawn(CHROME, ['--remote-debugging-port=1'], { env: process.env });").length, 1);
    assert.equal(exposedStarts("spawn(CHROME, ['--headless=new'], { env: process.env });").length, 0, "headless only");
    assert.equal(exposedStarts("spawn(CHROME, [...SILENT_ARGS], { env: silentEnv(d) });").length, 0);
    assert.equal(exposedStarts("spawn('bash', [PLAY], { env: { CHROME_BIN: shim } })").length, 0, "not a Chrome start");
    assert.equal(exposedStarts("fs.writeFileSync(shim, `#!/bin/sh\\nexec '${CHROME}' --alsa-output-device=null \"$@\"\\n`);").length, 1);
    assert.equal(exposedStarts("fs.writeFileSync(shim, `#!/bin/sh\\nexec '${CHROME}' --headless=new --alsa-output-device=null \"$@\"\\n`);").length, 0);
    assert.equal(exposedStarts("fs.writeFileSync(shim, `#!/bin/sh\\nexec '${CHROME}' --ozone-platform=x11 \"$@\"\\n`);").length, 0);
    assert.deepEqual(scriptExposed('{ google-chrome --version; } >> "$LOG"'), [], "a version query is not a start");
    assert.equal(scriptExposed('"$CHROME_BIN" "${ARGS[@]}" "$URL" &').length, 1);
    assert.deepEqual(scriptExposed('ARGS+=(--ozone-platform=x11)\n"$CHROME_BIN" "${ARGS[@]}" "$URL" &'), []);
});

test("mp1-play.sh gives the flag to the silent form only; cold-play.sh removes WAYLAND_DISPLAY", () => {
    const play = path.join(REPO_ROOT, "scripts/mp1-play.sh");
    const plan = (form) => spawnSync("bash", [play, "--print-plan", form], { encoding: "utf8", env: { ...process.env, MC_LOCK_RUN: "" } }).stdout.match(/^CHROME: (.*)$/m)[1];
    assert.ok(plan("--silent").split(" ").includes(X11), "the silent form (a test Chrome) has the flag");
    assert.ok(!plan("--with-sound").includes("ozone-platform"), "the person form (the operator plays on the desktop) is unchanged");
    const cold = fs.readFileSync(path.join(REPO_ROOT, "scripts/cold-play.sh"), "utf8").split("\n").filter((line) => !/^\s*#/.test(line)).join("\n");
    assert.match(cold, /env -u WAYLAND_DISPLAY bash "\$ROOT\/scripts\/mp1-play\.sh"/);
});
