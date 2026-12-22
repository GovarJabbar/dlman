#!/usr/bin/env node
/**
 * Build Chrome (MV3), Firefox (MV2 + .xpi), and (on macOS with Xcode) Safari
 * Web Extension (`DLMan for Safari.app`) and stage them into
 * apps/desktop/src-tauri/resources/extensions/{chrome,firefox,safari} so Tauri
 * bundles them inside the desktop installers for offline local installation.
 */

import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { execFileSync, execSync } from 'node:child_process';
import { fileURLToPath } from 'node:url';

const __dirname = path.dirname(fileURLToPath(import.meta.url));
const ROOT = path.resolve(__dirname, '..');
const EXT_DIST = path.join(ROOT, 'apps/extension/dist');
const STAGE_DIR = path.join(ROOT, 'apps/desktop/src-tauri/resources/extensions');

function copyDir(src, dst) {
  fs.rmSync(dst, { recursive: true, force: true });
  fs.mkdirSync(dst, { recursive: true });
  fs.cpSync(src, dst, { recursive: true });
}

function commandExists(cmd, args = ['--version']) {
  try {
    execFileSync(cmd, args, { stdio: 'ignore' });
    return true;
  } catch {
    return false;
  }
}

function buildSafariExtension(chromeDistDir, safariStageDir) {
  if (process.platform !== 'darwin') {
    console.log('  [skip]   safari (macOS only)');
    return;
  }
  if (!commandExists('xcrun', ['--find', 'safari-web-extension-converter'])) {
    console.log('  [skip]   safari (Xcode safari-web-extension-converter not installed)');
    return;
  }

  console.log('==> Building Safari Web Extension (DLMan for Safari.app)...');
  const workDir = fs.mkdtempSync(path.join(os.tmpdir(), 'dlman-safari-'));
  try {
    // Create a clean Safari-tuned copy of the MV3 extension (strip Chrome-only permissions
    // that Safari warns about while keeping full YouTube/Facebook/TikTok + localhost support).
    const safariExtSrc = path.join(workDir, 'web-ext');
    copyDir(chromeDistDir, safariExtSrc);
    const manifestPath = path.join(safariExtSrc, 'manifest.json');
    const manifest = JSON.parse(fs.readFileSync(manifestPath, 'utf8'));
    delete manifest.browser_specific_settings;
    // Keep permissions Safari supports; drop Chrome-only ones so Safari imports cleanly.
    if (Array.isArray(manifest.permissions)) {
      manifest.permissions = manifest.permissions.filter(
        (p) => !['downloads', 'notifications', 'clipboardRead'].includes(p),
      );
    }
    fs.writeFileSync(manifestPath, JSON.stringify(manifest, null, 2));

    const projRoot = path.join(workDir, 'xcode');
    fs.mkdirSync(projRoot, { recursive: true });
    execFileSync(
      'xcrun',
      [
        'safari-web-extension-converter',
        safariExtSrc,
        '--project-location',
        projRoot,
        '--app-name',
        'DLMan for Safari',
        '--bundle-identifier',
        'com.dlman.DLMan-for-Safari',
        '--macos-only',
        '--swift',
        '--copy-resources',
        '--no-open',
        '--no-prompt',
        '--force',
      ],
      { stdio: 'inherit' },
    );

    const appProjDir = path.join(projRoot, 'DLMan for Safari');
    const xcodeproj = path.join(appProjDir, 'DLMan for Safari.xcodeproj');

    // Ensure the sandboxed Safari extension can connect to DLMan desktop on http://localhost:7899
    // by adding com.apple.security.network.client = true via PlistBuddy (handles <dict/> cleanly).
    const walkEntitlements = (dir) => {
      for (const entry of fs.readdirSync(dir, { withFileTypes: true })) {
        const full = path.join(dir, entry.name);
        if (entry.isDirectory()) walkEntitlements(full);
        else if (entry.name.endsWith('.entitlements')) {
          try {
            execFileSync('/usr/libexec/PlistBuddy', [
              '-c',
              'Set :com.apple.security.network.client true',
              full,
            ], { stdio: 'ignore' });
          } catch {
            execFileSync('/usr/libexec/PlistBuddy', [
              '-c',
              'Add :com.apple.security.network.client bool true',
              full,
            ], { stdio: 'ignore' });
          }
        }
      }
    };
    walkEntitlements(appProjDir);

    // Default to ad-hoc signing so builds never hang on a macOS keychain prompt.
    // Pass SAFARI_SIGN_IDENTITY="Developer ID Application: ..." for notarized releases.
    const customIdentity = process.env.SAFARI_SIGN_IDENTITY?.trim();
    const signArgs = customIdentity
      ? [`CODE_SIGN_IDENTITY=${customIdentity}`, 'CODE_SIGN_STYLE=Manual']
      : ['CODE_SIGN_IDENTITY=-', 'CODE_SIGNING_REQUIRED=NO', 'CODE_SIGNING_ALLOWED=YES'];
    console.log(
      customIdentity
        ? `  [sign]   Using SAFARI_SIGN_IDENTITY: ${customIdentity}`
        : '  [sign]   Using ad-hoc signing (enable Develop -> Allow Unsigned Extensions in Safari)',
    );

    const derived = path.join(workDir, 'DerivedData');
    execFileSync(
      'xcodebuild',
      [
        '-project',
        xcodeproj,
        '-scheme',
        'DLMan for Safari',
        '-configuration',
        'Release',
        '-derivedDataPath',
        derived,
        '-quiet',
        'ARCHS=arm64 x86_64',
        'ONLY_ACTIVE_ARCH=NO',
        'MACOSX_DEPLOYMENT_TARGET=12.0',
        'ENABLE_OUTGOING_NETWORK_CONNECTIONS=YES',
        ...signArgs,
        'build',
      ],
      { stdio: 'inherit' },
    );

    const builtApp = path.join(derived, 'Build/Products/Release/DLMan for Safari.app');
    if (!fs.existsSync(builtApp)) {
      throw new Error(`Expected built Safari app at ${builtApp}`);
    }

    fs.rmSync(safariStageDir, { recursive: true, force: true });
    fs.mkdirSync(safariStageDir, { recursive: true });
    // Use ditto on macOS to preserve code signatures, symlinks, and extended attributes.
    execFileSync('ditto', [builtApp, path.join(safariStageDir, 'DLMan for Safari.app')], {
      stdio: 'inherit',
    });
    console.log(`  [staged] safari -> ${path.join(safariStageDir, 'DLMan for Safari.app')}`);
  } finally {
    fs.rmSync(workDir, { recursive: true, force: true });
  }
}

