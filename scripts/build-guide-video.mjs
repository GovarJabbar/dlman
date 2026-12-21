#!/usr/bin/env node
/**
 * Render the offline 1280x720 H.264 extension-setup walkthrough video into
 * apps/desktop/public/guides/extension-setup.mp4 using headless Chrome + ffmpeg.
 */

import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { execFileSync } from 'node:child_process';
import { fileURLToPath } from 'node:url';

const __dirname = path.dirname(fileURLToPath(import.meta.url));
const ROOT = path.resolve(__dirname, '..');
const OUT_MP4 = path.join(ROOT, 'apps/desktop/public/guides/extension-setup.mp4');

const CHROME = '/Applications/Google Chrome.app/Contents/MacOS/Google Chrome';
const FFMPEG = fs.existsSync('/Applications/DLMan.app/Contents/MacOS/ffmpeg')
  ? '/Applications/DLMan.app/Contents/MacOS/ffmpeg'
  : 'ffmpeg';

const SLIDES = [
  {
    badge: 'STEP 1 OF 4 · CHROME / EDGE / BRAVE',
    accent: '#3b82f6',
    title: 'Install DLMan in Chrome',
    subtitle: 'Included locally inside DLMan — no Chrome Web Store required',
    steps: [
      ['1', 'In DLMan Settings → Browser Extensions, click', 'Open Folder'],
      ['2', 'Open a new tab and paste', 'chrome://extensions'],
      ['3', 'Toggle top-right switch:', 'Developer mode ON'],
      ['4', 'Click Load unpacked and pick', 'DLMan-Extension-Chrome'],
    ],
    cardTitle: 'chrome://extensions',
    cardBody: `
      <div class="bar">
        <span class="pill blue">Load unpacked</span>
        <span class="pill">Pack extension</span>
        <span class="spacer"></span>
        <span class="dev">Developer mode <span class="toggle on"><span></span></span></span>
      </div>
      <div class="ext-card">
        <div class="ext-ico blue">↓</div>
        <div>
          <div class="ext-name">DLMan - Download Manager <span class="ver">1.9.2</span></div>
          <div class="ext-sub">4K/8K YouTube, Facebook, TikTok &amp; multi-segment downloads</div>
        </div>
        <span class="toggle on"><span></span></span>
      </div>`,
  },
  {
    badge: 'STEP 2 OF 4 · MOZILLA FIREFOX',
    accent: '#f97316',
    title: 'Install DLMan in Firefox',
    subtitle: 'Unpacked folder + .xpi package bundled in DLMan',
    steps: [
      ['1', 'In DLMan Settings → Firefox, click', 'Open Folder'],
      ['2', 'Paste into Firefox address bar:', 'about:debugging#/runtime/this-firefox'],
      ['3', 'Click Load Temporary Add-on… and pick', 'manifest.json'],
      ['4', 'Developer/ESR permanent install: drag', 'dlman-firefox.xpi'],
    ],
    cardTitle: 'about:debugging#/runtime/this-firefox',
    cardBody: `
      <div class="bar">
        <span class="pill orange">Load Temporary Add-on…</span>
        <span class="spacer"></span>
        <span class="muted">DLMan-Extension-Firefox / manifest.json</span>
      </div>
      <div class="ext-card">
        <div class="ext-ico orange">↓</div>
        <div>
          <div class="ext-name">DLMan - Download Manager <span class="ver">MV2</span></div>
          <div class="ext-sub">Connected to localhost:7899 · Ready on YouTube, Facebook, TikTok</div>
        </div>
        <span class="pill green">Active</span>
      </div>`,
  },
  {
    badge: 'STEP 3 OF 4 · SAFARI (MACOS)',
    accent: '#0ea5e9',
    title: 'Enable DLMan in Safari',
    subtitle: 'Native macOS Safari Web Extension built right into the bundle',
    steps: [
      ['1', 'In DLMan Settings → Safari, click', 'Enable in Safari'],
      ['2', 'Safari → Settings → Advanced → check', 'Show features for web developers'],
      ['3', 'Menu bar: Develop → check', 'Allow Unsigned Extensions'],
      ['4', 'Safari → Settings → Extensions → tick', 'DLMan - Download Manager'],
    ],
    cardTitle: 'Safari → Settings → Extensions',
    cardBody: `
      <div class="bar">
        <span class="pill sky">Develop → Allow Unsigned Extensions ✓</span>
        <span class="spacer"></span>
        <span class="muted">~/Applications/DLMan for Safari.app</span>
      </div>
      <div class="ext-card">
        <div class="ext-ico sky">✓</div>
        <div>
          <div class="ext-name">DLMan - Download Manager</div>
          <div class="ext-sub">Permissions: Always Allow on Every Website · Localhost enabled</div>
        </div>
        <span class="pill green">Enabled</span>
      </div>`,
  },
  {
    badge: 'STEP 4 OF 4 · READY TO DOWNLOAD',
    accent: '#22c55e',
    title: 'Download 4K / 8K + Premiere-Ready MP4',
    subtitle: 'Click any row for native speed, or → MP4 for instant H.264 conversion',
    steps: [
      ['1', 'Open any YouTube, Facebook, or TikTok video and click', 'Download this video'],
      ['2', 'Pick 8K / 4K / 2K / 1080p in native', 'WEBM (VP9) or MP4'],
      ['3', 'Need Adobe Premiere / Final Cut compatibility? Click', '→ MP4'],
      ['4', 'Hardware-accelerated H.264 + AAC conversion runs automatically', 'Done!'],
    ],
    cardTitle: 'YouTube · Select Quality',
    cardBody: `
      <div class="menu">
        <div class="row hi"><span>2160p60 (4K) · VP9 · WEBM</span><span class="r"><span class="sz">496.8 MB</span><span class="mp4">→ MP4</span></span></div>
        <div class="row"><span>1440p60 (2K) · VP9 · WEBM</span><span class="r"><span class="sz">188.7 MB</span><span class="mp4">→ MP4</span></span></div>
        <div class="row"><span>1080p60 · H.264 · MP4</span><span class="r"><span class="sz">89.9 MB</span></span></div>
        <div class="row"><span>Audio only · M4A</span><span class="r"><span class="sz">7.0 MB</span></span></div>
      </div>`,
  },
];

