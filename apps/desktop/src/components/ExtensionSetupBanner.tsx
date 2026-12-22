/**
 * Non-intrusive banner shown on fresh installs (or when no browser extension is
 * detected / connected) suggesting 1-click setup in Settings → Extensions.
 * Automatically hides the moment a browser extension connects or is detected.
 */

import { useEffect, useState, useCallback } from 'react';
import { invoke } from '@tauri-apps/api/core';
import { Puzzle, X, ArrowRight } from 'lucide-react';
import { Button } from '@/components/ui/button';
import { useUIStore } from '@/stores/ui';

export interface ExtensionSetupStatus {
  extension_connected: boolean;
  any_installed: boolean;
  browsers_detected: string[];
  chrome_extracted: boolean;
  chrome_installed: boolean;
  firefox_extracted: boolean;
  firefox_installed: boolean;
  safari_installed: boolean;
  safari_enabled: boolean;
}

const DISMISS_KEY = 'dlman-extension-banner-dismissed';
const isTauri = () =>
  typeof window !== 'undefined' && (window as any).__TAURI_INTERNALS__ !== undefined;

export function ExtensionSetupBanner() {
  const openSettingsTab = useUIStore((s) => s.openSettingsTab);
  const [status, setStatus] = useState<ExtensionSetupStatus | null>(null);
  const [dismissed, setDismissed] = useState<boolean>(() => {
    try {
      return localStorage.getItem(DISMISS_KEY) === '1';
    } catch {
      return false;
    }
  });

  const refresh = useCallback(async () => {
    if (!isTauri()) return;
    try {
      const res = await invoke<ExtensionSetupStatus>('check_extension_status');
      setStatus(res);
    } catch {
      // Ignore if backend command unavailable in preview mode
    }
  }, []);

  useEffect(() => {
    if (dismissed || !isTauri()) return;
    const initial = setTimeout(() => void refresh(), 2000);
    const interval = setInterval(() => void refresh(), 15000);
    return () => {
      clearTimeout(initial);
      clearInterval(interval);
    };
  }, [dismissed, refresh]);

  if (dismissed || !status || status.any_installed) {
    return null;
  }

  const browsers =
    status.browsers_detected.length > 0
      ? `Detected ${status.browsers_detected.slice(0, 3).join(', ')} — `
      : '';

  const handleDismiss = () => {
    setDismissed(true);
    try {
      localStorage.setItem(DISMISS_KEY, '1');
    } catch {
      // Ignore storage errors
    }
  };

  return (
    <div className="px-4 py-2 border-b bg-primary/5 flex items-center justify-between gap-3 text-xs">
      <div className="flex items-center gap-2.5 min-w-0">
        <div className="h-6 w-6 shrink-0 rounded-md bg-primary/15 text-primary flex items-center justify-center">
          <Puzzle className="h-3.5 w-3.5" />
        </div>
        <p className="text-muted-foreground truncate">
          <span className="font-semibold text-foreground">Browser extension not installed yet.</span>{' '}
          {browsers}install the bundled Chrome, Firefox, or Safari extension for 1-click 4K YouTube downloads.
        </p>
      </div>
      <div className="flex items-center gap-1.5 shrink-0">
        <Button
          size="sm"
          variant="default"
          className="h-7 px-2.5 text-xs gap-1"
          onClick={() => openSettingsTab('extensions')}
        >
          Set Up Extension
          <ArrowRight className="h-3.5 w-3.5" />
        </Button>
        <Button
          size="icon"
          variant="ghost"
          className="h-6 w-6 text-muted-foreground hover:text-foreground"
          onClick={handleDismiss}
          title="Dismiss"
        >
          <X className="h-3.5 w-3.5" />
        </Button>
      </div>
    </div>
  );
}
