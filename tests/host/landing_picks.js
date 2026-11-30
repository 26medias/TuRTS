// The rule of the two selectors of the landing page (scripts/host/landing.html, block "picks").
// The test takes the block out of the page and runs it alone, with no DOM.
// Run: node tests/host/landing_picks.js (exit code 0 when every check holds).
const fs = require('fs');
const path = require('path');
const page = fs.readFileSync(path.join(__dirname, '../../scripts/host/landing.html'), 'utf8');
const match = page.match(/\/\/ picks:start[^\n]*\n([\s\S]*?)\/\/ picks:end/);
if (!match) { console.error('the page has no picks block'); process.exit(2); }
const {startPicks, choose} = new Function(match[1] + '\nreturn {startPicks, choose};')();

let failed = 0;
function check(name, got, want) {
    const ok = JSON.stringify(got) === JSON.stringify(want);
    if (!ok) failed++;
    console.log((ok ? 'ok   ' : 'FAIL ') + name + (ok ? '' : ': got ' + JSON.stringify(got) + ' want ' + JSON.stringify(want)));
}
const option = (keys, extra) => Object.assign({
    key: 'faction', label: 'Faction', default: keys[0], distinct: false,
    choices: keys.map(key => ({key, label: key})),
}, extra);
const fresh = o => {
    const picks = {you: {}, computer: {}};
    startPicks(o, picks);
    return {picks, touched: {}};
};
const sides = s => [s.picks.you.faction, s.picks.computer.faction];

// Two choices: the default match is not a mirror.
let two = option(['humans', 'machines']);
let s = fresh(two);
check('two choices: the computer starts on the other choice', sides(s), ['humans', 'machines']);
// The computer follows the player.
choose(two, s.picks, s.touched, 'you', 'machines');
check('two choices: the computer follows the player', sides(s), ['machines', 'humans']);
choose(two, s.picks, s.touched, 'you', 'humans');
check('two choices: the computer follows again', sides(s), ['humans', 'machines']);
// A person touches the selector of the computer: it stays.
choose(two, s.picks, s.touched, 'computer', 'humans');
check('two choices: the computer takes the pick of the person', sides(s), ['humans', 'humans']);
choose(two, s.picks, s.touched, 'you', 'machines');
check('two choices: after a touch the computer no longer follows', sides(s), ['machines', 'humans']);
// The person may pick the same choice for the computer, back on the same choice as before the touch.
s = fresh(two);
choose(two, s.picks, s.touched, 'computer', 'machines');
choose(two, s.picks, s.touched, 'you', 'machines');
check('two choices: a touch on the same value still stops the follow', sides(s), ['machines', 'machines']);

// More than two choices: today's behaviour (a mirror at the start, no follow).
let three = option(['a', 'b', 'c']);
s = fresh(three);
check('three choices: both start on the default', sides(s), ['a', 'a']);
choose(three, s.picks, s.touched, 'you', 'c');
check('three choices: the computer does not follow', sides(s), ['c', 'a']);

// A distinct option with more than two choices: the computer starts on the first other choice, and a clash swaps.
let distinct = option(['a', 'b', 'c'], {distinct: true});
s = fresh(distinct);
check('distinct, three choices: the computer starts on another choice', sides(s), ['a', 'b']);
choose(distinct, s.picks, s.touched, 'you', 'b');
check('distinct, three choices: a clash gives the other side the old choice', sides(s), ['b', 'a']);

// A distinct option with two choices never gives a mirror.
let pair = option(['x', 'y'], {distinct: true});
s = fresh(pair);
choose(pair, s.picks, s.touched, 'computer', 'x');
check('distinct, two choices: a touch swaps', sides(s), ['y', 'x']);

// One choice only: nothing to follow.
let one = option(['only']);
s = fresh(one);
choose(one, s.picks, s.touched, 'you', 'only');
check('one choice: both stay', sides(s), ['only', 'only']);

process.exit(failed ? 1 : 0);
