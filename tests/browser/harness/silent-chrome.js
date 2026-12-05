// turts-test-role: harness
"use strict";

// A Chrome that a test starts must stay away from the desktop of the operator: no sound, and no window.
//
// Sound. A Chrome that a test starts OUTSIDE the headed wrapper has no sound isolation: a page that plays sound plays it on
// the desktop of the operator. The wrapper (mc_headed_v6.sh) silences its Chrome with a null ALSA device and a pulse
// server that does not exist. This helper gives a test the same, with no `--mute-audio` and no change to the system
// sound: put `silentEnv(folder)` in the environment of the Chrome process and `SILENT_ARGS` in its arguments.
//
// Window (T-87, 2026-12-05). A session can have `WAYLAND_DISPLAY` set. A headed Chrome then opens its window on the Wayland
// desktop of the operator, not on the Xvfb display in `DISPLAY` (seen in 7 runs of T-72). So `silentEnv` removes the Wayland
// variables, and `SILENT_ARGS` has `--ozone-platform=x11`: the window goes to `DISPLAY` only. The flag is harmless in the
// headless form (Chrome 158: `--headless=new` with the flag and no DISPLAY gives the same screenshot; a headed Chrome under
// xvfb-run gets the same WebGPU adapter with and without the flag).
const fs = require("node:fs");
const path = require("node:path");

const SILENT_ARGS = ["--alsa-output-device=null", "--ozone-platform=x11"];
const NO_PULSE = "unix:/nonexistent/mc-tests-no-pulse";
// The variables that send a Chrome window to a Wayland desktop.
const WAYLAND_VARIABLES = ["WAYLAND_DISPLAY", "WAYLAND_SOCKET"];

// The environment for a Chrome: `base` with the sound isolation and with no Wayland display. A null ALSA configuration is
// written to `folder`.
function silentEnv(folder, base = process.env) {
    const config = path.join(folder, "alsa-null.conf");
    fs.writeFileSync(config, "</usr/share/alsa/alsa.conf>\npcm.!default { type null }\n");
    const env = { ...base, PULSE_SERVER: NO_PULSE, ALSA_CONFIG_PATH: config };
    for (const name of WAYLAND_VARIABLES) delete env[name];
    return env;
}

module.exports = { silentEnv, SILENT_ARGS, NO_PULSE, WAYLAND_VARIABLES };
