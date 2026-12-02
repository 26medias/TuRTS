// turts-test-role: unit
"use strict";

const assert = require("node:assert/strict");
const { deflateSync } = require("node:zlib");
const { test } = require("node:test");
const { FORGE_MAP, OWNED_CENTRE, START_CAMERAS, seedFor, startCamera } = require("./forge-pixels.js");

const SLOT_1 = [230, 159, 0];

function crc32(bytes) {
    let crc = 0xffffffff;
    for (const byte of bytes) {
        crc ^= byte;
        for (let bit = 0; bit < 8; bit += 1) crc = (crc >>> 1) ^ (0xedb88320 & -(crc & 1));
    }
    return (crc ^ 0xffffffff) >>> 0;
}

function chunk(type, data) {
    const length = Buffer.alloc(4);
    length.writeUInt32BE(data.length);
    const body = Buffer.concat([Buffer.from(type, "ascii"), data]);
    const crc = Buffer.alloc(4);
    crc.writeUInt32BE(crc32(body));
    return Buffer.concat([length, body, crc]);
}

// A 1280x720 dark-green PNG with one slot 1 body (20x16) centred on each point of `bodies`.
function screenshot(bodies) {
    const width = 1280;
    const height = 720;
    const raw = Buffer.alloc((width * 4 + 1) * height);
    for (let y = 0; y < height; y += 1) {
        for (let x = 0; x < width; x += 1) {
            const offset = y * (width * 4 + 1) + 1 + x * 4;
            raw[offset] = 30; raw[offset + 1] = 50; raw[offset + 2] = 30; raw[offset + 3] = 255;
        }
    }
    for (const body of bodies) {
        for (let y = body.y - 8; y < body.y + 8; y += 1) {
            for (let x = body.x - 10; x < body.x + 10; x += 1) {
                const offset = y * (width * 4 + 1) + 1 + x * 4;
                [raw[offset], raw[offset + 1], raw[offset + 2]] = SLOT_1;
            }
        }
    }
    const header = Buffer.alloc(13);
    header.writeUInt32BE(width, 0);
    header.writeUInt32BE(height, 4);
    header[8] = 8;
    header[9] = 6;
    return Buffer.concat([Buffer.from([137, 80, 78, 71, 13, 10, 26, 10]), chunk("IHDR", header), chunk("IDAT", deflateSync(raw)), chunk("IEND", Buffer.alloc(0))]);
}

// A fake harness io: each screenshot shows the same bodies; saves are kept by name.
function fakeIo(bodies) {
    const saved = new Map();
    let shots = 0;
    return {
        saved,
        shots: () => shots,
        async screenshot() { shots += 1; return screenshot(bodies); },
        async save(name, bytes) { saved.set(name, bytes.toString("utf8")); },
        async wait() {},
    };
}

test("both window 2 start cameras put the far drone where the hosted runs drew it", () => {
    // scene-checkpoints.json, window 2, input 441, unit 10 (forge:drone at [30, 4]) ground_screen_center:
    // pull-request run 46740885961 (passed): [687.737, 311.318], camera on both own drones;
    // push run 46763224523 (failed): [640, 360.0001], camera on the far drone alone.
    const early = seedFor(OWNED_CENTRE[1], FORGE_MAP.farDrone);
    const late = seedFor(FORGE_MAP.farDrone, FORGE_MAP.farDrone);
    assert.ok(Math.hypot(early.x - 687.737, early.y - 311.318) < 1, JSON.stringify(early));
    assert.ok(Math.hypot(late.x - 640, late.y - 360.0001) < 1, JSON.stringify(late));
    assert.deepEqual(START_CAMERAS[2], [OWNED_CENTRE[1], FORGE_MAP.farDrone]);
});

test("startCamera reads the late start (far drone alone) from the screen", async () => {
    const io = fakeIo([seedFor(FORGE_MAP.farDrone, FORGE_MAP.farDrone)]);
    const lookAt = await startCamera(io, 2, 1, FORGE_MAP.farDrone, "m3-drone-camera");
    assert.deepEqual(lookAt, FORGE_MAP.farDrone);
    assert.deepEqual(JSON.parse(io.saved.get("m3-drone-camera.json")).look_at, FORGE_MAP.farDrone);
    assert.ok(![...io.saved.keys()].some((name) => name.endsWith("-driver-stop.json")));
});

test("startCamera reads the early start (both drones) from the screen", async () => {
    const io = fakeIo([seedFor(OWNED_CENTRE[1], FORGE_MAP.farDrone)]);
    assert.deepEqual(await startCamera(io, 2, 1, FORGE_MAP.farDrone, "m3-drone-camera"), OWNED_CENTRE[1]);
});

test("startCamera stops with a record when no start seed shows the drone", async () => {
    const io = fakeIo([]);
    assert.equal(await startCamera(io, 2, 1, FORGE_MAP.farDrone, "m3-drone-camera", 3), null);
    assert.equal(io.shots(), 3);
    assert.match(io.saved.get("m3-drone-camera-driver-stop.json"), /no slot 1 colour at a start camera seed of window 2/);
});

test("startCamera stops with a record when both start seeds show slot 1 colour", async () => {
    const io = fakeIo([seedFor(OWNED_CENTRE[1], FORGE_MAP.farDrone), seedFor(FORGE_MAP.farDrone, FORGE_MAP.farDrone)]);
    assert.equal(await startCamera(io, 2, 1, FORGE_MAP.farDrone, "m3-drone-camera"), null);
    assert.match(io.saved.get("m3-drone-camera-driver-stop.json"), /at 2 start camera seeds/);
});
