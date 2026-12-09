const { execFileSync } = require('node:child_process');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');
const { test } = require('node:test');

test('Codex and Claude run the dev build on every agent and subagent stop', () => {
  for (const config of ['./hooks.json', '../.claude/settings.json']) {
    const { hooks } = require(config);
    for (const event of ['Stop', 'SubagentStop']) {
      const builds = hooks[event].flatMap((group) => group.hooks)
        .filter((hook) => hook.command.includes('/.codex/dev-build-hook.js'));
      assert.equal(builds.length, 1, `${config}: ${event}`);
    }
  }
});

test('builds from a nested cwd, reuses the artifact, and reports compile failures', (t) => {
  const root = fs.mkdtempSync(path.join(os.tmpdir(), 'zor-dev-hook-'));
  t.after(() => fs.rmSync(root, { recursive: true, force: true }));
  const app = path.join(root, 'native/zor-ui');
  const src = path.join(app, 'src');
  const main = path.join(src, 'main.rs');
  const hook = path.join(root, '.codex/dev-build-hook.js');
  const bin = path.join(app, 'target/debug', process.platform === 'win32' ? 'zorui.exe' : 'zorui');
  fs.mkdirSync(src, { recursive: true });
  fs.mkdirSync(path.dirname(hook));
  fs.copyFileSync(path.join(__dirname, 'dev-build-hook.js'), hook);
  fs.writeFileSync(path.join(app, 'Cargo.toml'),
    '[package]\nname = "zorui"\nversion = "0.0.0"\nedition = "2021"\n');
  fs.writeFileSync(main, 'fn main() { println!("dev build ran"); }');

  const env = { ...process.env, CARGO_NET_OFFLINE: 'true' };
  delete env.CARGO_TARGET_DIR;
  delete env.CARGO_BUILD_TARGET;
  const stop = (hook_event_name, stop_hook_active = false) => JSON.parse(execFileSync(process.execPath, [hook], {
    cwd: src, env, windowsHide: true, encoding: 'utf8',
    input: JSON.stringify({ hook_event_name, stop_hook_active }),
  }));
  assert.match(stop('Stop').systemMessage, /cargo build --profile dev --bin zorui/);
  assert.equal(execFileSync(bin, { windowsHide: true, encoding: 'utf8' }).trim(), 'dev build ran');
  const first = fs.statSync(bin).mtimeMs;
  assert.match(stop('SubagentStop').systemMessage, /Build check passed/);
  assert.equal(fs.statSync(bin).mtimeMs, first);
  fs.writeFileSync(main, 'fn main() { missing_function(); }');
  const error = stop('Stop');
  assert.equal(error.decision, 'block');
  assert.match(error.reason, /missing_function/);
  assert.match(stop('Stop', true).systemMessage, /missing_function/);
});
