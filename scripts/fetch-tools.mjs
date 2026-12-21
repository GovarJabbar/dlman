#!/usr/bin/env node
/**
 * Download pinned, SHA-256-verified standalone dlman-yt-dlp, dlman-ffmpeg (GPLv3,
 * redistributable — no nonfree flags), and dlman-deno binaries into
 * apps/desktop/src-tauri/binaries/ with Tauri's <name>-<target-triple>[.exe] naming.
 *
 * Prefixing sidecars with `dlman-` prevents Linux .deb/.rpm packages from colliding
 * with system `/usr/bin/ffmpeg`, `/usr/bin/yt-dlp`, or `/usr/bin/deno`.
 */

import crypto from 'node:crypto';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { pipeline } from 'node:stream/promises';
import { Readable } from 'node:stream';
import { execFileSync } from 'node:child_process';
import { fileURLToPath } from 'node:url';

const __dirname = path.dirname(fileURLToPath(import.meta.url));
const BIN_DIR = path.resolve(__dirname, '../apps/desktop/src-tauri/binaries');
const YTDLP_RES_DIR = path.resolve(__dirname, '../apps/desktop/src-tauri/resources/yt-dlp');

const YTDLP_VERSION = '2026.12.12';
const DENO_VERSION = 'v2.9.9';
const BTBN_TAG = 'autobuild-2026-12-21-12-44';

const TARGETS = {
  'aarch64-apple-darwin': {
    ext: '',
    ytdlpDir: {
      url: `https://github.com/yt-dlp/yt-dlp/releases/download/${YTDLP_VERSION}/yt-dlp_macos.zip`,
      sha256: '29148ce37b511c90c7df1972b0c42746b20eef22dfc307224a1364ca3b5e1991',
      entry: 'yt-dlp_macos',
    },
    deno: {
      kind: 'zip',
      url: `https://github.com/denoland/deno/releases/download/${DENO_VERSION}/deno-aarch64-apple-darwin.zip`,
      sha256: '09a92f9c78ae8f6215631156dd5585f038aa81f9e20d185d6f8a7dcfe925e17f',
      inner: 'deno',
    },
    ffmpeg: {
      kind: 'zip',
      url: 'https://ffmpeg.martin-riedl.de/download/macos/arm64/1795207104_9.1/ffmpeg.zip',
      sha256: '1f66e9a690a7f1c9e60b012379f8869c11818d1797f45b21dbb2f2564ba61ae1',
      inner: 'ffmpeg',
    },
  },
  'x86_64-apple-darwin': {
    ext: '',
    ytdlpDir: {
      url: `https://github.com/yt-dlp/yt-dlp/releases/download/${YTDLP_VERSION}/yt-dlp_macos.zip`,
      sha256: '29148ce37b511c90c7df1972b0c42746b20eef22dfc307224a1364ca3b5e1991',
      entry: 'yt-dlp_macos',
    },
    deno: {
      kind: 'zip',
      url: `https://github.com/denoland/deno/releases/download/${DENO_VERSION}/deno-x86_64-apple-darwin.zip`,
      sha256: 'a9b39ef1fb1839eb3a5c37573f3967ce43be4ea0cc0592cacec7a924b2f9e6cb',
      inner: 'deno',
    },
    ffmpeg: {
      kind: 'zip',
      url: 'https://ffmpeg.martin-riedl.de/download/macos/amd64/1795212433_9.1/ffmpeg.zip',
      sha256: '35b3d82cccc2c1d644d49d15f5e57eb913a08ef68f798042c90eecec62c51f1e',
      inner: 'ffmpeg',
    },
  },
  'x86_64-pc-windows-msvc': {
    ext: '.exe',
    ytdlpDir: {
      url: `https://github.com/yt-dlp/yt-dlp/releases/download/${YTDLP_VERSION}/yt-dlp_win.zip`,
      sha256: '838224680e56894d2873fad6441c29a6f52641d96f7ecfd03dd3c799be53a9d7',
      entry: 'yt-dlp.exe',
    },
    deno: {
      kind: 'zip',
      url: `https://github.com/denoland/deno/releases/download/${DENO_VERSION}/deno-x86_64-pc-windows-msvc.zip`,
      sha256: 'efdeb5d780faba02b4af2dddaaae6b360c188f97f0e43774df56e0240b7aeade',
      inner: 'deno.exe',
    },
    ffmpeg: {
      kind: 'zip',
      url: `https://github.com/BtbN/FFmpeg-Builds/releases/download/${BTBN_TAG}/ffmpeg-n9.1-55-g7b14643730-win64-gpl-9.1.zip`,
      sha256: 'e67f89693c29e418e93a29d7416fbffedddf39192edb3c7550109ef4972c97f7',
      inner: 'ffmpeg.exe',
    },
  },
  'x86_64-unknown-linux-gnu': {
    ext: '',
    // On Linux, single-file yt-dlp_linux unpacks to RAM tmpfs quickly and avoids
    // 300+ Python `_internal/*.so` files that slow rpmbuild and break linuxdeploy AppImage.
    ytdlpSingle: {
      url: `https://github.com/yt-dlp/yt-dlp/releases/download/${YTDLP_VERSION}/yt-dlp_linux`,
      sha256: '57fb976d662123be366065e364f0f4a8924007c2988c7b1ca3b309201333cc7a',
      entry: 'yt-dlp_linux',
    },
    deno: {
      kind: 'zip',
      url: `https://github.com/denoland/deno/releases/download/${DENO_VERSION}/deno-x86_64-unknown-linux-gnu.zip`,
      sha256: '96d071a7efe3104f3aab665ea4cfd7be8268a9b0e1ecdb4648b0108da91dd909',
      inner: 'deno',
    },
    ffmpeg: {
      kind: 'tar.xz',
      url: `https://github.com/BtbN/FFmpeg-Builds/releases/download/${BTBN_TAG}/ffmpeg-n9.1-55-g7b14643730-linux64-gpl-9.1.tar.xz`,
      sha256: '5275b84d8a028681a927140c44e28d0d46fb9f2f15a9894bceb1daa074f1b211',
      inner: 'ffmpeg',
    },
  },
};

