// turts-test-role: harness
"use strict";

// Small helpers for the source scans of the test Chrome rules (silent-chrome-scan.test.js, display-isolation.test.js).
const fs = require("node:fs");
const path = require("node:path");

// The text of the call that starts at `open` (the index of "("), up to the matching ")". Strings are skipped.
function callText(source, open) {
    let depth = 0;
    for (let i = open; i < source.length; i += 1) {
        const char = source[i];
        if (char === "'" || char === '"' || char === "`") {
            for (i += 1; i < source.length && source[i] !== char; i += 1) if (source[i] === "\\") i += 1;
        } else if (char === "(") depth += 1;
        else if (char === ")") { depth -= 1; if (depth === 0) return source.slice(open, i + 1); }
    }
    return source.slice(open);
}

// Every file under `directory` whose name matches `pattern`, with no `node_modules` and no `target` folder.
function walk(directory, pattern) {
    return fs.readdirSync(directory, { withFileTypes: true }).flatMap((entry) => {
        if (entry.name === "node_modules" || entry.name === "target") return [];
        const full = path.join(directory, entry.name);
        if (entry.isDirectory()) return walk(full, pattern);
        return pattern.test(entry.name) ? [full] : [];
    });
}

module.exports = { callText, walk };
