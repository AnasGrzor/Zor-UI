// Verify gate: an agent that changed the app's code can't end its turn until it has run the real build and read its log.
// `node verify-gate.js prompt` runs on UserPromptSubmit: it notes what the code looked like when the turn started.
// `node verify-gate.js tool` runs on PostToolUse (Bash|PowerShell|Read): it notes when the real app ran and when zorui.log was read.
// `node verify-gate.js stop` runs on Stop: if the code changed this turn, it blocks the stop until
//   1. a fresh dev, dev-release, or release executable was used, or the packaged release was used when shipping,
//   2. that executable ran after the last change, and
//   3. zorui.log was read after that run.
// "cargo test" and "cargo build" don't count as running it. See "Verify the work in the real app" in CLAUDE.md.
// shortcut: it checks that the agent ran the app and read the log, not that the feature works; the report must say what it saw.
// After MAX_BLOCKS refusals in one turn it lets the stop through and tells the user what was left unverified, so an agent that
// truly can't verify (it needs the user's voice, say) doesn't loop forever.
const fs = require('fs');
const os = require('os');
const path = require('path');
const crypto = require('crypto');
const { execFileSync } = require('child_process');

const MAX_BLOCKS = 4;
const NOTICE = /<task-notification>|\[SYSTEM NOTIFICATION/;
const PACKAGE = /(?:^|[;&|\n]|\s-File\s+)\s*(?:&\s*)?(?:"(?:[^"\n]*[\\/])?build-release\.ps1"|'(?:[^'\n]*[\\/])?build-release\.ps1'|(?:[^\s;&|"'\n]*[\\/])?build-release\.ps1)(?=[\s;&|]|$)/i;
const PUBLISH = /(?:^|[;&|\n])\s*gh(?:\.exe)?\s+release\s+(?:create|upload|edit)\b/i;
const LOG_READ = /\b(?:Get-Content|gc|cat|tail|type|rg|grep|Select-String|ReadAllText|ReadAllLines)\b[^\n;]*\bzorui\.log\b/i;
const artifactPaths = {
  dev: 'native/zor-ui/target/debug/zorui.exe',
  devRelease: 'native/zor-ui/target/dev-release/zorui.exe',
  release: 'native/zor-ui/target/release/zorui.exe',
  public: 'native/zor-ui/target/public-release/release/zorui.exe',
  staged: 'dist/app/zorui.exe',
};

let input = {};
try { input = JSON.parse(fs.readFileSync(0, 'utf8') || '{}'); } catch {}
const root = process.env.CLAUDE_PROJECT_DIR || input.cwd || process.cwd();
const stateFile = path.join(os.tmpdir(), `claude-verify-${input.session_id || 'nosession'}.json`);
const load = () => { try { return JSON.parse(fs.readFileSync(stateFile, 'utf8')); } catch { return null; } };
const save = (s) => fs.writeFileSync(stateFile, JSON.stringify(s));

// The app's source as it is now: every tracked or new file under native/ (not ignored ones like target/), by size and time.
function source() {
  let files = [];
  try {
    files = execFileSync('git', ['-C', root, 'ls-files', '-co', '--exclude-standard', '--', 'native'], { encoding: 'utf8', windowsHide: true })
      .split('\n').filter(Boolean);
  } catch { return { fp: 'nogit', newest: 0 }; }
  const h = crypto.createHash('sha1');
  let newest = 0;
  for (const f of files.sort()) {
    let st;
    try { st = fs.statSync(path.join(root, f)); } catch { h.update(`${f}:gone\n`); continue; }
    h.update(`${f}:${st.size}:${st.mtimeMs}\n`);
    newest = Math.max(newest, st.mtimeMs);
  }
  return { fp: h.digest('hex'), newest };
}

const fileHash = (p) => crypto.createHash('sha1').update(fs.readFileSync(p)).digest('hex');

function artifact(key, newest) {
  const file = path.resolve(root, artifactPaths[key]);
  try {
    const stat = fs.statSync(file);
    if (stat.isFile() && stat.mtimeMs >= newest) {
      return { file, stamp: `${stat.mtimeMs}:${stat.size}` };
    }
  } catch {}
}

