const { execFileSync } = require('node:child_process');
const { randomUUID } = require('node:crypto');
const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');
const assert = require('node:assert/strict');
const { test } = require('node:test');

function fixture(t) {
  const root = fs.mkdtempSync(path.join(os.tmpdir(), 'zor-verify-'));
  const tmp = path.join(root, 'tmp');
  const app = path.join(root, 'native/zor-ui');
  const session = randomUUID();
  t.after(() => fs.rmSync(root, { recursive: true, force: true }));
  fs.mkdirSync(tmp);
  execFileSync('git', ['init', '-q', root], { windowsHide: true });
  fs.writeFileSync(path.join(root, '.gitignore'), '/native/zor-ui/target/\n/dist/\n');

  const write = (relative, text, secondsAgo = 0) => {
    const file = path.join(root, relative);
    fs.mkdirSync(path.dirname(file), { recursive: true });
    fs.writeFileSync(file, text);
    const time = Date.now() / 1000 - secondsAgo;
    fs.utimesSync(file, time, time);
  };
  const invoke = (mode, tool_input = {}) => {
    const output = execFileSync(process.execPath, [path.join(__dirname, 'verify-gate.js'), mode], {
      cwd: app, windowsHide: true, encoding: 'utf8',
      env: { ...process.env, CLAUDE_PROJECT_DIR: root, TEMP: tmp, TMP: tmp, TMPDIR: tmp },
      input: JSON.stringify({ session_id: session, cwd: app, tool_input }),
    });
    return output.trim() ? JSON.parse(output) : null;
  };
  write('native/zor-ui/src/main.rs', 'original', 30);
  invoke('prompt');
  return {
    write,
    changeSource: () => write('native/zor-ui/src/main.rs', 'changed source', 15),
    command: (command) => invoke('tool', { command }),
    readLog: () => invoke('tool', { file_path: path.join(root, 'zorui.log') }),
    stop: () => invoke('stop'),
  };
}

test('accepts a dev run and log without an installed or shipping build', (t) => {
  const gate = fixture(t);
  gate.changeSource();
  gate.write('native/zor-ui/target/debug/zorui.exe', 'local exe');
  gate.command('Get-Content ../../scripts/build-release.ps1');
  gate.command('& ".\\target\\debug\\zorui.exe" --bridge nightlight status');
  gate.readLog();
  assert.equal(gate.stop(), null);
});

test('rejects a stale executable and a log read before the verified run', (t) => {
  const gate = fixture(t);
  gate.changeSource();
  gate.write('native/zor-ui/target/debug/zorui.exe', 'stale exe', 25);
  gate.command('./target/debug/zorui.exe --bridge nightlight status');
  assert.match(gate.stop().reason, /Build a fresh local executable/);
  gate.write('native/zor-ui/target/debug/zorui.exe', 'fresh exe');
  gate.command('Get-Content zorui.log; & ./target/debug/zorui.exe --bridge nightlight status');
  assert.match(gate.stop().reason, /Read zorui.log after running/);
  gate.readLog();
  assert.equal(gate.stop(), null);
  gate.write('native/zor-ui/target/debug/zorui.exe', 'rebuilt exe');
  assert.match(gate.stop().reason, /Exercise the changed feature/);
});

test('shipping requires an exercised public release identical to the packaged app', (t) => {
  const gate = fixture(t);
  gate.changeSource();
  gate.write('native/zor-ui/target/debug/zorui.exe', 'local exe');
  gate.command('./target/debug/zorui.exe --bridge nightlight status; Get-Content zorui.log');
  gate.command('powershell -ExecutionPolicy Bypass -File "../../scripts/build-release.ps1"');
  assert.match(gate.stop().reason, /Shipping requires a fresh public release build/);
  gate.write('native/zor-ui/target/public-release/release/zorui.exe', 'release exe');
  gate.write('dist/app/zorui.exe', 'wrong package');
  gate.command('../../dist/app/zorui.exe --bridge nightlight status');
  gate.readLog();
  assert.match(gate.stop().reason, /matching the packaged executable/);
  gate.write('dist/app/zorui.exe', 'release exe');
  gate.command('Start-Process -FilePath "../../dist/app/zorui.exe" -WindowStyle Hidden');
  gate.readLog();
  assert.equal(gate.stop(), null);
});

test('publishing requires shipping verification even without edits in that turn', (t) => {
  const gate = fixture(t);
  assert.equal(gate.stop(), null);
  gate.command('gh release upload v0.1.16 ../../dist/zorui-app.zip');
  assert.match(gate.stop().reason, /Shipping requires a fresh public release build/);
});
