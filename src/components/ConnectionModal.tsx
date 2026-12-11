import React from "react";
import { useTranslation } from "react-i18next";
import {
  X,
  AlertCircle,
  CheckCircle2,
  Loader2,
  Zap,
  Trash2,
  Save,
  ArrowRight,
} from "lucide-react";
import {
  type ConnectionConfig,
  type SavedConnection,
  type ServerInfo,
} from "../types/database";
import { ConfirmModal } from "./ConfirmModal";
import { ghostBtn, iconBtn, modalHeader, modalTitle, primaryBtn } from "./ui/styles";

import { useConnectionForm } from "./connection/useConnectionForm";
import { ProfileList } from "./connection/ProfileList";
import { GeneralSection } from "./connection/GeneralSection";
import { EngineSection } from "./connection/EngineSection";
import { TransportSection } from "./connection/TransportSection";
import { SqliteFileSection } from "./connection/SqliteFileSection";
import { ServerSection } from "./connection/ServerSection";
import { TlsSection } from "./connection/TlsSection";

interface ConnectionModalProps {
  isOpen: boolean;
  onClose: () => void;
  onConnect: (config: ConnectionConfig) => Promise<void>;
  onTest: (config: ConnectionConfig) => Promise<ServerInfo>;
  isConnecting: boolean;
  initialProfile?: SavedConnection;
  startNew?: boolean;
  onProfilesUpdated?: () => void;
}