function detectHostTarget() {
  const { platform, arch } = process;
  if (platform === 'darwin' && arch === 'arm64') return 'aarch64-apple-darwin';
  if (platform === 'darwin' && arch === 'x64') return 'x86_64-apple-darwin';
  if (platform === 'win32' && arch === 'x64') return 'x86_64-pc-windows-msvc';
  if (platform === 'linux' && arch === 'x64') return 'x86_64-unknown-linux-gnu';
  throw new Error(`Unsupported host platform/arch: ${platform}/${arch}. Pass --target explicitly.`);
}

function sha256File(filePath) {
  const hash = crypto.createHash('sha256');
  const fd = fs.openSync(filePath, 'r');
  const buf = Buffer.allocUnsafe(1 << 20);
  try {
    let n;
    while ((n = fs.readSync(fd, buf, 0, buf.length, null)) > 0) {
      hash.update(buf.subarray(0, n));
    }
  } finally {
    fs.closeSync(fd);
  }
  return hash.digest('hex');
}

async function downloadVerified(url, expectedSha256, dest) {
  const headers = { 'User-Agent': 'dlman-build' };
  if (process.env.GITHUB_TOKEN && url.startsWith('https://github.com/')) {
    headers.Authorization = `Bearer ${process.env.GITHUB_TOKEN}`;
  }
  const res = await fetch(url, { headers, redirect: 'follow' });
  if (!res.ok || !res.body) {
    throw new Error(`Failed to download ${url}: HTTP ${res.status} ${res.statusText}`);
  }
  const tmp = `${dest}.part`;
  try {
    await pipeline(Readable.fromWeb(res.body), fs.createWriteStream(tmp));
    const got = sha256File(tmp);
    if (got.toLowerCase() !== expectedSha256.toLowerCase()) {
      throw new Error(`SHA-256 mismatch for ${url}\n  expected: ${expectedSha256}\n  got:      ${got}`);
    }
    fs.renameSync(tmp, dest);
  } catch (err) {
    fs.rmSync(tmp, { force: true });
    throw err;
  }
}

function findFileRecursive(dir, basename) {
  for (const entry of fs.readdirSync(dir, { withFileTypes: true })) {
    const full = path.join(dir, entry.name);
    if (entry.isDirectory()) {
      const hit = findFileRecursive(full, basename);
      if (hit) return hit;
    } else if (entry.name === basename) {
      return full;
    }
  }
  return null;
}

