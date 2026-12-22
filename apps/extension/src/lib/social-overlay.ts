/**
 * IDM-style "Download this video" button for YouTube, Facebook and TikTok.
 *
 * These sites play through MediaSource (blob: URLs), so the generic detector
 * finds nothing useful. Instead the page link goes to DLMan desktop, which
 * resolves the real files (YouTube InnerTube player API, Facebook/TikTok page
 * JSON) and downloads the chosen quality — YouTube HD video + audio joined
 * with ffmpeg. The button reuses the generic overlay's look.
 */

import { shadowCSS, logoSvg, chevSvg, fmtSize, inFullscreen } from './video-overlay';

const SOCIAL_HOSTS = /(^|\.)(youtube\.com|facebook\.com|tiktok\.com)$/i;

interface SocialFormat {
  id: string;
  label: string;
  size?: number | null;
  primary?: boolean;
  can_convert_mp4?: boolean;
  convert_label?: string;
}

type Resolved = { success: true; video: { site: string; title: string; formats: SocialFormat[] } } | { success: false; error: string };

export function isSocialSite(host: string): boolean {
  return SOCIAL_HOSTS.test(host);
}

/** The page link of the video currently on screen, or null (feed, channel, search). */
function currentVideoLink(video: HTMLVideoElement | null): string | null {
  const { hostname, pathname, href } = location;
  if (/youtube\.com$/i.test(hostname)) {
    if (pathname === '/watch' && new URLSearchParams(location.search).get('v')) {
      return `https://www.youtube.com/watch?v=${new URLSearchParams(location.search).get('v')}`;
    }
    const m = pathname.match(/^\/shorts\/([\w-]{11})/);
    return m ? `https://www.youtube.com/shorts/${m[1]}` : null;
  }
  if (/tiktok\.com$/i.test(hostname)) {
    if (/\/video\/\d{15,}/.test(pathname)) return href.split('?')[0];
    // Feed, For You, a profile's player popup: the URL isn't the video's, but its
    // player box is "xgwrapper-0-<video id>".
    const id = video?.closest('[id^="xgwrapper-"]')?.id.match(/(\d{15,})$/)?.[1];
    if (!id) return null;
    // The author's handle from the same post (TikTok serves "/@/video/<id>" less reliably).
    // (No <article> — a profile pop-up: the bare id link; the page's first "/@" link may be the viewer's own.)
    const post = video!.closest('article');
    const handle = post?.querySelector<HTMLAnchorElement>('a[href^="/@"]')?.getAttribute('href')?.match(/^\/@([\w.-]+)/)?.[1] ?? '';
    return `https://www.tiktok.com/@${handle}/video/${id}`;
  }
  if (/facebook\.com$/i.test(hostname)) {
    // ponytail: only pages that are one video (reel / watch / videos). Feed posts
    // with inline video get no button; right-click → Download with DLMan instead.
    if (/^\/(reel|reels)\/\d+/.test(pathname) || /\/videos\//.test(pathname)) return href.split('?')[0];
    const v = new URLSearchParams(location.search).get('v');
    return pathname.startsWith('/watch') && v ? `https://www.facebook.com/watch/?v=${v}` : null;
  }
  return null;
}

/** Where the picture is drawn inside a <video> (letterboxed unless object-fit says otherwise). */
function pictureRect(v: HTMLVideoElement): DOMRect {
  const r = v.getBoundingClientRect();
  const fit = getComputedStyle(v).objectFit;
  if (!v.videoWidth || !v.videoHeight || fit === 'cover' || fit === 'fill') return r;
  const k = Math.min(r.width / v.videoWidth, r.height / v.videoHeight);
  const w = v.videoWidth * k, h = v.videoHeight * k;
  return new DOMRect(r.left + (r.width - w) / 2, r.top + (r.height - h) / 2, w, h);
}

/** The biggest visible video on the page (the one being watched). */
function mainVideo(): HTMLVideoElement | null {
  let best: HTMLVideoElement | null = null;
  let area = 0;
  for (const v of document.querySelectorAll('video')) {
    const r = v.getBoundingClientRect();
    const visible = r.bottom > 0 && r.top < innerHeight && r.right > 0 && r.left < innerWidth;
    const a = r.width * r.height;
    if (visible && a > area && r.width > 200 && r.height > 120) {
      area = a;
      best = v;
    }
  }
  return best;
}

/** Same video regardless of TikTok's handle (filled in late): "/@x/video/1" == "/@/video/1". */
function videoKey(link: string | null): string | null {
  return link && link.replace(/\/@[\w.-]*\/video\//, '/video/');
}

async function send<T>(msg: object): Promise<T> {
  const rt =
    (typeof browser !== 'undefined' && browser?.runtime) ||
    (typeof chrome !== 'undefined' && chrome?.runtime);
  if (!rt || typeof rt.sendMessage !== 'function') {
    throw new Error('Extension was updated — refresh this tab (⌘R / F5)');
  }
  try {
    return (await rt.sendMessage(msg)) as T;
  } catch (err) {
    const text = err instanceof Error ? err.message : String(err);
    if (/context invalidated|receiving end does not exist/i.test(text)) {
      throw new Error('Extension was updated — refresh this tab (⌘R / F5)');
    }
    throw err;
  }
}

export class SocialOverlay {
  private host: HTMLElement;
  private pill: HTMLElement;
  private label: HTMLElement;
  private dd: HTMLElement | null = null;
  private link: string | null = null;
  private video: HTMLVideoElement | null = null;
  private dismissed: string | null = null; // link whose button the user closed
  private prefetchTimer: number | null = null;
  private prefetchLink: string | null = null;
  private prefetchPromise: Promise<Resolved> | null = null;
  private prefetchResult: Resolved | null = null;
  private timer: number;
  private onToast: (title: string, msg: string) => void;
  private outside = (e: MouseEvent) => {
    if (this.dd && !e.composedPath().includes(this.host)) this.close();
  };

  constructor(onToast: (title: string, msg: string) => void) {
    // Clean up any stale overlay left by a previous extension version after auto-reload + re-inject.
    document.querySelectorAll('dlman-overlay').forEach((el) => el.remove());
    this.onToast = onToast;
    this.host = document.createElement('dlman-overlay');
    this.host.style.cssText = 'all:initial;position:fixed;z-index:2147483647;display:none;pointer-events:none';
    const shadow = this.host.attachShadow({ mode: 'closed' });
    const style = document.createElement('style');
    style.textContent =
      shadowCSS() +
      '.pill{font-family:-apple-system,BlinkMacSystemFont,"Segoe UI",Roboto,Helvetica,Arial,sans-serif}' +
      '.dd{min-width:260px;max-height:60vh;overflow:auto;padding:3px 0}.pill.up .dd{top:auto;bottom:calc(100% + 6px)}' +
      '.dd-hdr{padding:5px 10px 3px;font-size:9px}' +
      '.dd-item{padding:5px 10px;font-size:11.5px;gap:8px}' +
      '.dd-meta{font-size:10px;color:#8a8a8a}' +
      '.dd-msg{padding:8px 12px;font-size:11.5px;color:#bbb;max-width:280px;white-space:normal}' +
      '.dd-right{display:inline-flex;align-items:center;gap:6px;flex-shrink:0}' +
      '.dd-mp4{padding:2px 6px;border-radius:4px;font-size:10px;font-weight:700;letter-spacing:.02em;background:rgba(59,130,246,.22);color:#93c5fd;border:1px solid rgba(59,130,246,.42);cursor:pointer;transition:background .12s,color .12s,border-color .12s}' +
      '.dd-mp4:hover{background:#2563eb;color:#fff;border-color:#60a5fa}' +
      '.dd-more{display:flex;align-items:center;justify-content:center;gap:4px;width:100%;padding:5px 10px;margin-top:2px;border:0;border-top:1px solid rgba(255,255,255,.08);background:transparent;color:#93c5fd;font:600 10.5px/1.2 inherit;cursor:pointer;transition:background .12s,color .12s}' +
      '.dd-more:hover{background:rgba(59,130,246,.18);color:#fff}' +
      '.dd-extra{display:none}.dd.expanded .dd-extra{display:block}';
    shadow.appendChild(style);

    this.pill = document.createElement('div');
    this.pill.className = 'pill show';
    this.pill.setAttribute('role', 'button');
    this.pill.setAttribute('tabindex', '0');
    this.pill.setAttribute('aria-label', 'Download this video');
    const logo = document.createElement('div');
    logo.className = 'logo';
    logo.innerHTML = logoSvg();
    this.label = document.createElement('span');
    this.label.textContent = 'Download this video';
    const chev = document.createElement('span');
    chev.innerHTML = chevSvg();
    // Close X: hides the button until the next video.
    const x = document.createElement('div');
    x.className = 'x';
    x.textContent = '×';
    x.title = 'Hide';
    x.setAttribute('role', 'button');
    x.setAttribute('aria-label', 'Hide download button');
    x.tabIndex = 0;
    const hide = (e: Event) => {
      e.stopPropagation();
      e.preventDefault();
      this.dismissed = videoKey(this.link);
      this.close();
      this.host.style.display = 'none';
    };
    x.addEventListener('click', hide);
    x.addEventListener('keydown', (e) => (e.key === 'Enter' || e.key === ' ') && hide(e));
    this.pill.append(logo, this.label, chev, x);
    this.pill.addEventListener('click', (e) => {
      e.stopPropagation();
      e.preventDefault();
      if (!e.composedPath().some((n) => n instanceof HTMLElement && n.classList.contains('dd'))) this.toggle();
    });
    this.pill.addEventListener('keydown', (e) => {
      if (e.key === 'Enter' || e.key === ' ') {
        e.preventDefault();
        this.toggle();
      } else if (e.key === 'Escape') this.close();
    });
    shadow.appendChild(this.pill);
    document.documentElement.appendChild(this.host);

    document.addEventListener('click', this.outside, true);
    // SPA navigation (YouTube, TikTok, Facebook) never reloads: poll the URL + video.
    this.timer = window.setInterval(() => this.tick(), 700);
    this.tick();
  }

  private tick() {
    const video = mainVideo();
    const link = currentVideoLink(video);
    if (link !== this.link) {
      this.link = link;
      this.close();
      this.resetPrefetch();
      // A different video brings the button back (same video, e.g. TikTok handle filled in later: stays hidden).
      if (link && videoKey(link) !== this.dismissed) {
        this.dismissed = null;
        this.schedulePrefetch(link);
      }
    }
    this.video = link && videoKey(link) !== this.dismissed ? video : null;
    if (!this.video || inFullscreen(this.video.getBoundingClientRect())) {
      this.close();
      this.host.style.display = 'none';
      return;
    }
    // Outside the picture, lined up with its edge. YouTube: the player box (its
    // <video> is letterboxed inside). Elsewhere: the picture itself — TikTok's
    // <video> spans the whole feed column with the picture centred in it.
    const yt = this.video.closest('#movie_player, .html5-video-player') as HTMLElement | null;
    const r = yt ? yt.getBoundingClientRect() : pictureRect(this.video);
    this.host.style.display = 'block';
    const vw = document.documentElement.clientWidth; // excludes the scrollbar
    const w = this.pill.offsetWidth + 8, h = this.pill.offsetHeight, gap = 8; // +8: the X sticks out right
    const fitsBelow = r.bottom + gap + h <= innerHeight - gap;
    const fitsRight = r.right + gap + w <= vw - gap;
    let top: number, left: number;
    // Portrait (TikTok, reels): beside it, tops aligned. Landscape: below, right edges aligned.
    if (fitsRight && (r.height > r.width || !fitsBelow)) {
      top = Math.max(r.top, gap);
      left = r.right + gap;
    } else if (fitsBelow) {
      top = r.bottom + gap;
      left = r.right - w;
    } else {
      top = Math.max(r.top - gap - h, gap);
      left = r.right - w;
    }
    this.host.style.top = `${top}px`;
    this.host.style.left = `${Math.min(Math.max(left, gap), vw - w - gap)}px`;
    this.host.style.right = 'auto';
    // The menu opens toward the roomier side of the window.
    this.pill.classList.toggle('up', top > innerHeight / 2);
  }

  private close() {
    this.dd?.remove();
    this.dd = null;
    this.pill.classList.remove('open');
  }

  private menu(): HTMLElement {
    this.close();
    const dd = document.createElement('div');
    dd.className = 'dd open';
    dd.setAttribute('role', 'menu');
    this.pill.appendChild(dd);
    this.pill.classList.add('open');
    // Never past the window edge: as tall as the room on the side it opens to.
    const pr = this.pill.getBoundingClientRect();
    const room = this.pill.classList.contains('up') ? pr.top : innerHeight - pr.bottom;
    dd.style.maxHeight = `${Math.max(room - 16, 120)}px`;
    this.dd = dd;
    return dd;
  }

  private message(text: string, onClick?: () => void) {
    const m = document.createElement('div');
    m.className = 'dd-msg';
    m.textContent = text;
    if (onClick) {
      m.style.cursor = 'pointer';
      m.style.color = '#93c5fd';
      m.style.textDecoration = 'underline';
      m.addEventListener('click', (e) => {
        e.stopPropagation();
        e.preventDefault();
        onClick();
      });
    }
    this.menu().appendChild(m);
  }

  private resetPrefetch() {
    if (this.prefetchTimer !== null) {
      clearTimeout(this.prefetchTimer);
      this.prefetchTimer = null;
    }
    this.prefetchLink = null;
    this.prefetchPromise = null;
    this.prefetchResult = null;
  }

  /** Silently warm DLMan's resolve cache in the background when a video page loads
   *  so clicking "Download this video" opens the quality list instantaneously. */
  private schedulePrefetch(link: string) {
    this.prefetchTimer = window.setTimeout(() => {
      this.prefetchTimer = null;
      if (this.link !== link || videoKey(link) === this.dismissed) return;
      void this.resolveLink(link);
    }, 300);
  }

  private resolveLink(link: string): Promise<Resolved> {
    if (this.prefetchLink === link) {
      if (this.prefetchResult?.success) return Promise.resolve(this.prefetchResult);
      if (this.prefetchPromise) return this.prefetchPromise;
    }
    this.prefetchLink = link;
    this.prefetchResult = null;
    const p = send<Resolved>({ type: 'social-resolve', url: link })
      .catch((e): Resolved => ({
        success: false,
        error: e instanceof Error ? e.message : String(e),
      }))
      .then((res) => {
        if (this.prefetchLink === link) {
          this.prefetchPromise = null;
          // Only cache successes; if DLMan wasn't open yet, clicking retries immediately.
          this.prefetchResult = res.success ? res : null;
        }
        return res;
      });
    this.prefetchPromise = p;
    return p;
  }

  private async toggle() {
    if (this.dd) return this.close();
    const link = this.link;
    if (!link) return;
    let res: Resolved;
    if (this.prefetchLink === link && this.prefetchResult?.success) {
      // Already warmed in the background — render immediately with zero spinner!
      res = this.prefetchResult;
    } else {
      this.message('Finding qualities…');
      res = await this.resolveLink(link);
      if (this.link !== link || !this.dd) return; // navigated away / closed meanwhile
    }
    if (!res.success) {
      const errText = res.error || 'DLMan is not running';
      if (/refresh this tab/i.test(errText)) {
        return this.message('Extension updated — click here to refresh tab', () => location.reload());
      }
      return this.message(errText);
    }

    const dd = this.menu();
    const hdr = document.createElement('div');
    hdr.className = 'dd-hdr';
    hdr.textContent = `${res.video.site} · select quality`;
    dd.appendChild(hdr);

    const buildRow = (f: SocialFormat): HTMLElement => {
      const item = document.createElement('div');
      item.className = 'dd-item';
      item.setAttribute('role', 'menuitem');
      item.setAttribute('tabindex', '0');
      const lbl = document.createElement('span');
      lbl.className = 'dd-lbl';
      lbl.textContent = f.label;
      item.appendChild(lbl);

      const startDownload = async (convertToMp4: boolean) => {
        this.close();
        const r = await send<{ success: boolean; error?: string; filename?: string }>({
          type: 'social-download',
          url: link,
          format_id: f.id,
          convert_to_mp4: convertToMp4,
        }).catch((err): { success: boolean; error?: string; filename?: string } => ({
          success: false,
          error: err instanceof Error ? err.message : String(err),
        }));
        if (r.success) {
          const name = r.filename || res.video.title;
          this.onToast(
            'Sent to DLMan',
            convertToMp4 ? `${name} (converting to MP4 H.264)` : name,
          );
        } else {
          this.onToast('DLMan could not download it', r.error || 'Unknown error');
        }
      };

      const right = document.createElement('span');
      right.className = 'dd-right';
      if (f.size) {
        const meta = document.createElement('span');
        meta.className = 'dd-meta';
        meta.textContent = fmtSize(f.size);
        right.appendChild(meta);
      }
      if (f.can_convert_mp4) {
        const mp4Btn = document.createElement('button');
        mp4Btn.type = 'button';
        mp4Btn.className = 'dd-mp4';
        mp4Btn.textContent = f.convert_label || '→ MP4';
        mp4Btn.title = 'Download & convert to Premiere-ready H.264 MP4';
        const triggerConvert = (e: Event) => {
          e.stopPropagation();
          e.preventDefault();
          startDownload(true);
        };
        mp4Btn.addEventListener('click', triggerConvert);
        mp4Btn.addEventListener('keydown', (e) => {
          if (e.key === 'Enter' || e.key === ' ') triggerConvert(e);
        });
        right.appendChild(mp4Btn);
      }
      if (right.childNodes.length) item.appendChild(right);

      const go = (e: Event) => {
        e.stopPropagation();
        e.preventDefault();
        startDownload(false);
      };
      item.addEventListener('click', go);
      item.addEventListener('keydown', (e) => {
        if (e.target !== item) return;
        if (e.key === 'Enter' || e.key === ' ') go(e);
      });
      return item;
    };

    const primaryFormats = res.video.formats.filter((f) => f.primary !== false);
    const extraFormats = res.video.formats.filter((f) => f.primary === false);
    const shownPrimary = primaryFormats.length ? primaryFormats : res.video.formats;
    for (const f of shownPrimary) {
      dd.appendChild(buildRow(f));
    }

    if (extraFormats.length > 0 && primaryFormats.length > 0) {
      const extraWrap = document.createElement('div');
      extraWrap.className = 'dd-extra';
      for (const f of extraFormats) {
        extraWrap.appendChild(buildRow(f));
      }
      const moreBtn = document.createElement('button');
      moreBtn.type = 'button';
      moreBtn.className = 'dd-more';
      const collapsedLabel = `More formats (${extraFormats.length} · HDR / AV1 / WebM) ▾`;
      const expandedLabel = 'Fewer formats ▴';
      moreBtn.textContent = collapsedLabel;
      const toggleMore = (e: Event) => {
        e.stopPropagation();
        e.preventDefault();
        const expanded = dd.classList.toggle('expanded');
        moreBtn.textContent = expanded ? expandedLabel : collapsedLabel;
      };
      moreBtn.addEventListener('click', toggleMore);
      dd.appendChild(extraWrap);
      dd.appendChild(moreBtn);
    }

    (dd.querySelector('.dd-item') as HTMLElement | null)?.focus();
  }

  destroy() {
    clearInterval(this.timer);
    this.resetPrefetch();
    document.removeEventListener('click', this.outside, true);
    this.host.remove();
  }
}