export const ConnectionModal: React.FC<ConnectionModalProps> = ({
  isOpen,
  onClose,
  onConnect,
  onTest,
  isConnecting,
  initialProfile,
  startNew,
  onProfilesUpdated,
}) => {
  const { t } = useTranslation("connection");
  const form = useConnectionForm({ isOpen, onConnect, onTest, initialProfile, startNew, onProfilesUpdated });
  const { savedProfiles, selectedProfileId, isEditingExisting, isTesting, vaultFallbackReason, handleSaveProfile, profileToDelete, setProfileToDelete, handleDeleteProfile, executeDeleteProfile, handleTest, handleSubmit } = form;

  if (!isOpen) return null;

  return (
    <div className="pyro-connection-overlay fixed inset-0 z-50 flex items-center justify-center p-4 bg-black/60 animate-in fade-in duration-150">
      <div className="pyro-connection-modal w-full max-w-4xl h-[640px] bg-surface border border-line rounded-xl shadow-modal overflow-hidden flex flex-col">
        {/* Header */}
        <div className={modalHeader}>
          <div>
            <h2 className={modalTitle}>{t("title")}</h2>
            <p className="text-[11px] text-fg-muted">
              {t("subtitle", { count: savedProfiles.length })}
            </p>
          </div>
          <button onClick={onClose} className={iconBtn} title={t("close")}>
            <X className="w-4 h-4" />
          </button>
        </div>

        {vaultFallbackReason && (
          <div className="px-5 py-2 border-b border-line flex items-start gap-2 text-xs text-fg-muted">
            <AlertCircle className="w-3.5 h-3.5 mt-0.5 shrink-0 text-warning" />
            <span>
              {t("vaultFallback.message")}
              <details className="mt-1">
                <summary className="cursor-pointer text-fg-subtle hover:text-fg">{t("vaultFallback.technicalDetail")}</summary>
                <code className="block mt-1 font-mono text-[11px] text-fg-subtle break-all">{vaultFallbackReason}</code>
              </details>
            </span>
          </div>
        )}

        <div className="flex-1 flex overflow-hidden">
          {/* Left column: saved profiles */}
          <ProfileList selectedProfileId={form.selectedProfileId} searchFilter={form.searchFilter} setSearchFilter={form.setSearchFilter} selectProfile={form.selectProfile} resetFormToNew={form.resetFormToNew} handleDeleteProfile={form.handleDeleteProfile} handleDuplicateProfile={form.handleDuplicateProfile} missingCredentials={form.missingCredentials} filteredProfiles={form.filteredProfiles} formatLastConnected={form.formatLastConnected} />

          {/* Right column: form */}
          <form onSubmit={handleSubmit} className="flex-1 flex flex-col min-w-0 bg-surface">
            <div className="flex-1 overflow-y-auto px-5 py-4 space-y-5">
              <div className="flex items-center justify-between">
                <span className="text-xs font-semibold text-fg">
                  {isEditingExisting ? t("form.editTitle") : t("form.newTitle")}
                </span>
                {isEditingExisting && selectedProfileId && (
                  <button
                    type="button"
                    onClick={() => handleDeleteProfile(selectedProfileId)}
                    className={`${ghostBtn} hover:text-danger`}
                  >
                    <Trash2 className="w-3 h-3" />
                    {t("form.delete")}
                  </button>
                )}
              </div>

              {/* General */}
              <GeneralSection savedProfiles={form.savedProfiles} profileName={form.profileName} setProfileName={form.setProfileName} environment={form.environment} setEnvironment={form.setEnvironment} readOnly={form.readOnly} setReadOnly={form.setReadOnly} folder={form.folder} setFolder={form.setFolder} />

              {/* Engine */}
              <EngineSection engine={form.engine} selectEngine={form.selectEngine} />

              {/* Transport */}
              <TransportSection tunnelUrl={form.tunnelUrl} setTunnelUrl={form.setTunnelUrl} tunnelUser={form.tunnelUser} setTunnelUser={form.setTunnelUser} tunnelPassword={form.tunnelPassword} setTunnelPassword={form.setTunnelPassword} tunnelToken={form.tunnelToken} setTunnelToken={form.setTunnelToken} tunnelEncodeBase64={form.tunnelEncodeBase64} setTunnelEncodeBase64={form.setTunnelEncodeBase64} tunnelTimeoutSec={form.tunnelTimeoutSec} setTunnelTimeoutSec={form.setTunnelTimeoutSec} generatedTokenSnippet={form.generatedTokenSnippet} setGeneratedTokenSnippet={form.setGeneratedTokenSnippet} copiedItem={form.copiedItem} handleGenerateTunnelToken={form.handleGenerateTunnelToken} copyToClipboard={form.copyToClipboard} sshHost={form.sshHost} setSshHost={form.setSshHost} sshPort={form.sshPort} setSshPort={form.setSshPort} sshUser={form.sshUser} setSshUser={form.setSshUser} sshAuthentication={form.sshAuthentication} setSshAuthentication={form.setSshAuthentication} sshPrivateKeyPath={form.sshPrivateKeyPath} setSshPrivateKeyPath={form.setSshPrivateKeyPath} showTunnelPassword={form.showTunnelPassword} setShowTunnelPassword={form.setShowTunnelPassword} hasSavedTunnelToken={form.hasSavedTunnelToken} isSqlite={form.isSqlite} engine={form.engine} transport={form.transport} setTransport={form.setTransport} TRANSPORT_OPTIONS={form.TRANSPORT_OPTIONS} />

              {/* SQLite file */}
              <SqliteFileSection filePath={form.filePath} setFilePath={form.setFilePath} isSqlite={form.isSqlite} transport={form.transport} pickSqliteFile={form.pickSqliteFile} />

              {/* Server */}
              <ServerSection isEditingExisting={form.isEditingExisting} host={form.host} setHost={form.setHost} port={form.port} setPort={form.setPort} user={form.user} setUser={form.setUser} password={form.password} setPassword={form.setPassword} database={form.database} setDatabase={form.setDatabase} role={form.role} setRole={form.setRole} legacyCharset={form.legacyCharset} setLegacyCharset={form.setLegacyCharset} showPassword={form.showPassword} setShowPassword={form.setShowPassword} hasSavedPassword={form.hasSavedPassword} workspaceActive={form.workspaceActive} isSqlite={form.isSqlite} transport={form.transport} engine={form.engine} pgDatabases={form.pgDatabases} isLoadingPgDatabases={form.isLoadingPgDatabases} pgDatabasesError={form.pgDatabasesError} handleFetchPgDatabases={form.handleFetchPgDatabases} />

              {/* TLS */}
              <TlsSection tlsConfigured={form.tlsConfigured} setTlsConfigured={form.setTlsConfigured} tlsEnabled={form.tlsEnabled} setTlsEnabled={form.setTlsEnabled} tlsCaCertPath={form.tlsCaCertPath} setTlsCaCertPath={form.setTlsCaCertPath} tlsVerifyCertificate={form.tlsVerifyCertificate} setTlsVerifyCertificate={form.setTlsVerifyCertificate} advancedSections={form.advancedSections} toggleSection={form.toggleSection} isSqlite={form.isSqlite} transport={form.transport} />
            </div>

            {/* Pinned feedback strip (always visible above footer regardless of form scroll) */}
            {(form.saveSuccessMsg || form.testResult) && (
              <div
                data-connection-feedback
                className="shrink-0 border-t border-line bg-canvas px-5 py-2.5 space-y-2 max-h-36 overflow-y-auto"
              >
                {form.saveSuccessMsg && (
                  <div
                    role="status"
                    aria-live="polite"
                    className="flex items-center gap-2 text-xs text-fg animate-in fade-in"
                  >
                    <CheckCircle2 className="w-3.5 h-3.5 text-success shrink-0" />
                    <span className="flex-1 min-w-0">{form.saveSuccessMsg}</span>
                  </div>
                )}

                {form.testResult && (
                  <div
                    role={form.testResult.success ? "status" : "alert"}
                    aria-live={form.testResult.success ? "polite" : "assertive"}
                    className="flex items-start gap-2 text-xs text-fg animate-in fade-in"
                  >
                    {form.testResult.success ? (
                      <CheckCircle2 className="w-3.5 h-3.5 text-success mt-0.5 shrink-0" />
                    ) : (
                      <AlertCircle className="w-3.5 h-3.5 text-danger mt-0.5 shrink-0" />
                    )}
                    <div className="flex-1 min-w-0 select-text">
                      <p className="break-words">{form.testResult.message}</p>
                      {form.testResult.serverInfo && (
                        <p className="mt-0.5 text-[11px] text-fg-muted font-mono tabular-nums">
                          {form.testResult.serverInfo.ping_ms} ms · {form.testResult.serverInfo.current_user}
                        </p>
                      )}
                      {form.testResult.serverInfo?.warnings?.map((warning) => (
                        <p key={warning} className="mt-1 flex items-start gap-1 text-[11px] text-fg-muted">
                          <AlertCircle className="w-3 h-3 mt-0.5 shrink-0 text-warning" />
                          <span>{warning}</span>
                        </p>
                      ))}
                    </div>
                    <button
                      type="button"
                      onClick={() => form.setTestResult(null)}
                      className={`${iconBtn} shrink-0`}
                      aria-label={t("close")}
                    >
                      <X className="w-3.5 h-3.5" />
                    </button>
                  </div>
                )}
              </div>
            )}

            {/* Footer */}
            <div className="shrink-0 px-5 py-3 flex items-center justify-between border-t border-line">
              <div className="flex items-center gap-1">
                <button type="button" onClick={handleTest} disabled={isTesting || isConnecting} className={ghostBtn}>
                  {isTesting ? <Loader2 className="w-3.5 h-3.5 animate-spin" /> : <Zap className="w-3.5 h-3.5" />}
                  {t("form.test")}
                </button>
                <button type="button" onClick={handleSaveProfile} className={ghostBtn}>
                  <Save className="w-3.5 h-3.5" />
                  {isEditingExisting ? t("form.saveChanges") : t("form.save")}
                </button>
              </div>
              <div className="flex items-center gap-1">
                <button type="button" onClick={onClose} className={ghostBtn}>
                  {t("form.cancel")}
                </button>
                <button type="submit" disabled={isConnecting || isTesting} className={primaryBtn}>
                  {isConnecting ? <Loader2 className="w-3.5 h-3.5 animate-spin" /> : <ArrowRight className="w-3.5 h-3.5" />}
                  {t("form.connect")}
                </button>
              </div>
            </div>
          </form>
        </div>
      </div>

      <ConfirmModal
        isOpen={!!profileToDelete}
        title={t("deleteModal.title")}
        message={t("deleteModal.message", { name: profileToDelete?.name ?? "" })}
        details={t("deleteModal.details")}
        confirmText={t("deleteModal.confirm")}
        variant="danger"
        onConfirm={executeDeleteProfile}
        onClose={() => setProfileToDelete(null)}
      />
    </div>
  );
};