// Keep the bundled extension version aligned with the desktop app's tauri.conf.json version
// so the extension can detect desktop updates and auto-reload / prompt the user accurately.
const tauriConfPath = path.join(ROOT, 'apps/desktop/src-tauri/tauri.conf.json');
const wxtConfPath = path.join(ROOT, 'apps/extension/wxt.config.ts');
if (fs.existsSync(tauriConfPath) && fs.existsSync(wxtConfPath)) {
  const appVersion = JSON.parse(fs.readFileSync(tauriConfPath, 'utf8')).version;
  if (appVersion) {
    const wxtSrc = fs.readFileSync(wxtConfPath, 'utf8');
    const updatedWxt = wxtSrc.replace(/version:\s*'[^']*'/, `version: '${appVersion}'`);
    if (updatedWxt !== wxtSrc) {
      fs.writeFileSync(wxtConfPath, updatedWxt);
      console.log(`==> Synced extension manifest version to ${appVersion}`);
    }
  }
}

console.log('==> Building browser extensions (Chrome + Firefox)...');
execSync('pnpm --filter @dlman/extension build:all', { cwd: ROOT, stdio: 'inherit' });
execSync('pnpm --filter @dlman/extension zip:firefox', { cwd: ROOT, stdio: 'inherit' });

const chromeSrc = path.join(EXT_DIST, 'chrome-mv3');
const firefoxSrc = path.join(EXT_DIST, 'firefox-mv2');

if (!fs.existsSync(path.join(chromeSrc, 'manifest.json'))) {
  throw new Error(`Expected built Chrome extension at ${chromeSrc}`);
}
if (!fs.existsSync(path.join(firefoxSrc, 'manifest.json'))) {
  throw new Error(`Expected built Firefox extension at ${firefoxSrc}`);
}

const chromeDst = path.join(STAGE_DIR, 'chrome');
const firefoxDst = path.join(STAGE_DIR, 'firefox');
copyDir(chromeSrc, chromeDst);
console.log(`  [staged] chrome -> ${chromeDst}`);

copyDir(firefoxSrc, firefoxDst);
// Also include an installable .xpi alongside the unpacked Firefox folder.
const firefoxZip = fs
  .readdirSync(EXT_DIST)
  .find((f) => f.endsWith('-firefox.zip') || f === 'firefox-mv2.zip');
if (firefoxZip) {
  fs.copyFileSync(path.join(EXT_DIST, firefoxZip), path.join(firefoxDst, 'dlman-firefox.xpi'));
  console.log(`  [staged] firefox (+ dlman-firefox.xpi) -> ${firefoxDst}`);
} else {
  console.log(`  [staged] firefox -> ${firefoxDst}`);
}

buildSafariExtension(chromeSrc, path.join(STAGE_DIR, 'safari'));
