// Run: npx tsx src/lib/video-overlay.check.ts
import assert from 'node:assert/strict';
import { hideForFullscreen as hide } from './video-overlay';

const rect = (left: number, top: number, w: number, h: number) => ({ left, top, right: left + w, bottom: top + h });
const page = { fsEl: false, browserFullscreen: false, w: 1265, h: 700 };

assert.equal(hide(rect(100, 80, 800, 450), page), false, '16:9 on normal page');
assert.equal(hide(rect(0, 0, 400, 711), { ...page, w: 400 }), false, 'vertical video fills small window');
assert.equal(hide(rect(0, -400, 1265, 1400), page), false, 'oversized video, zoom/scroll');
assert.equal(hide(rect(0, 0, 1905, 1080), { fsEl: false, browserFullscreen: true, w: 1905, h: 1080 }), true, 'F11 + stretched player, scrollbar excluded');
assert.equal(hide(rect(100, 80, 800, 450), { ...page, browserFullscreen: true }), false, 'F11, normal player');
assert.equal(hide(rect(100, 80, 800, 450), { ...page, fsEl: true }), true, 'Fullscreen API');
console.log('ok');
