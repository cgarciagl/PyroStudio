import React from "react";
import { useTranslation } from "react-i18next";
import { AlertCircle, Calendar, CheckCircle2, Edit3, Loader2, Play, Plus, RefreshCw, ShieldCheck, Trash2 } from "lucide-react";
import type { BackupProfile } from "../../types/database";
import { SelectControl, SettingGroup, SettingRow, Switch } from "../settings/controls";
import { dangerGhostBtn, ghostBtn, iconBtn, inputClass, primaryBtn, secondaryBtn } from "../ui/styles";
import { EmptyState, Spinner } from "../ui/Modal";
import { uiLocale } from "../../i18n/format";
import { PathRow } from "./parts";
import type { BackupRestoreState } from "./useBackupRestore";

/** Form of one profile. Save and Cancel are in the footer of the dialog. */
const ProfileEditor: React.FC<{ state: BackupRestoreState; profile: BackupProfile }> = ({ state, profile }) => {
  const { t } = useTranslation("backup");
  const { databases, handlePickProfileBaseDir, handlePickProfileTargetDir, isPostgres, setEditingProfile } = state;
  const update = (patch: Partial<BackupProfile>) => setEditingProfile({ ...profile, ...patch });
  const inFolder = profile.backup_format === "directory";
  const databaseLabel = t(isPostgres ? "profilesTab.schema" : "profilesTab.database");

  return (
    <div className="space-y-5" data-profile-editor>
      <SettingGroup>
        <SettingRow title={t("profilesTab.profileName")}>
          <input
            type="text"
            className={`${inputClass} w-60`}
            aria-label={t("profilesTab.profileName")}
            value={profile.name}
            placeholder={t("profilesTab.profileNamePlaceholder")}
            onChange={(e) => update({ name: e.target.value })}
          />
        </SettingRow>
        <SettingRow title={databaseLabel}>
          <SelectControl
            label={databaseLabel}
            value={profile.database}
            options={databases.map((db) => ({ value: db.name, label: db.name }))}
            onChange={(database) => update({ database })}
          />
        </SettingRow>
        <PathRow
          title={t("profilesTab.targetDir")}
          value={profile.target_dir}
          onPick={() => void handlePickProfileTargetDir()}
        />
      </SettingGroup>

      <SettingGroup title={t("profilesTab.groupSchedule")}>
        <SettingRow title={t("profilesTab.schedulerEnabled")} description={t("profilesTab.schedulerEnabledDesc")}>
          <Switch
            label={t("profilesTab.schedulerEnabled")}
            checked={profile.schedule_enabled}
            onChange={(schedule_enabled) => update({ schedule_enabled })}
          />
        </SettingRow>
        {profile.schedule_enabled && (
          <SettingRow title={t("profilesTab.frequency")}>
            <SelectControl
              label={t("profilesTab.frequency")}
              value={profile.schedule_interval_hours}
              options={[
                { value: 1, label: t("profilesTab.freqHourly") },
                { value: 6, label: t("profilesTab.freq6h") },
                { value: 12, label: t("profilesTab.freq12h") },
                { value: 24, label: t("profilesTab.freqDaily") },
                { value: 168, label: t("profilesTab.freqWeekly") },
              ]}
              onChange={(schedule_interval_hours) => update({ schedule_interval_hours })}
            />
          </SettingRow>
        )}
      </SettingGroup>

      <SettingGroup title={t("backupTab.groupHow")}>
        <SettingRow title={t("profilesTab.format")}>
          <SelectControl
            label={t("profilesTab.format")}
            value={profile.backup_format}
            options={[
              ...(isPostgres ? [] : [{ value: "directory" as const, label: t("profilesTab.formatDir") }]),
              { value: "sql" as const, label: t("profilesTab.formatSql") },
            ]}
            onChange={(backup_format) => update({ backup_format })}
          />
        </SettingRow>
        {inFolder && (
          <SettingRow title={t("profilesTab.compression")}>
            <SelectControl
              label={t("profilesTab.compression")}
              value={profile.compression || "zstd"}
              options={[
                { value: "zstd", label: t("dirSettings.compZstd") },
                { value: "gzip", label: t("dirSettings.compGzip") },
                { value: "none", label: t("profilesTab.compNone") },
              ]}
              onChange={(compression) => update({ compression })}
            />
          </SettingRow>
        )}
        {inFolder && (
          <SettingRow title={t("profilesTab.backupMode")}>
            <SelectControl
              label={t("profilesTab.backupMode")}
              value={profile.structured_type || "full"}
              options={[
                { value: "full", label: t("profilesTab.modeFull") },
                { value: "differential", label: t("profilesTab.modeDiff") },
              ]}
              onChange={(structured_type) => update({ structured_type })}
            />
          </SettingRow>
        )}
        {inFolder && profile.structured_type === "differential" && (
          <PathRow
            title={t("dirSettings.baseBackupDir")}
            description={t("dirSettings.diffChecksumHint")}
            value={profile.base_backup_dir ?? ""}
            onPick={() => void handlePickProfileBaseDir()}
          />
        )}
      </SettingGroup>

      <SettingGroup
        title={t("profilesTab.retentionTitle")}
        description={t(inFolder ? "profilesTab.chainProtection" : "profilesTab.sqlRetention")}
      >
        <SettingRow title={t("profilesTab.keepLastN")}>
          <input
            type="number"
            min={1}
            max={100}
            className={`${inputClass} w-24`}
            aria-label={t("profilesTab.keepLastN")}
            value={profile.retention_max_backups ?? 5}
            onChange={(e) => update({ retention_max_backups: Math.max(1, parseInt(e.target.value, 10) || 1) })}
          />
        </SettingRow>
        <SettingRow title={t("profilesTab.maxAgeDays")} description={t("profilesTab.maxAgeDaysDesc")}>
          <input
            type="number"
            min={0}
            max={365}
            className={`${inputClass} w-24`}
            aria-label={t("profilesTab.maxAgeDays")}
            value={profile.retention_max_days ?? 0}
            onChange={(e) => update({ retention_max_days: Math.max(0, parseInt(e.target.value, 10) || 0) })}
          />
        </SettingRow>
      </SettingGroup>
    </div>
  );
};

