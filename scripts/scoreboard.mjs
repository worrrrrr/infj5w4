#!/usr/bin/env node
// Objective progress scoreboard for WOR.
//
// Measures three independent axes instead of "number of features added":
//   1. Parity coverage of the tracked reference inventory (docs/FEATURES.md)
//      weighted Done=1, Partial=0.5, Not yet=0.
//   2. Verification depth: live headless checkers (workspace HTTP/API and
//      desktop UI via headless Edge CDP) + optional Rust gates (--full).
//   3. Quality gates: fmt / clippy -D warnings / svelte-check / build.
//
// Usage:
//   node scripts/scoreboard.mjs            # parity + headless checkers
//   node scripts/scoreboard.mjs --full     # + cargo test / fmt / clippy / svelte-check
//   node scripts/scoreboard.mjs --json     # machine-readable output
//   node scripts/scoreboard.mjs --write    # also update docs/SCORECARD.md
import { spawnSync } from 'node:child_process';
import { existsSync, readFileSync, readdirSync, writeFileSync } from 'node:fs';
import { resolve } from 'node:path';

const root = resolve(import.meta.dirname, '..');
const argv = new Set(process.argv.slice(2));
const asJson = argv.has('--json');
const full = argv.has('--full');
const writeDoc = argv.has('--write');

function run(command, args, options = {}) {
  const result = spawnSync(command, args, {
    cwd: options.cwd ?? root,
    encoding: 'utf8',
    shell: options.shell ?? false,
    timeout: options.timeout ?? 300_000
  });
  return {
    status: result.status,
    stdout: (result.stdout || '').trim(),
    stderr: (result.stderr || '').trim()
  };
}

/** Split a markdown table row on unescaped pipes. */
function splitRow(line) {
  const cells = [];
  let current = '';
  for (let i = 0; i < line.length; i += 1) {
    const ch = line[i];
    if (ch === '\\' && line[i + 1] === '|') {
      current += '|';
      i += 1;
      continue;
    }
    if (ch === '|') {
      cells.push(current);
      current = '';
    } else {
      current += ch;
    }
  }
  cells.push(current);
  return cells.map((cell) => cell.trim());
}

const featuresPath = resolve(root, 'docs/FEATURES.md');
const rows = [];
for (const line of readFileSync(featuresPath, 'utf8').split(/\r?\n/)) {
  if (!/^\|\s*\d+\s*\|/.test(line)) continue;
  const cells = splitRow(line);
  // | # | Feature | Implementation | Status | Verification |
  const id = Number(cells[1]);
  const feature = cells[2] || '';
  const status = cells[4] || '';
  let normalized = 'not_yet';
  if (/^done\b/i.test(status) && !/partial/i.test(status)) normalized = 'done';
  else if (/partial/i.test(status)) normalized = 'partial';
  rows.push({ id, feature: feature.slice(0, 70), status: normalized, rawStatus: status });
}
const counts = {
  done: rows.filter((row) => row.status === 'done').length,
  partial: rows.filter((row) => row.status === 'partial').length,
  not_yet: rows.filter((row) => row.status === 'not_yet').length,
  total: rows.length
};
const parity = counts.total === 0 ? 0 : ((counts.done + counts.partial * 0.5) / counts.total) * 100;

function parsePassCount(output, regex) {
  const match = output.match(regex);
  return match ? Number(match[1]) : null;
}

const workspace = run(process.execPath, ['scripts/verify-workspace.mjs']);
const workspacePassed = parsePassCount(workspace.stdout, /ALL (\d+) CHECKS PASSED/);
// Browser-driven headless scripts can occasionally race on startup; retry
// once before treating a failure as real.
const runHeadless = (script, regex) => {
  let result = run(process.execPath, [script]);
  let passed = parsePassCount(result.stdout, regex);
  for (let attempt = 0; attempt < 2 && (result.status !== 0 || passed === null); attempt += 1) {
    result = run(process.execPath, [script]);
    passed = parsePassCount(result.stdout, regex);
  }
  return { result, passed };
};
const desktopRun = runHeadless('scripts/verify-desktop.mjs', /ALL (\d+) DESKTOP HEADLESS CHECKS PASSED/);
const desktop = desktopRun.result;
const desktopPassed = desktopRun.passed;
const uatRun = runHeadless('scripts/verify-uat.mjs', /ALL (\d+) UAT STEPS PASSED/);
const uat = uatRun.result;
const uatPassed = uatRun.passed;

