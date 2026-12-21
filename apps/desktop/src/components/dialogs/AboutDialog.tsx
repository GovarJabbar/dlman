import { useState, useEffect } from 'react';
import { Download, Github, Heart, Coffee, RefreshCw, ExternalLink, Sparkles, Loader2 } from 'lucide-react';
import { open as openUrl } from '@tauri-apps/plugin-shell';
import { useTranslation } from 'react-i18next';
import {
  Dialog,
  DialogContent,
  DialogHeader,
  DialogTitle,
  DialogDescription,
} from '@/components/ui/dialog';
import { Button } from '@/components/ui/button';
import { Progress } from '@/components/ui/progress';
import { useUIStore } from '@/stores/ui';
import { useUpdateStore } from '@/stores/update';
import { getAppVersion, checkForUpdates, getRepoUrl } from '@/lib/version';

const SPONSORS_URL = 'https://github.com/sponsors/novincode';

export function AboutDialog() {
  const { t } = useTranslation();
  const { showAboutDialog, setShowAboutDialog } = useUIStore();
  const {
    updateInfo,
    setUpdateInfo,
    markAboutSeen,
    installUpdate,
    isUpdating,
    updateStage,
    updateProgress,
    updateError,
  } = useUpdateStore();
  const [version, setVersion] = useState<string>('...');
  const [isCheckingUpdate, setIsCheckingUpdate] = useState(false);

  useEffect(() => {
    if (showAboutDialog) {
      markAboutSeen();
      getAppVersion().then((info) => setVersion(info.current));
    }
  }, [showAboutDialog, markAboutSeen]);

  const handleCheckForUpdates = async () => {
    setIsCheckingUpdate(true);
    try {
      const info = await checkForUpdates();
      setUpdateInfo(info);
    } finally {
      setIsCheckingUpdate(false);
    }
  };

  const stageLabel =
    updateStage === 'restarting'
      ? 'Restarting DLMan…'
      : updateStage === 'installing'
        ? 'Installing update…'
        : updateProgress !== null
          ? `Downloading update (${updateProgress}%)…`
          : 'Downloading update…';

  return (
    <Dialog open={showAboutDialog} onOpenChange={setShowAboutDialog}>
      <DialogContent className="max-w-md">
        <DialogHeader className="text-center">
          <div className="flex justify-center mb-4">
            <div className="rounded-full bg-primary/10 p-4">
              <Download className="h-12 w-12 text-primary" />
            </div>
          </div>
          <DialogTitle className="text-2xl text-center">DLMan</DialogTitle>
          <DialogDescription className="text-center">
            {t('about.subtitle')}
          </DialogDescription>
        </DialogHeader>

        <div className="space-y-4 py-4">
          <div className="text-center">
            <p className="text-muted-foreground text-sm">{t('about.version', { version })}</p>
          </div>

          {/* Update Check & 1-Click Auto-Update Section */}
          <div className="flex flex-col items-center gap-2">
            <Button
              variant="ghost"
              size="sm"
              className="gap-2"
              onClick={handleCheckForUpdates}
              disabled={isCheckingUpdate || isUpdating}
            >
              <RefreshCw className={`h-4 w-4 ${isCheckingUpdate ? 'animate-spin' : ''}`} />
              {isCheckingUpdate ? t('about.checking') : t('about.checkUpdates')}
            </Button>

            {updateInfo && (
              <div className="text-center w-full max-w-xs">
                {updateInfo.hasUpdate ? (
                  <div className="space-y-2">
                    <div className="flex items-center justify-center gap-2 text-sm text-green-600 dark:text-green-400">
                      <Sparkles className="h-4 w-4" />
                      <span>{t('about.newVersion', { version: updateInfo.latestVersion })}</span>
                    </div>
                    {isUpdating ? (
                      <div className="space-y-1.5 pt-1">
                        <div className="flex items-center justify-center gap-2 text-xs text-muted-foreground">
                          <Loader2 className="h-3.5 w-3.5 animate-spin" />
                          <span>{stageLabel}</span>
                        </div>
                        <Progress value={updateProgress ?? 0} className="h-2" />
                      </div>
                    ) : (
                      <Button
                        variant="default"
                        size="sm"
                        className="gap-2"
                        onClick={() => void installUpdate()}
                      >
                        {updateInfo.canAutoInstall ? (
                          <>
                            <Download className="h-4 w-4" />
                            Install & Restart
                          </>
                        ) : (
                          <>
                            <ExternalLink className="h-4 w-4" />
                            {t('about.downloadUpdate')}
                          </>
                        )}
                      </Button>
                    )}
                    {updateError && (
                      <p className="text-xs text-destructive">{updateError}</p>
                    )}
                  </div>
                ) : (
                  <p className="text-sm text-muted-foreground">
                    {t('about.upToDate')}
                  </p>
                )}
              </div>
            )}
          </div>

          <div className="text-center text-sm text-muted-foreground">
            <p>{t('about.tagline1')}</p>
            <p>{t('about.tagline2')}</p>
          </div>

          <div className="flex flex-col gap-2 items-center pt-4">
            <Button
              variant="outline"
              size="sm"
              className="gap-2"
              onClick={() => openUrl(getRepoUrl())}
            >
              <Github className="h-4 w-4" />
              {t('about.viewGithub')}
            </Button>
            <Button
              variant="outline"
              size="sm"
              className="gap-2"
              onClick={() => openUrl(SPONSORS_URL)}
            >
              <Coffee className="h-4 w-4" />
              {t('about.buyCoffee')}
            </Button>
          </div>

          <div className="text-center text-xs text-muted-foreground pt-4">
            <p className="flex items-center justify-center gap-1">
              {t('about.madeWithPre')} <Heart className="h-3 w-3 text-red-500" /> {t('about.madeWithPost')}
            </p>
            <p className="mt-1">{t('about.copyright')}</p>
          </div>
        </div>
      </DialogContent>
    </Dialog>
  );
}
