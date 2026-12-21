/**
 * Update notification & in-app auto-updater store.
 */

import { create } from 'zustand';
import { persist } from 'zustand/middleware';
import { open as openUrl } from '@tauri-apps/plugin-shell';
import { toast } from 'sonner';
import {
  installAvailableUpdate,
  getReleasesPageUrl,
  type UpdateInfo,
} from '@/lib/version';

export type { UpdateInfo };

export type UpdateStage = 'idle' | 'downloading' | 'installing' | 'restarting';

interface UpdateStore {
  updateInfo: UpdateInfo | null;
  dismissedVersion: string | null;
  hasSeenAboutThisSession: boolean;
  isChecking: boolean;
  isUpdating: boolean;
  updateStage: UpdateStage;
  updateProgress: number | null;
  updateError: string | null;

  setUpdateInfo: (info: UpdateInfo | null) => void;
  setIsChecking: (checking: boolean) => void;
  dismissUpdate: () => void;
  markAboutSeen: () => void;
  installUpdate: () => Promise<void>;
  shouldShowNotification: () => boolean;
}

export const useUpdateStore = create<UpdateStore>()(
  persist(
    (set, get) => ({
      updateInfo: null,
      dismissedVersion: null,
      hasSeenAboutThisSession: false,
      isChecking: false,
      isUpdating: false,
      updateStage: 'idle',
      updateProgress: null,
      updateError: null,

      setUpdateInfo: (info) => set({ updateInfo: info, updateError: null }),
      setIsChecking: (checking) => set({ isChecking: checking }),

      dismissUpdate: () => {
        const { updateInfo } = get();
        if (updateInfo?.latestVersion) {
          set({ dismissedVersion: updateInfo.latestVersion });
        }
      },

      markAboutSeen: () => {
        const { updateInfo } = get();
        set({
          hasSeenAboutThisSession: true,
          dismissedVersion: updateInfo?.latestVersion ?? get().dismissedVersion,
        });
      },

      installUpdate: async () => {
        const { updateInfo, isUpdating } = get();
        if (isUpdating) return;

        if (!updateInfo?.canAutoInstall) {
          const url = updateInfo?.releaseUrl || getReleasesPageUrl();
          try {
            await openUrl(url);
          } catch {
            window.open(url, '_blank');
          }
          return;
        }

        set({
          isUpdating: true,
          updateStage: 'downloading',
          updateProgress: 0,
          updateError: null,
        });

        try {
          await installAvailableUpdate((ev) => {
            set({
              updateStage: ev.stage,
              updateProgress: ev.percent,
            });
          });
        } catch (err) {
          const message = err instanceof Error ? err.message : String(err);
          set({
            isUpdating: false,
            updateStage: 'idle',
            updateProgress: null,
            updateError: message,
          });
          toast.error('Auto-update failed', {
            description: message,
            action: {
              label: 'Open Release',
              onClick: () => {
                void openUrl(updateInfo.releaseUrl || getReleasesPageUrl());
              },
            },
          });
        }
      },

      shouldShowNotification: () => {
        const { updateInfo, dismissedVersion, hasSeenAboutThisSession, isUpdating } = get();
        if (isUpdating) return true;
        if (!updateInfo?.hasUpdate || !updateInfo.latestVersion) {
          return false;
        }
        if (hasSeenAboutThisSession) {
          return false;
        }
        return dismissedVersion !== updateInfo.latestVersion;
      },
    }),
    {
      name: 'dlman-update-store',
      partialize: (state) => ({
        dismissedVersion: state.dismissedVersion,
      }),
    },
  ),
);