function renderHtml(s) {
  return `<!doctype html>
<html>
<head>
<meta charset="utf-8" />
<style>
  *{box-sizing:border-box;margin:0;padding:0}
  body{width:1280px;height:720px;background:radial-gradient(circle at 18% 12%, #172554 0%, #0b0f19 55%, #07090f 100%);color:#f8fafc;font-family:-apple-system,BlinkMacSystemFont,"SF Pro Display","Segoe UI",Roboto,sans-serif;padding:56px 64px;display:flex;flex-direction:column;justify-content:space-between;overflow:hidden}
  .top{display:flex;align-items:center;justify-content:space-between}
  .badge{display:inline-flex;align-items:center;gap:8px;padding:7px 14px;border-radius:999px;font-size:13px;font-weight:700;letter-spacing:.08em;background:rgba(255,255,255,.07);border:1px solid rgba(255,255,255,.12);color:${s.accent}}
  .brand{font-size:16px;font-weight:700;color:#94a3b8;display:flex;align-items:center;gap:10px}
  .brand-dot{width:28px;height:28px;border-radius:7px;background:linear-gradient(135deg,#3b82f6,#2563eb);display:inline-flex;align-items:center;justify-content:center;color:#fff;font-size:15px}
  h1{font-size:44px;font-weight:800;letter-spacing:-.025em;margin-top:18px;line-height:1.12}
  .sub{font-size:19px;color:#94a3b8;margin-top:8px}
  .grid{display:grid;grid-template-columns:1.05fr .95fr;gap:36px;align-items:center;margin-top:26px;flex:1}
  .steps{display:flex;flex-direction:column;gap:14px}
  .step{display:flex;align-items:center;gap:14px;background:rgba(255,255,255,.04);border:1px solid rgba(255,255,255,.08);border-radius:14px;padding:15px 18px}
  .num{width:32px;height:32px;border-radius:9px;background:${s.accent};color:#fff;font-weight:800;font-size:15px;display:flex;align-items:center;justify-content:center;flex-shrink:0}
  .stxt{font-size:17px;color:#cbd5e1;line-height:1.35}
  .stxt strong{color:#fff;background:rgba(255,255,255,.1);padding:2px 8px;border-radius:6px;font-weight:700;margin-left:4px;white-space:nowrap}
  .win{background:#111827;border:1px solid rgba(255,255,255,.14);border-radius:18px;overflow:hidden;box-shadow:0 24px 60px rgba(0,0,0,.55)}
  .win-hdr{background:#1e293b;padding:12px 16px;display:flex;align-items:center;gap:8px;border-bottom:1px solid rgba(255,255,255,.08)}
  .dot{width:11px;height:11px;border-radius:50%;background:#475569}
  .dot.r{background:#ef4444}.dot.y{background:#eab308}.dot.g{background:#22c55e}
  .win-url{margin-left:10px;background:#0f172a;color:#cbd5e1;font-size:13px;padding:5px 12px;border-radius:7px;font-family:ui-monospace,SFMono-Regular,Menlo,monospace}
  .win-body{padding:22px}
  .bar{display:flex;align-items:center;gap:10px;margin-bottom:18px;flex-wrap:wrap}
  .spacer{flex:1}
  .pill{padding:7px 13px;border-radius:8px;font-size:13px;font-weight:700;background:#1e293b;color:#e2e8f0;border:1px solid rgba(255,255,255,.1)}
  .pill.blue{background:#2563eb;color:#fff;border-color:#60a5fa}
  .pill.orange{background:#ea580c;color:#fff;border-color:#fb923c}
  .pill.sky{background:#0284c7;color:#fff;border-color:#38bdf8}
  .pill.green{background:rgba(34,197,94,.2);color:#4ade80;border-color:rgba(34,197,94,.4)}
  .dev{display:inline-flex;align-items:center;gap:8px;font-size:13px;color:#cbd5e1;font-weight:600}
  .toggle{width:38px;height:22px;border-radius:999px;background:#334155;display:inline-flex;align-items:center;padding:3px}
  .toggle.on{background:#2563eb;justify-content:flex-end}
  .toggle span{width:16px;height:16px;border-radius:50%;background:#fff}
  .ext-card{display:flex;align-items:center;gap:14px;background:#0f172a;border:1px solid rgba(255,255,255,.1);border-radius:14px;padding:16px}
  .ext-ico{width:46px;height:46px;border-radius:12px;display:flex;align-items:center;justify-content:center;font-size:22px;font-weight:800;color:#fff;flex-shrink:0}
  .ext-ico.blue{background:linear-gradient(135deg,#3b82f6,#2563eb)}
  .ext-ico.orange{background:linear-gradient(135deg,#f97316,#dc2626)}
  .ext-ico.sky{background:linear-gradient(135deg,#0ea5e9,#2563eb)}
  .ext-name{font-size:16px;font-weight:700;color:#fff}
  .ver{font-size:12px;color:#64748b;font-weight:600;margin-left:6px}
  .ext-sub{font-size:13px;color:#94a3b8;margin-top:4px}
  .muted{font-size:12px;color:#94a3b8;font-family:ui-monospace,SFMono-Regular,Menlo,monospace}
  .menu{display:flex;flex-direction:column;gap:8px}
  .row{display:flex;align-items:center;justify-content:space-between;padding:12px 14px;border-radius:10px;background:#0f172a;border:1px solid rgba(255,255,255,.07);font-size:15px;font-weight:600}
  .row.hi{background:rgba(37,99,235,.22);border-color:rgba(96,165,250,.5)}
  .r{display:inline-flex;align-items:center;gap:10px}
  .sz{font-size:13px;color:#94a3b8;font-weight:500}
  .mp4{padding:4px 10px;border-radius:6px;background:#2563eb;color:#fff;font-size:12px;font-weight:800;border:1px solid #60a5fa}
</style>
</head>
<body>
  <div>
    <div class="top">
      <span class="badge">${s.badge}</span>
      <span class="brand"><span class="brand-dot">↓</span> DLMan All-in-One Setup</span>
    </div>
    <h1>${s.title}</h1>
    <div class="sub">${s.subtitle}</div>
  </div>
  <div class="grid">
    <div class="steps">
      ${s.steps.map(([n, t, b]) => `<div class="step"><div class="num">${n}</div><div class="stxt">${t}<strong>${b}</strong></div></div>`).join('')}
    </div>
    <div class="win">
      <div class="win-hdr"><span class="dot r"></span><span class="dot y"></span><span class="dot g"></span><span class="win-url">${s.cardTitle}</span></div>
      <div class="win-body">${s.cardBody}</div>
    </div>
  </div>
</body>
</html>`;
}

