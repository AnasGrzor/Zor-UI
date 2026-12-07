// Shared by the repository's Codex and Claude Code hooks.
const { spawnSync } = require('node:child_process');
const fs = require('node:fs');
const path = require('node:path');

const app = path.resolve(__dirname, '../native/zor-ui');
const args = ['build', '--profile', 'dev', '--bin', 'zorui'];
const command = `cargo ${args.join(' ')}`;

function run(input) {
  if (input.hook_event_name !== 'Stop' && input.hook_event_name !== 'SubagentStop') return;

  // Cargo checks the cache even when the turn changed no build inputs.
  const build = spawnSync('cargo', args, {
    cwd: app, encoding: 'utf8', windowsHide: true, timeout: 570_000, maxBuffer: 4 * 1024 * 1024,
  });
  if (build.status === 0) {
    return { systemMessage: `Build check passed: ${command}` };
  }

  const output = [build.error?.message, build.stdout, build.stderr].filter(Boolean).join('\n').trim();
  const reason = `The automatic dev build failed.\n${command}\n${output.slice(-6000)}`;
  // After a retry, report a persistent failure without keeping the agent in a loop.
  return input.stop_hook_active ? { systemMessage: reason } : { decision: 'block', reason };
}

try {
  const result = run(JSON.parse(fs.readFileSync(0, 'utf8')));
  if (result) console.log(JSON.stringify(result));
} catch (error) {
  console.log(JSON.stringify({ systemMessage: `The dev build hook could not run Cargo: ${error.message}` }));
}
