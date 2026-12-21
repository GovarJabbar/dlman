/**
 * Update notification indicator for the menu bar.
 * Supports 1-click in-app download, install, and relaunch via Tauri's signed updater.
 */

import { X, Download, Sparkles, Loader2 } from 'lucide-react';
import { useTranslation } from 'react-i18next';
import { Button } from '@/components/ui/button';
import { useUpdateStore } from '@/stores/update';
import { cn } from '@/lib/utils';

interface UpdateNotificationProps {
  className?: string;
}

export function UpdateNotification({ className }: UpdateNotificationProps) {
  const { t } = useTranslation();
  const {
    updateInfo,
    dismissUpdate,
    shouldShowNotification,
    installUpdate,
    isUpdating,
    updateStage,
    updateProgress,
  } = useUpdateStore();

  const showNotification = shouldShowNotification();

  if (!showNotification || !updateInfo?.latestVersion) {
    return null;
  }

  const stageLabel =
    updateStage === 'restarting'
      ? 'Restarting…'
      : updateStage === 'installing'
        ? 'Installing…'
        : updateProgress !== null
          ? `Downloading ${updateProgress}%`
          : 'Downloading…';

  return (
    <div
      className={cn(
        'flex items-center gap-2 px-3 py-1.5 rounded-lg',
        'bg-gradient-to-r from-emerald-500/10 to-cyan-500/10',
        'border border-emerald-500/30',
        'animate-in fade-in slide-in-from-top-2 duration-300',
        className,
      )}
    >
      {isUpdating ? (
        <Loader2 className="h-4 w-4 text-emerald-500 animate-spin" />
      ) : (
        <Sparkles className="h-4 w-4 text-emerald-500 animate-pulse" />
      )}
      <span className="text-xs font-medium text-foreground">
        {isUpdating
          ? stageLabel
          : t('update.available', { version: updateInfo.latestVersion })}
      </span>
      {!isUpdating && (
        <>
          <Button
            variant="ghost"
            size="sm"
            className="h-6 px-2 text-xs text-emerald-600 hover:text-emerald-700 hover:bg-emerald-500/10"
            onClick={() => void installUpdate()}
          >
            <Download className="h-3 w-3 mr-1" />
            {updateInfo.canAutoInstall ? 'Install & Restart' : t('common.update')}
          </Button>
          <Button
            variant="ghost"
            size="icon"
            className="h-5 w-5 text-muted-foreground hover:text-foreground"
            onClick={dismissUpdate}
          >
            <X className="h-3 w-3" />
          </Button>
        </>
      )}
    </div>
  );
}

/**
 * Compact update badge - just shows a dot indicator
 * Can be used next to the About button
 */
export function UpdateBadge() {
  const { shouldShowNotification } = useUpdateStore();

  if (!shouldShowNotification()) {
    return null;
  }

  return (
    <span className="absolute -top-1 -right-1 flex h-3 w-3">
      <span className="animate-ping absolute inline-flex h-full w-full rounded-full bg-emerald-400 opacity-75" />
      <span className="relative inline-flex rounded-full h-3 w-3 bg-emerald-500" />
    </span>
  );
}