async function installSpec(spec, dest, ext) {
  if (spec.kind === 'raw') {
    await downloadVerified(spec.url, spec.sha256, dest);
  } else {
    const workDir = fs.mkdtempSync(path.join(os.tmpdir(), 'dlman-tool-'));
    const archive = path.join(workDir, spec.kind === 'tar.xz' ? 'archive.tar.xz' : 'archive.zip');
    try {
      await downloadVerified(spec.url, spec.sha256, archive);
      if (spec.kind === 'tar.xz') {
        execFileSync('tar', ['-xJf', archive, '-C', workDir], { stdio: 'inherit' });
      } else if (process.platform === 'win32') {
        // Windows 10/11 ships bsdtar (`tar.exe`) which extracts .zip cleanly without
        // PowerShell Expand-Archive .NET overload issues on Windows Server runners.
        execFileSync('tar', ['-xf', archive, '-C', workDir], { stdio: 'inherit' });
      } else {
        execFileSync('unzip', ['-oq', archive, '-d', workDir], { stdio: 'inherit' });
      }
      const found = findFileRecursive(workDir, spec.inner);
      if (!found) {
        throw new Error(`Expected ${spec.inner} inside ${spec.url}`);
      }
      const tmp = `${dest}.part`;
      fs.copyFileSync(found, tmp);
      fs.renameSync(tmp, dest);
    } finally {
      fs.rmSync(workDir, { recursive: true, force: true });
    }
  }
  if (!ext && process.platform !== 'win32') {
    fs.chmodSync(dest, 0o755);
  }
}

async function installOnedirYtdlp(spec, ext, force) {
  const entryPath = path.join(YTDLP_RES_DIR, spec.entry);
  const stampPath = path.join(YTDLP_RES_DIR, '.sha256.json');
  if (!force && fs.existsSync(entryPath) && fs.existsSync(stampPath)) {
    try {
      const stamp = JSON.parse(fs.readFileSync(stampPath, 'utf8'));
      if (
        stamp.sourceSha256 === spec.sha256 &&
        typeof stamp.entrySha256 === 'string' &&
        sha256File(entryPath) === stamp.entrySha256
      ) {
        if (!ext && process.platform !== 'win32') fs.chmodSync(entryPath, 0o755);
        console.log(`  [cached] resources/yt-dlp/${spec.entry} (onedir, entry sha256 verified)`);
        return;
      }
    } catch {
      // Re-extract cleanly
    }
  }

  console.log(`  [fetch]  resources/yt-dlp/${spec.entry} (fast onedir bundle)`);
  const workDir = fs.mkdtempSync(path.join(os.tmpdir(), 'dlman-ytdlp-'));
  const archive = path.join(workDir, 'yt-dlp.zip');
  const extractDir = path.join(workDir, 'extracted');
  fs.mkdirSync(extractDir, { recursive: true });
  try {
    await downloadVerified(spec.url, spec.sha256, archive);
    if (process.platform === 'win32') {
      execFileSync('tar', ['-xf', archive, '-C', extractDir], { stdio: 'inherit' });
    } else {
      execFileSync('unzip', ['-oq', archive, '-d', extractDir], { stdio: 'inherit' });
    }
    const foundEntry = findFileRecursive(extractDir, spec.entry);
    if (!foundEntry) {
      throw new Error(`Expected ${spec.entry} inside ${spec.url}`);
    }
    const bundleRoot = path.dirname(foundEntry);
    fs.rmSync(YTDLP_RES_DIR, { recursive: true, force: true });
    fs.mkdirSync(path.dirname(YTDLP_RES_DIR), { recursive: true });
    fs.cpSync(bundleRoot, YTDLP_RES_DIR, { recursive: true, verbatimSymlinks: true });
    if (!ext && process.platform !== 'win32') {
      fs.chmodSync(entryPath, 0o755);
    }
    const entrySha256 = sha256File(entryPath);
    fs.writeFileSync(
      stampPath,
      `${JSON.stringify({ sourceSha256: spec.sha256, entrySha256 }, null, 2)}\n`,
    );
    console.log(`  [ready]  resources/yt-dlp/${spec.entry} (onedir, sha256 verified)`);
  } finally {
    fs.rmSync(workDir, { recursive: true, force: true });
  }
}