const gates = {};
if (full) {
  const runNpm = (script, cwd) =>
    process.platform === 'win32'
      ? run('cmd.exe', ['/d', '/s', '/c', `npm run ${script}`], { cwd })
      : run('npm', ['run', script], { cwd });
  const fmt = run('cargo', ['fmt', '--all', '--', '--check']);
  gates.fmt = fmt.status === 0;
  const clippy = run('cargo', ['clippy', '--workspace', '--all-targets', '--quiet', '--', '-D', 'warnings']);
  gates.clippy = clippy.status === 0;
  // A rare timing/lock hiccup under full-workspace parallelism gets one clean
  // retry; a genuine failure still fails the gate on the second run.
  let tests = run('cargo', ['test', '--workspace', '--no-fail-fast'], { timeout: 600_000 });
  if (tests.status !== 0) {
    const firstFailure = String(tests.stdout || '')
      .split(/\r?\n/)
      .filter((line) => /^test .* FAILED$|^---- .* stdout ----|panicked at/.test(line.trim()))
      .slice(0, 6)
      .join(' | ');
    tests = run('cargo', ['test', '--workspace', '--no-fail-fast'], { timeout: 600_000 });
    if (tests.status === 0 && firstFailure) {
      console.error(`note: cargo test passed on retry (first attempt: ${firstFailure})`);
    }
  }
  gates.rust_tests = tests.status === 0;
  let passed = 0;
  let failed = 0;
  for (const match of tests.stdout.matchAll(/test result: (?:ok|FAILED)\. (\d+) passed; (\d+) failed/g)) {
    passed += Number(match[1]);
    failed += Number(match[2]);
  }
  gates.rust_tests_passed = passed;
  gates.rust_tests_failed = failed;
  const check = runNpm('check', resolve(root, 'apps/web/ui'));
  gates.svelte_check = check.status === 0 && /0 errors and 0 warnings/.test(check.stdout);
  const build = runNpm('build', resolve(root, 'apps/web/ui'));
  gates.ui_build = build.status === 0;
}

const componentCount = (() => {
  const dir = resolve(root, 'apps/web/ui/src/lib/components');
  if (!existsSync(dir)) return 0;
  return readdirSync(dir).filter((file) => file.endsWith('.svelte')).length;
})();

const report = {
  generated_at: new Date().toISOString(),
  parity: {
    score_pct: Number(parity.toFixed(1)),
    counts,
    remaining: rows.filter((row) => row.status !== 'done').map((row) => ({ id: row.id, feature: row.feature, status: row.status }))
  },
  verification: {
    workspace_checks_passed: workspacePassed,
    workspace_ok: workspace.status === 0 && workspacePassed !== null,
    desktop_headless_checks_passed: desktopPassed,
    desktop_ok: desktop.status === 0 && desktopPassed !== null,
    uat_steps_passed: uatPassed,
    uat_ok: uat.status === 0 && uatPassed !== null,
    ui_components: componentCount
  },
  gates
};

function render(report) {
  const lines = [];
  lines.push(`WOR scoreboard (${report.generated_at})`);
  lines.push('');
  lines.push('1) Reference parity inventory (docs/FEATURES.md)');
  lines.push(`   score: ${report.parity.score_pct}%  (Done=${report.parity.counts.done}, Partial=${report.parity.counts.partial}, Not yet=${report.parity.counts.not_yet}, total=${report.parity.counts.total})`);
  if (report.parity.remaining.length > 0) {
    lines.push(`   remaining: ${report.parity.remaining.map((row) => `#${row.id} ${row.feature} [${row.status}]`).join('; ')}`);
  }
  lines.push('');
  lines.push('2) Headless verification depth');
  lines.push(`   workspace checks: ${report.verification.workspace_checks_passed ?? 'FAILED'} (${report.verification.workspace_ok ? 'pass' : 'fail'})`);
  lines.push(`   desktop headless UI checks: ${report.verification.desktop_headless_checks_passed ?? 'FAILED'} (${report.verification.desktop_ok ? 'pass' : 'fail'})`);
  lines.push(`   UAT journey steps: ${report.verification.uat_steps_passed ?? 'FAILED'} (${report.verification.uat_ok ? 'pass' : 'fail'})`);
  lines.push(`   UI components: ${report.verification.ui_components}`);
  if (Object.keys(report.gates).length > 0) {
    lines.push('');
    lines.push('3) Quality gates');
    for (const [key, value] of Object.entries(report.gates)) {
      lines.push(`   ${key}: ${value}`);
    }
  } else {
    lines.push('');
    lines.push('3) Quality gates: run with --full to include cargo fmt/clippy/test + svelte-check/build');
  }
  return lines.join('\n');
}

if (asJson) {
  console.log(JSON.stringify(report, null, 2));
} else {
  const text = render(report);
  console.log(text);
  if (writeDoc) {
    const doc = [
      '# WOR Scorecard',
      '',
      'Generated by `node scripts/scoreboard.mjs --full --write`. Parity is coverage of the *tracked* reference inventory in `docs/FEATURES.md` (Done=1, Partial=0.5, Not yet=0), not a claim of full parity with every package in the reference apps.',
      '',
      '```text',
      text,
      '```',
      ''
    ].join('\n');
    writeFileSync(resolve(root, 'docs/SCORECARD.md'), doc, 'utf8');
  }
}
process.exitCode =
  report.verification.workspace_ok && report.verification.desktop_ok && report.verification.uat_ok
    ? 0
    : 1;