function executableRuns(command, newest) {
  const runs = {};
  const invocation = /(?:^|[;&|\n])\s*(?:(?:&|Start-Process(?:\s+-FilePath)?|start)\s+)?(?:"([^"]*zorui\.exe)"|'([^']*zorui\.exe)'|([^\s"';&|]*zorui\.exe))(?=[\s;&|]|$)/gi;
  const comparable = (file) => process.platform === 'win32' ? file.toLowerCase() : file;
  for (const match of command.matchAll(invocation)) {
    const name = (match[1] || match[2] || match[3]).replaceAll('\\', '/');
    const possible = [input.cwd || root, root, path.join(root, 'native/zor-ui')].map((dir) => comparable(path.resolve(dir, name)));
    for (const key of Object.keys(artifactPaths)) {
      const build = artifact(key, newest);
      if (build && possible.includes(comparable(build.file))) runs[key] = { stamp: build.stamp, offset: match.index };
    }
  }
  return runs;
}

function packagedRelease(newest) {
  const release = artifact('public', newest);
  const staged = artifact('staged', newest);
  try {
    return release && staged && fileHash(release.file) === fileHash(staged.file);
  } catch {
    return false;
  }
}

const mode = process.argv[2];
if (mode === 'prompt') {
  // a subagent's notice isn't a new request: the work from the user's turn still has to be verified
  if (!NOTICE.test(input.prompt || '')) save({ start: source().fp, runs: {}, shipping: false, blocks: 0 });
} else if (mode === 'tool') {
  const s = load();
  if (!s) process.exit(0);
  const t = input.tool_input || {};
  const cmd = t.command || '';
  const shipping = PACKAGE.test(cmd) || PUBLISH.test(cmd);
  const logRead = LOG_READ.exec(cmd);
  const logFile = /(?:^|[\\/])zorui\.log$/i.test(t.file_path || '');
  const run = /zorui\.exe/i.test(cmd);
  if (shipping) s.shipping = true;
  if (run || logRead || logFile) {
    const { fp, newest } = source();
    const observed = run ? Object.entries(executableRuns(cmd, newest)) : [];
    if (observed.length) {
      s.runs ||= {};
      for (const [key, { stamp }] of observed) {
        s.runs[key] = { fp, stamp, at: Date.now() };
      }
    }
    if (logFile || (logRead && observed.every(([, attempt]) => logRead.index > attempt.offset))) {
      s.log = { fp, at: Date.now() };
    }
  }
  if (shipping || run || logRead || logFile) save(s);
} else if (mode === 'stop') {
  const s = load();
  if (!s) process.exit(0); // no turn start seen (the hook was just added): nothing to compare against
  const now = source();
  if (now.fp === s.start && !s.shipping) process.exit(0);
  const missing = [];
  const keys = s.shipping ? ['public', 'staged'] : ['dev', 'devRelease', 'release', 'public'];
  const builds = keys.map((key) => [key, artifact(key, now.newest)]).filter(([, build]) => build);
  if (s.shipping ? !packagedRelease(now.newest) : !builds.length) {
    missing.push(s.shipping
      ? 'Shipping requires a fresh public release build matching the packaged executable. Run scripts/build-release.ps1.'
      : 'Build a fresh local executable with `cargo build --profile dev --bin zorui` in native/zor-ui.');
  }
  const runs = builds.map(([key, build]) => {
    const run = s.runs?.[key];
    return run?.fp === now.fp && run.stamp === build.stamp ? run : null;
  }).filter(Boolean);
  if (!runs.length) {
    missing.push(s.shipping
      ? 'Exercise the changed feature using the public release or dist/app/zorui.exe by its explicit path.'
      : 'Exercise the changed feature using the fresh executable by its explicit path, for example target/debug/zorui.exe --bridge <stream> ... from native/zor-ui.');
  }
  if (!runs.some((run) => s.log?.fp === now.fp && s.log.at >= run.at)) {
    missing.push("Read zorui.log after running that executable and check the changed feature's log entries.");
  }
  if (!missing.length) process.exit(0);
  s.blocks = (s.blocks || 0) + 1;
  save(s);
  if (s.blocks > MAX_BLOCKS) {
    console.log(JSON.stringify({ systemMessage: `Verify gate: Claude stopped without verifying its code change. Still missing: ${missing.join(' ')}` }));
  } else {
    console.log(JSON.stringify({
      decision: 'block',
      reason: `Verify gate: you changed the app's code this turn but have not verified it in the real app ("tests pass" and "it compiles" don't count). ${missing.join(' ')} If it doesn't work, fix it and repeat. Then report what you ran and what you saw. If something truly can't be checked from here, say exactly what and why in your report.`,
    }));
  }
}
