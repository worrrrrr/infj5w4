#!/usr/bin/env node
// Package the WOR desktop app into a portable bundle with per-file SHA-256
// checksums, a release manifest (update.json), and an optional zip archive.
//
// Usage:
//   node scripts/package-desktop.mjs [--profile=debug|release] [--out=dist]
//                                    [--skip-build] [--no-zip] [--channel=stable]
import { spawnSync } from 'node:child_process';
import { createHash } from 'node:crypto';
import {
  copyFileSync,
  cpSync,
  existsSync,
  mkdirSync,
  readFileSync,
  readdirSync,
  rmSync,
  statSync,
  writeFileSync
} from 'node:fs';
import { basename, dirname, join, relative, resolve } from 'node:path';

const root = resolve(import.meta.dirname, '..');
const args = process.argv.slice(2);
const option = (name, fallback) => {
  const prefix = `--${name}=`;
  const found = args.find((arg) => arg.startsWith(prefix));
  return found ? found.slice(prefix.length) : fallback;
};
const hasFlag = (name) => args.includes(`--${name}`);

const profile = option('profile', 'release');
if (!['debug', 'release'].includes(profile)) {
  console.error(`invalid --profile '${profile}' (expected debug or release)`);
  process.exit(2);
}
const outDir = resolve(root, option('out', 'dist'));
const channel = option('channel', 'stable');
const skipBuild = hasFlag('skip-build');
const noZip = hasFlag('no-zip');
const isWindows = process.platform === 'win32';
const binaryName = isWindows ? 'wor-desktop.exe' : 'wor-desktop';
const platformLabel = isWindows ? 'windows' : process.platform === 'darwin' ? 'macos' : 'linux';

const workspaceToml = readFileSync(join(root, 'Cargo.toml'), 'utf8');
const versionMatch = workspaceToml.match(/\[workspace\.package\][\s\S]*?version\s*=\s*"([^"]+)"/);
if (!versionMatch) {
  console.error('cannot read workspace version from Cargo.toml');
  process.exit(2);
}
const version = versionMatch[1];

function run(command, commandArgs, cwd, shell = false) {
  const result = spawnSync(command, commandArgs, { cwd, stdio: 'inherit', shell });
  if (result.status !== 0) {
    console.error(`command failed (${result.status}): ${command} ${commandArgs.join(' ')}`);
    process.exit(1);
  }
}

if (!skipBuild) {
  const npm = isWindows ? 'npm.cmd' : 'npm';
  run(npm, ['run', 'build'], join(root, 'apps/web/ui'), isWindows);
  const cargoArgs = ['build', '-p', 'wor-desktop'];
  if (profile === 'release') cargoArgs.push('--release');
  run('cargo', cargoArgs, root);
}

const binaryPath = join(root, 'target', profile, binaryName);
const uiBuildDir = join(root, 'apps/web/ui/build');
if (!existsSync(binaryPath)) {
  console.error(`missing binary: ${binaryPath} (build wor-desktop first or drop --skip-build)`);
  process.exit(1);
}
if (!existsSync(join(uiBuildDir, 'index.html'))) {
  console.error(`missing built UI at ${uiBuildDir} (run npm run build first or drop --skip-build)`);
  process.exit(1);
}

const bundleName = `wor-desktop-${version}-${platformLabel}-${process.arch}`;
const bundleDir = join(outDir, bundleName);
rmSync(bundleDir, { recursive: true, force: true });
mkdirSync(bundleDir, { recursive: true });

copyFileSync(binaryPath, join(bundleDir, binaryName));
cpSync(uiBuildDir, join(bundleDir, 'ui'), { recursive: true });
for (const extra of ['README.md', 'LICENSE']) {
  const source = join(root, extra);
  if (existsSync(source)) copyFileSync(source, join(bundleDir, extra));
}
if (isWindows) {
  writeFileSync(
    join(bundleDir, 'wor-desktop.cmd'),
    `@echo off\r\ncd /d "%~dp0"\r\n"${binaryName}" --static-dir "%~dp0ui" %*\r\n`
  );
} else {
  const launcher = join(bundleDir, 'wor-desktop.sh');
  writeFileSync(
    launcher,
    `#!/bin/sh\ncd "$(dirname "$0")"\nexec "./${binaryName}" --static-dir "$(pwd)/ui" "$@"\n`,
    { mode: 0o755 }
  );
}

function sha256File(path) {
  return createHash('sha256').update(readFileSync(path)).digest('hex');
}

function listFiles(dir) {
  const files = [];
  for (const entry of readdirSync(dir, { withFileTypes: true })) {
    const full = join(dir, entry.name);
    if (entry.isDirectory()) files.push(...listFiles(full));
    else files.push(full);
  }
  return files.sort();
}

const files = listFiles(bundleDir).map((full) => {
  const rel = relative(bundleDir, full).replace(/\\/g, '/');
  const stats = statSync(full);
  return { path: rel, size: stats.size, sha256: sha256File(full) };
});
const totalBytes = files.reduce((sum, file) => sum + file.size, 0);
const createdAt = new Date().toISOString();
const release = {
  name: bundleName,
  version,
  channel,
  target: `${platformLabel}-${process.arch}`,
  profile,
  created_at: createdAt,
  total_bytes: totalBytes,
  files
};
writeFileSync(join(bundleDir, 'release.json'), JSON.stringify(release, null, 2) + '\n');
writeFileSync(
  join(bundleDir, 'SHA256SUMS.txt'),
  files.map((file) => `${file.sha256}  ${file.path}`).join('\n') + '\n'
);

let zipPath = null;
let zipSha = null;
let zipSize = null;
if (!noZip) {
  zipPath = join(outDir, `${bundleName}.zip`);
  rmSync(zipPath, { force: true });
  if (isWindows) {
    // bsdtar (shipped with Windows 10+) creates a zip with `-a` by extension.
    run('tar.exe', ['-a', '-c', '-f', zipPath, '-C', outDir, bundleName], root);
  } else {
    run('zip', ['-qr', zipPath, bundleName], outDir);
  }
  zipSha = sha256File(zipPath);
  zipSize = statSync(zipPath).size;
}

const updateManifest = {
  version,
  channel,
  notes: `WOR ${version} desktop bundle (${platformLabel}-${process.arch}, ${profile})`,
  published_at: createdAt,
  ...(zipPath ? { url: basename(zipPath), sha256: zipSha, size: zipSize } : {})
};
const updateManifestPath = join(outDir, 'update.json');
writeFileSync(updateManifestPath, JSON.stringify(updateManifest, null, 2) + '\n');

console.log(`PACKAGE bundle=${bundleDir}`);
console.log(`PACKAGE version=${version} files=${files.length} bytes=${totalBytes}`);
if (zipPath) {
  console.log(`PACKAGE zip=${zipPath} bytes=${zipSize} sha256=${zipSha}`);
}
console.log(`PACKAGE update_manifest=${updateManifestPath}`);
