/**
 * Version management, GitHub Releases check, and Tauri v2 in-app auto-updater.
 */

import { getVersion as getTauriVersion, getName as getTauriName } from '@tauri-apps/api/app';
import { check as checkNativeUpdater, type Update } from '@tauri-apps/plugin-updater';
import { relaunch } from '@tauri-apps/plugin-process';

const GITHUB_REPO =
  (typeof import.meta !== 'undefined' && (import.meta as any).env?.VITE_GITHUB_REPO) ||
  'GovarJabbar/dlman';
const GITHUB_RELEASES_API = `https://api.github.com/repos/${GITHUB_REPO}/releases/latest`;
const GITHUB_RELEASES_PAGE = `https://github.com/${GITHUB_REPO}/releases/latest`;
const GITHUB_REPO_URL = `https://github.com/${GITHUB_REPO}`;

export interface VersionInfo {
  current: string;
  appName: string;
}

export interface UpdateInfo {
  hasUpdate: boolean;
  latestVersion: string | null;
  currentVersion: string;
  releaseUrl: string;
  releaseNotes?: string;
  publishedAt?: string;
  /** True when Tauri's signed updater can download, install, and relaunch in-app. */
  canAutoInstall?: boolean;
}

export interface UpdateProgressEvent {
  stage: 'downloading' | 'installing' | 'restarting';
  downloaded: number;
  total: number | null;
  percent: number | null;
}

let cachedVersion: VersionInfo | null = null;
let pendingNativeUpdate: Update | null = null;

function isTauriContext(): boolean {
  return typeof window !== 'undefined' && Boolean((window as any).__TAURI_INTERNALS__);
}

export async function getAppVersion(): Promise<VersionInfo> {
  if (cachedVersion) {
    return cachedVersion;
  }

  try {
    if (isTauriContext()) {
      const [version, name] = await Promise.all([getTauriVersion(), getTauriName()]);
      cachedVersion = { current: version, appName: name };
      return cachedVersion;
    }
  } catch (err) {
    console.warn('Failed to get version from Tauri:', err);
  }

  cachedVersion = { current: '1.12.1', appName: 'DLMan' };
  return cachedVersion;
}

/**
 * Compare two semantic versions (pre-release aware).
 * Returns: 1 if v1 > v2, -1 if v1 < v2, 0 if equal.
 */
export function compareVersions(v1: string, v2: string): number {
  const parse = (v: string) => {
    const clean = v.replace(/^v/, '');
    const [core, pre = ''] = clean.split('-', 2);
    const nums = core.split('.').map((n) => parseInt(n, 10) || 0);
    return { nums, pre };
  };

  const a = parse(v1);
  const b = parse(v2);

  for (let i = 0; i < Math.max(a.nums.length, b.nums.length); i++) {
    const p1 = a.nums[i] || 0;
    const p2 = b.nums[i] || 0;
    if (p1 > p2) return 1;
    if (p1 < p2) return -1;
  }

  if (!a.pre && b.pre) return 1;
  if (a.pre && !b.pre) return -1;
  if (a.pre > b.pre) return 1;
  if (a.pre < b.pre) return -1;
  return 0;
}

/**
 * Check for updates:
 * 1. In Tauri desktop, query the signed GitHub Release `latest.json` endpoint via
 *    `tauri-plugin-updater` for 1-click in-app auto-updates.
 * 2. Fall back to the GitHub Releases REST API so users are still notified if a
 *    release has no updater manifest yet.
 */
export async function checkForUpdates(): Promise<UpdateInfo> {
  const { current } = await getAppVersion();
  pendingNativeUpdate = null;

  if (isTauriContext()) {
    try {
      const nativeUpdate = await checkNativeUpdater();
      if (nativeUpdate) {
        pendingNativeUpdate = nativeUpdate;
        const latestVersion = nativeUpdate.version.replace(/^v/, '');
        return {
          hasUpdate: true,
          latestVersion,
          currentVersion: current,
          releaseUrl: `https://github.com/${GITHUB_REPO}/releases/tag/v${latestVersion}`,
          releaseNotes: nativeUpdate.body || undefined,
          publishedAt: nativeUpdate.date || undefined,
          canAutoInstall: true,
        };
      }
      return {
        hasUpdate: false,
        latestVersion: current,
        currentVersion: current,
        releaseUrl: GITHUB_RELEASES_PAGE,
        canAutoInstall: false,
      };
    } catch (err) {
      // Fall back to GitHub Releases API (e.g. before first signed release is published).
      console.warn('Native updater check unavailable, falling back to GitHub API:', err);
    }
  }

  try {
    const response = await fetch(GITHUB_RELEASES_API, {
      headers: {
        Accept: 'application/vnd.github.v3+json',
        'User-Agent': 'DLMan-Update-Checker',
      },
    });

    if (!response.ok) {
      return {
        hasUpdate: false,
        latestVersion: null,
        currentVersion: current,
        releaseUrl: GITHUB_RELEASES_PAGE,
        canAutoInstall: false,
      };
    }

    const release = await response.json();
    const latestVersion = release.tag_name?.replace(/^v/, '') || null;

    if (!latestVersion) {
      return {
        hasUpdate: false,
        latestVersion: null,
        currentVersion: current,
        releaseUrl: GITHUB_RELEASES_PAGE,
        canAutoInstall: false,
      };
    }

    const hasUpdate = compareVersions(latestVersion, current) > 0;

    return {
      hasUpdate,
      latestVersion,
      currentVersion: current,
      releaseUrl: release.html_url || GITHUB_RELEASES_PAGE,
      releaseNotes: release.body || undefined,
      publishedAt: release.published_at || undefined,
      canAutoInstall: false,
    };
  } catch (err) {
    console.error('Failed to check for updates:', err);
    return {
      hasUpdate: false,
      latestVersion: null,
      currentVersion: current,
      releaseUrl: GITHUB_RELEASES_PAGE,
      canAutoInstall: false,
    };
  }
}

/**
 * Download, verify signature, install the pending update in-app, and relaunch DLMan.
 */
export async function installAvailableUpdate(
  onProgress?: (event: UpdateProgressEvent) => void,
): Promise<void> {
  if (!isTauriContext()) {
    throw new Error('In-app auto-update is only available in the desktop app.');
  }
  const update = pendingNativeUpdate ?? (await checkNativeUpdater());
  if (!update) {
    throw new Error('No signed update package is currently available.');
  }

  let downloaded = 0;
  let total: number | null = null;

  await update.downloadAndInstall((ev) => {
    if (ev.event === 'Started') {
      total = ev.data.contentLength ?? null;
      downloaded = 0;
      onProgress?.({ stage: 'downloading', downloaded: 0, total, percent: total ? 0 : null });
    } else if (ev.event === 'Progress') {
      downloaded += ev.data.chunkLength;
      const percent = total && total > 0 ? Math.min(100, Math.round((downloaded / total) * 100)) : null;
      onProgress?.({ stage: 'downloading', downloaded, total, percent });
    } else if (ev.event === 'Finished') {
      onProgress?.({ stage: 'installing', downloaded, total, percent: 100 });
    }
  });

  pendingNativeUpdate = null;
  onProgress?.({ stage: 'restarting', downloaded, total, percent: 100 });
  await relaunch();
}

export function getReleasesPageUrl(): string {
  return GITHUB_RELEASES_PAGE;
}

export function getRepoUrl(): string {
  return GITHUB_REPO_URL;
}

export function formatVersion(version: string): string {
  return version.startsWith('v') ? version : `v${version}`;
}
