// Downloads the two helper binaries T2Drive ships with and verifies them against pinned SHA-256
// hashes. They are not committed to the repository. Run with: npm run fetch:binaries
import { createHash } from 'node:crypto';
import { execFileSync } from 'node:child_process';
import { copyFileSync, existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { dirname, join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

const root = resolve(dirname(fileURLToPath(import.meta.url)), '..');
const tauriDir = join(root, 'src-tauri');

const RCLONE = {
  version: 'v1.76.1',
  sha256: 'dd427474e0cdb8bf1461c742340c893f153ec7bede92e5c1c80659248ec1dfa8',
};
const WINFSP = {
  url: 'https://github.com/winfsp/winfsp/releases/download/v2.2/winfsp-2.2.26323.msi',
  sha256: '36ce01f9eedbbe6842b7fb4bedc79d7d4f71983e8aceb6877b46a07b331c7e19',
};

async function download(url, expected) {
  const res = await fetch(url);
  if (!res.ok) throw new Error(`${url}: HTTP ${res.status}`);
  const data = Buffer.from(await res.arrayBuffer());
  const actual = createHash('sha256').update(data).digest('hex');
  if (actual !== expected) throw new Error(`${url}: checksum mismatch (expected ${expected}, got ${actual})`);
  return data;
}

async function fetchRclone() {
  // Tauri expects sidecars to carry the target triple in their file name.
  const target = join(tauriDir, 'binaries', 'rclone-x86_64-pc-windows-msvc.exe');
  if (existsSync(target)) return console.log('rclone: already present');
  const name = `rclone-${RCLONE.version}-windows-amd64`;
  const zip = await download(`https://downloads.rclone.org/${RCLONE.version}/${name}.zip`, RCLONE.sha256);
  const work = mkdtempSync(join(tmpdir(), 't2drive-'));
  try {
    const archive = join(work, 'rclone.zip');
    writeFileSync(archive, zip);
    const tar = join(process.env.SystemRoot ?? 'C:\\Windows', 'System32', 'tar.exe');
    execFileSync(tar, ['-xf', archive, '-C', work]);
    mkdirSync(dirname(target), { recursive: true });
    copyFileSync(join(work, name, 'rclone.exe'), target);
  } finally {
    rmSync(work, { recursive: true, force: true });
  }
  console.log(`rclone ${RCLONE.version}: ${readFileSync(target).length} bytes`);
}

async function fetchWinfsp() {
  const target = join(tauriDir, 'resources', 'winfsp.msi');
  if (existsSync(target)) return console.log('WinFsp: already present');
  const msi = await download(WINFSP.url, WINFSP.sha256);
  mkdirSync(dirname(target), { recursive: true });
  writeFileSync(target, msi);
  console.log(`WinFsp: ${msi.length} bytes`);
}

await Promise.all([fetchRclone(), fetchWinfsp()]);