async function installSingleYtdlpResource(spec, ext, force) {
  const entryPath = path.join(YTDLP_RES_DIR, spec.entry);
  const stampPath = path.join(YTDLP_RES_DIR, '.sha256.json');
  if (!force && fs.existsSync(entryPath) && fs.existsSync(stampPath)) {
    try {
      const stamp = JSON.parse(fs.readFileSync(stampPath, 'utf8'));
      if (
        stamp.sourceSha256 === spec.sha256 &&
        typeof stamp.entrySha256 === 'string' &&
        sha256File(entryPath) === stamp.entrySha256
      ) {
        if (!ext && process.platform !== 'win32') fs.chmodSync(entryPath, 0o755);
        console.log(`  [cached] resources/yt-dlp/${spec.entry} (sha256 verified)`);
        return;
      }
    } catch {
      // Re-download cleanly
    }
  }
  console.log(`  [fetch]  resources/yt-dlp/${spec.entry}`);
  fs.rmSync(YTDLP_RES_DIR, { recursive: true, force: true });
  fs.mkdirSync(YTDLP_RES_DIR, { recursive: true });
  await downloadVerified(spec.url, spec.sha256, entryPath);
  if (!ext && process.platform !== 'win32') {
    fs.chmodSync(entryPath, 0o755);
  }
  const entrySha256 = sha256File(entryPath);
  fs.writeFileSync(
    stampPath,
    `${JSON.stringify({ sourceSha256: spec.sha256, entrySha256 }, null, 2)}\n`,
  );
  console.log(`  [ready]  resources/yt-dlp/${spec.entry} (sha256 verified)`);
}

async function fetchTarget(target, force) {
  const cfg = TARGETS[target];
  if (!cfg) {
    throw new Error(`Unknown target "${target}". Valid targets: ${Object.keys(TARGETS).join(', ')}`);
  }

  fs.mkdirSync(BIN_DIR, { recursive: true });
  console.log(`\n==> Fetching pinned, SHA-256-verified tools for ${target}`);

  const tasks = [
    { name: 'dlman-ffmpeg', spec: cfg.ffmpeg },
    { name: 'dlman-deno', spec: cfg.deno },
  ];

  await Promise.all([
    cfg.ytdlpSingle
      ? installSingleYtdlpResource(cfg.ytdlpSingle, cfg.ext, force)
      : installOnedirYtdlp(cfg.ytdlpDir, cfg.ext, force),
    ...tasks.map(async ({ name, spec }) => {
      const dest = path.join(BIN_DIR, `${name}-${target}${cfg.ext}`);
      const stampPath = `${dest}.sha256.json`;
      let cacheHit = false;
      if (!force && fs.existsSync(dest) && fs.existsSync(stampPath)) {
        try {
          const stamp = JSON.parse(fs.readFileSync(stampPath, 'utf8'));
          if (
            stamp.sourceSha256 === spec.sha256 &&
            typeof stamp.binarySha256 === 'string' &&
            sha256File(dest) === stamp.binarySha256
          ) {
            cacheHit = true;
          }
        } catch {
          // Corrupted or legacy stamp — re-download cleanly
        }
      }
      if (cacheHit) {
        if (!cfg.ext && process.platform !== 'win32') fs.chmodSync(dest, 0o755);
        const mb = (fs.statSync(dest).size / 1048576).toFixed(1);
        console.log(`  [cached] ${path.basename(dest)} (${mb} MB, binary sha256 verified)`);
        return;
      }
      console.log(`  [fetch]  ${path.basename(dest)}`);
      await installSpec(spec, dest, cfg.ext);
      const binarySha256 = sha256File(dest);
      fs.writeFileSync(
        stampPath,
        `${JSON.stringify({ sourceSha256: spec.sha256, binarySha256 }, null, 2)}\n`,
      );
      const mb = (fs.statSync(dest).size / 1048576).toFixed(1);
      console.log(`  [ready]  ${path.basename(dest)} (${mb} MB, sha256 verified)`);
    }),
  ]);
}

async function main() {
  const args = process.argv.slice(2);
  let targetArg = null;
  let force = false;
  for (let i = 0; i < args.length; i++) {
    if (args[i] === '--target' && args[i + 1]) targetArg = args[++i];
    else if (args[i].startsWith('--target=')) targetArg = args[i].slice('--target='.length);
    else if (args[i] === '--force') force = true;
    else if (!args[i].startsWith('-')) targetArg = args[i];
  }
  const targets = targetArg === 'all' ? Object.keys(TARGETS) : [targetArg || detectHostTarget()];
  for (const t of targets) {
    await fetchTarget(t, force);
  }
}

main().catch((err) => {
  console.error(err.message || err);
  process.exit(1);
});