export const ProfilesTab: React.FC<{ state: BackupRestoreState }> = ({ state }) => {
  const { t } = useTranslation("backup");
  const {
    editingProfile,
    enforcingRetentionId,
    handleDeleteProfile,
    handleEditProfile,
    handleEnforceRetention,
    handleNewProfile,
    handleRunProfile,
    isBusy,
    isLoadingProfiles,
    isPostgres,
    loadProfiles,
    profileActionError,
    profileActionSuccess,
    profiles,
    runningProfileId,
  } = state;

  const frequency = (profile: BackupProfile) => {
    if (!profile.schedule_enabled) return t("profilesTab.badgeOff");
    if (profile.schedule_interval_hours === 1) return t("profilesTab.badgeHourly");
    if (profile.schedule_interval_hours === 24) return t("profilesTab.badgeDaily");
    if (profile.schedule_interval_hours === 168) return t("profilesTab.badgeWeekly");
    return t("profilesTab.badgeEveryNh", { hours: profile.schedule_interval_hours });
  };
  const format = (profile: BackupProfile) =>
    profile.backup_format === "directory"
      ? [
          `${t("profilesTab.formatStructuredShort")} (${(profile.compression || "zstd").toUpperCase()})`,
          profile.structured_type === "differential" && t("profilesTab.badgeDifferential"),
        ]
      : ["SQL"];

  return (
    <div className="space-y-4">
      {profileActionError && (
        <div
          role="alert"
          aria-live="assertive"
          className="sticky top-0 z-10 p-3.5 rounded-lg border border-danger/40 bg-surface shadow-pop text-danger text-xs flex items-start gap-2.5"
        >
          <AlertCircle className="w-4 h-4 shrink-0" />
          <div className="flex-1 min-w-0 select-text">
            <span className="font-semibold block mb-0.5">{t("profilesTab.errorHeader")}</span>
            <span className="text-[11px] text-fg break-words">{profileActionError}</span>
          </div>
        </div>
      )}
      {profileActionSuccess && (
        <div
          role="status"
          aria-live="polite"
          className="sticky top-0 z-10 p-3 rounded-lg border border-line-strong bg-surface shadow-pop text-xs text-fg flex items-start gap-2.5"
        >
          <CheckCircle2 className="w-4 h-4 text-success shrink-0" />
          <span className="flex-1 min-w-0">
            <span className="sr-only">{t("profilesTab.successHeader")}: </span>
            {profileActionSuccess}
          </span>
        </div>
      )}

      {editingProfile ? (
        <ProfileEditor state={state} profile={editingProfile} />
      ) : (
        <>
          <div className="flex flex-wrap items-center justify-between gap-2">
            <p className="flex-1 min-w-[220px] text-[11px] text-fg-muted">
              {t(isPostgres ? "profilesTab.scheduleScopePg" : "profilesTab.scheduleScope")}
            </p>
            <div className="flex items-center gap-1">
              <button type="button" onClick={() => void loadProfiles()} disabled={isLoadingProfiles} className={ghostBtn}>
                <RefreshCw className={`w-3.5 h-3.5 ${isLoadingProfiles ? "animate-spin" : ""}`} />
                {t("profilesTab.refresh")}
              </button>
              {profiles.length > 0 && (
                <button type="button" onClick={handleNewProfile} disabled={isBusy} className={primaryBtn}>
                  <Plus className="w-3.5 h-3.5" />
                  {t("profilesTab.newProfile")}
                </button>
              )}
            </div>
          </div>

          {isLoadingProfiles && profiles.length === 0 ? (
            <div className="py-12 flex justify-center">
              <Spinner className="w-6 h-6" />
            </div>
          ) : profiles.length === 0 ? (
            <EmptyState
              icon={<Calendar className="w-8 h-8" />}
              title={t("profilesTab.emptyTitle")}
              description={t("profilesTab.emptyDesc")}
              action={
                <button type="button" onClick={handleNewProfile} className={primaryBtn}>
                  <Plus className="w-3.5 h-3.5" />
                  {t("profilesTab.createFirst")}
                </button>
              }
            />
          ) : (
            <ul className="rounded-lg border border-line bg-raised divide-y divide-line">
              {profiles.map((profile) => (
                <li key={profile.id} className="px-4 py-3 space-y-2" data-profile={profile.id}>
                  <div className="flex flex-wrap items-start justify-between gap-x-4 gap-y-2">
                    <div className="flex-1 min-w-[220px]">
                      <div className="flex items-center gap-2 text-xs font-medium text-fg">
                        <span
                          className={`w-1.5 h-1.5 rounded-full shrink-0 ${profile.schedule_enabled ? "bg-success" : "bg-fg-subtle"}`}
                        />
                        {profile.name}
                      </div>
                      <p className="mt-0.5 text-[11px] text-fg-muted">
                        {[
                          profile.server_database ? `${profile.server_database}.${profile.database}` : profile.database,
                          frequency(profile),
                          ...format(profile),
                          profile.retention_max_backups &&
                            t("profilesTab.copiesCount", { count: profile.retention_max_backups }),
                          profile.retention_max_days && t("profilesTab.maxDaysSuffix", { days: profile.retention_max_days }),
                        ]
                          .filter(Boolean)
                          .join(" · ")}
                      </p>
                      <p className="mt-0.5 text-[11px] font-mono text-fg-muted break-all">{profile.target_dir}</p>
                    </div>
                    <div className="flex items-center gap-0.5">
                      <button
                        type="button"
                        onClick={() => void handleRunProfile(profile)}
                        disabled={isBusy}
                        className={`${secondaryBtn} mr-1`}
                        title={t("profilesTab.runNowTitle")}
                      >
                        {runningProfileId === profile.id ? (
                          <Loader2 className="w-3.5 h-3.5 animate-spin" />
                        ) : (
                          <Play className="w-3.5 h-3.5" />
                        )}
                        {t("profilesTab.runBtn")}
                      </button>
                      <button
                        type="button"
                        onClick={() => handleEditProfile(profile)}
                        disabled={isBusy}
                        className={iconBtn}
                        title={t("profilesTab.editProfileTitle")}
                        aria-label={`${t("profilesTab.editProfileTitle")}: ${profile.name}`}
                      >
                        <Edit3 className="w-3.5 h-3.5" />
                      </button>
                      <button
                        type="button"
                        onClick={() => handleDeleteProfile(profile)}
                        disabled={isBusy}
                        className={`${dangerGhostBtn} disabled:opacity-40`}
                        title={t("profilesTab.deleteProfileTitle")}
                        aria-label={`${t("profilesTab.deleteProfileTitle")}: ${profile.name}`}
                      >
                        <Trash2 className="w-3.5 h-3.5" />
                      </button>
                    </div>
                  </div>
                  <div className="flex flex-wrap items-center justify-between gap-2 text-[11px] text-fg-muted">
                    {profile.last_run_at ? (
                      <span className="flex items-center gap-1.5">
                        {profile.last_status === "success" ? (
                          <CheckCircle2 className="w-3.5 h-3.5 text-success" />
                        ) : profile.last_status === "failed" ? (
                          <AlertCircle className="w-3.5 h-3.5 text-danger" />
                        ) : (
                          <Loader2 className="w-3.5 h-3.5 animate-spin" />
                        )}
                        {t("profilesTab.lastRun")}: {new Date(profile.last_run_at).toLocaleString(uiLocale())},{" "}
                        {t(
                          profile.last_status === "success"
                            ? "profilesTab.statusSuccess"
                            : profile.last_status === "failed"
                              ? "profilesTab.statusFailed"
                              : "profilesTab.statusRunning",
                        )}
                      </span>
                    ) : (
                      <span>{t("profilesTab.neverRun")}</span>
                    )}
                    <button
                      type="button"
                      onClick={() => void handleEnforceRetention(profile)}
                      disabled={isBusy}
                      className={ghostBtn}
                      title={t("profilesTab.retentionTitleAttr")}
                    >
                      {enforcingRetentionId === profile.id ? (
                        <Loader2 className="w-3.5 h-3.5 animate-spin" />
                      ) : (
                        <ShieldCheck className="w-3.5 h-3.5" />
                      )}
                      {t("profilesTab.retentionBtn")}
                    </button>
                  </div>
                </li>
              ))}
            </ul>
          )}
        </>
      )}
    </div>
  );
};
