#!/usr/bin/env node
// Headless verification of the WOR desktop shell. Never creates a window:
// runs `wor-desktop --check-workspace` / `--check` which exercise the same
// embedded server + built UI + core paths used by the GUI, then exit.
import { spawnSync } from 'node:child_process';
import { mkdtempSync, rmSync, existsSync, mkdirSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join, resolve } from 'node:path';

const root = resolve(import.meta.dirname, '..');
const desktopBin = resolve(
  root,
  'target/debug',
  process.platform === 'win32' ? 'wor-desktop.exe' : 'wor-desktop'
);
const uiDir = resolve(root, 'apps/web/ui/build');

if (!existsSync(desktopBin)) {
  console.error(`Missing ${desktopBin}; run: cargo build -p wor-desktop`);
  process.exit(2);
}
if (!existsSync(join(uiDir, 'index.html'))) {
  console.error(`Missing ${uiDir}/index.html; run: npm run build in apps/web/ui`);
  process.exit(2);
}

const steps = [];
const check = (name, ok, detail = '') => {
  steps.push({ name, ok });
  console.log(`${ok ? 'PASS' : 'FAIL'}  ${name}${detail ? ` — ${detail}` : ''}`);
  if (!ok) throw new Error(`step failed: ${name}`);
};

const run = (args) => {
  const result = spawnSync(desktopBin, args, {
    cwd: root,
    encoding: 'utf8',
    env: { ...process.env, WOR_STATIC_DIR: '', WOR_CONFIG: '', WOR_DATA_DIR: '' }
  });
  return { status: result.status, stdout: (result.stdout || '').trim(), stderr: (result.stderr || '').trim() };
};

const dataDir = mkdtempSync(join(tmpdir(), 'wor-desktop-verify-'));
try {
  const ws = run(['--check-workspace', '--json', '--data-dir', dataDir, '--static-dir', uiDir]);
  let parsed = null;
  try {
    parsed = JSON.parse(ws.stdout);
  } catch {
    // reported below
  }
  check('desktop --check-workspace exits 0 without opening a window', ws.status === 0, ws.stderr.slice(0, 200));
  check(
    'desktop workspace report validates built UI + embedded API',
    Boolean(parsed?.ok) &&
      String(parsed?.workspace).includes('desktop workspace ready') &&
      String(parsed?.workspace).includes('4 backends') &&
      String(parsed?.workspace).includes(uiDir),
    parsed?.workspace
  );

  const core = run(['--check', '--json', '--data-dir', dataDir]);
  let coreJson = null;
  try {
    coreJson = JSON.parse(core.stdout);
  } catch {
    // reported below
  }
  check('desktop --check still validates core + agent headlessly', core.status === 0 && coreJson?.ok === true, coreJson?.summary);

  // Explicit static dir with a minimal UI is served without the repo build.
  const fakeUi = join(dataDir, 'fake-ui');
  mkdirSync(fakeUi, { recursive: true });
  writeFileSync(
    join(fakeUi, 'index.html'),
    '<!doctype html><html><head><script src="/_app/entry.js"></script></head><body></body></html>'
  );
  const custom = run(['--check-workspace', '--data-dir', dataDir, '--static-dir', fakeUi]);
  check(
    'desktop --static-dir serves a custom built UI directory',
    custom.status === 0 && custom.stdout.includes(fakeUi) && custom.stdout.includes('desktop workspace ready'),
    custom.stdout
  );

  console.log(`\nALL ${steps.length} DESKTOP HEADLESS CHECKS PASSED (no window opened)`);
} catch (err) {
  console.error('\nDESKTOP VERIFY FAILED:', err.message);
  process.exitCode = 1;
} finally {
  try {
    rmSync(dataDir, { recursive: true, force: true });
  } catch {
    // best effort cleanup
  }
}