const workDir = fs.mkdtempSync(path.join(os.tmpdir(), 'dlman-guide-'));
try {
  const pngs = [];
  for (let i = 0; i < SLIDES.length; i++) {
    const htmlPath = path.join(workDir, `slide-${i}.html`);
    const pngPath = path.join(workDir, `slide-${i}.png`);
    fs.writeFileSync(htmlPath, renderHtml(SLIDES[i]));
    execFileSync(
      CHROME,
      [
        '--headless=new',
        '--disable-gpu',
        '--hide-scrollbars',
        '--window-size=1280,720',
        `--screenshot=${pngPath}`,
        `file://${htmlPath}`,
      ],
      { stdio: 'ignore' },
    );
    pngs.push(pngPath);
  }

  fs.mkdirSync(path.dirname(OUT_MP4), { recursive: true });
  // Stitch 4 slides (6s each with 0.5s smooth crossfades = 22.5s total) into H.264 MP4
  const args = ['-y'];
  for (const p of pngs) {
    args.push('-loop', '1', '-t', '6', '-i', p);
  }
  const filter = [
    '[0:v][1:v]xfade=transition=fade:duration=0.5:offset=5.5[v01]',
    '[v01][2:v]xfade=transition=fade:duration=0.5:offset=11.0[v02]',
    '[v02][3:v]xfade=transition=fade:duration=0.5:offset=16.5,format=yuv420p[v]',
  ].join(';');
  args.push(
    '-filter_complex', filter,
    '-map', '[v]',
    '-r', '30',
    '-c:v', 'libx264',
    '-crf', '22',
    '-preset', 'medium',
    '-movflags', '+faststart',
    OUT_MP4,
  );
  execFileSync(FFMPEG, args, { stdio: 'inherit' });
  const kb = (fs.statSync(OUT_MP4).size / 1024).toFixed(1);
  console.log(`Built ${OUT_MP4} (${kb} KB)`);
} finally {
  fs.rmSync(workDir, { recursive: true, force: true });
}
