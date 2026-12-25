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
import { Modal } from "./ui/Modal";
import { ghostBtn, iconBtn, primaryBtn, secondaryBtn } from "./ui/styles";

import { useConnectionForm } from "./connection/useConnectionForm";
import { IdentitySection } from "./connection/IdentitySection";
import { OrganizationSection } from "./connection/OrganizationSection";
import { EngineSection } from "./connection/EngineSection";
import { TransportSection } from "./connection/TransportSection";
import { DatabaseFileSection } from "./connection/DatabaseFileSection";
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

/**
 * Form of one connection, new or saved. The engine comes first because it decides the
 * other fields; what a direct connection does not need stays folded.
 */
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
  const { selectedProfileId, isEditingExisting, isTesting, vaultFallbackReason, handleSaveProfile, profileToDelete, setProfileToDelete, handleDeleteProfile, executeDeleteProfile, handleTest, handleSubmit } = form;

  return (
    <>
      <Modal
        isOpen={isOpen}
        onClose={onClose}
        title={isEditingExisting ? t("form.editTitle") : t("form.newTitle")}
        closeOnBackdrop={false}
        className="pyro-connection-modal"
        bodyClassName="flex flex-col"
      >
        {vaultFallbackReason && (
          <div className="shrink-0 px-5 py-2 border-b border-line flex items-start gap-2 text-xs text-fg-muted">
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

        <form onSubmit={handleSubmit} className="flex-1 min-h-0 flex flex-col">
          <div className="flex-1 min-h-0 overflow-y-auto px-5 py-4 space-y-4">
            <EngineSection engine={form.engine} selectEngine={form.selectEngine} />
            <DatabaseFileSection filePath={form.filePath} setFilePath={form.setFilePath} engine={form.engine} isFileEngine={form.isFileEngine} transport={form.transport} pickDatabaseFile={form.pickDatabaseFile} />
            <ServerSection isEditingExisting={form.isEditingExisting} host={form.host} setHost={form.setHost} port={form.port} setPort={form.setPort} user={form.user} setUser={form.setUser} password={form.password} setPassword={form.setPassword} database={form.database} setDatabase={form.setDatabase} role={form.role} setRole={form.setRole} legacyCharset={form.legacyCharset} setLegacyCharset={form.setLegacyCharset} showPassword={form.showPassword} setShowPassword={form.setShowPassword} hasSavedPassword={form.hasSavedPassword} workspaceActive={form.workspaceActive} isFileEngine={form.isFileEngine} transport={form.transport} engine={form.engine} pgDatabases={form.pgDatabases} isLoadingPgDatabases={form.isLoadingPgDatabases} pgDatabasesError={form.pgDatabasesError} handleFetchPgDatabases={form.handleFetchPgDatabases} />
            <IdentitySection profileName={form.profileName} setProfileName={form.setProfileName} environment={form.environment} setEnvironment={form.setEnvironment} />

            <div className="space-y-3 border-t border-line pt-3">
              {form.TRANSPORT_OPTIONS.length > 1 && <TransportSection tunnelUrl={form.tunnelUrl} setTunnelUrl={form.setTunnelUrl} tunnelUser={form.tunnelUser} setTunnelUser={form.setTunnelUser} tunnelPassword={form.tunnelPassword} setTunnelPassword={form.setTunnelPassword} tunnelToken={form.tunnelToken} setTunnelToken={form.setTunnelToken} tunnelEncodeBase64={form.tunnelEncodeBase64} setTunnelEncodeBase64={form.setTunnelEncodeBase64} tunnelTimeoutSec={form.tunnelTimeoutSec} setTunnelTimeoutSec={form.setTunnelTimeoutSec} generatedTokenSnippet={form.generatedTokenSnippet} setGeneratedTokenSnippet={form.setGeneratedTokenSnippet} copiedItem={form.copiedItem} handleGenerateTunnelToken={form.handleGenerateTunnelToken} copyToClipboard={form.copyToClipboard} sshHost={form.sshHost} setSshHost={form.setSshHost} sshPort={form.sshPort} setSshPort={form.setSshPort} sshUser={form.sshUser} setSshUser={form.setSshUser} sshAuthentication={form.sshAuthentication} setSshAuthentication={form.setSshAuthentication} sshPrivateKeyPath={form.sshPrivateKeyPath} setSshPrivateKeyPath={form.setSshPrivateKeyPath} showTunnelPassword={form.showTunnelPassword} setShowTunnelPassword={form.setShowTunnelPassword} hasSavedTunnelToken={form.hasSavedTunnelToken} isFileEngine={form.isFileEngine} engine={form.engine} transport={form.transport} setTransport={form.setTransport} TRANSPORT_OPTIONS={form.TRANSPORT_OPTIONS} />}
              <TlsSection tlsConfigured={form.tlsConfigured} setTlsConfigured={form.setTlsConfigured} tlsEnabled={form.tlsEnabled} setTlsEnabled={form.setTlsEnabled} tlsCaCertPath={form.tlsCaCertPath} setTlsCaCertPath={form.setTlsCaCertPath} tlsVerifyCertificate={form.tlsVerifyCertificate} setTlsVerifyCertificate={form.setTlsVerifyCertificate} advancedSections={form.advancedSections} toggleSection={form.toggleSection} isFileEngine={form.isFileEngine} transport={form.transport} />
              <OrganizationSection savedProfiles={form.savedProfiles} readOnly={form.readOnly} setReadOnly={form.setReadOnly} folder={form.folder} setFolder={form.setFolder} />
            </div>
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
          <div className="shrink-0 px-5 py-3 flex flex-wrap items-center justify-between gap-2 border-t border-line">
            <div className="flex items-center gap-1">
              <button type="button" onClick={handleTest} disabled={isTesting || isConnecting} className={ghostBtn}>
                {isTesting ? <Loader2 className="w-3.5 h-3.5 animate-spin" /> : <Zap className="w-3.5 h-3.5" />}
                {t("form.test")}
              </button>
              {isEditingExisting && selectedProfileId && (
                <button type="button" onClick={() => handleDeleteProfile(selectedProfileId)} className={`${ghostBtn} hover:text-danger`}>
                  <Trash2 className="w-3.5 h-3.5" />
                  {t("form.delete")}
                </button>
              )}
            </div>
            <div className="flex items-center gap-2">
              <button type="button" onClick={handleSaveProfile} className={secondaryBtn}>
                <Save className="w-3.5 h-3.5" />
                {t("form.saveOnly")}
              </button>
              <button type="submit" disabled={isConnecting || isTesting} className={primaryBtn}>
                {isConnecting ? <Loader2 className="w-3.5 h-3.5 animate-spin" /> : <ArrowRight className="w-3.5 h-3.5" />}
                {t("form.saveAndConnect")}
              </button>
            </div>
          </div>
        </form>
      </Modal>

      <ConfirmModal
        isOpen={!!profileToDelete}
        title={t("deleteModal.title")}
        message={t("deleteModal.message", { name: profileToDelete?.name ?? "" })}
        details={t("deleteModal.details")}
        confirmText={t("deleteModal.confirm")}
        variant="danger"
        onConfirm={async () => {
          await executeDeleteProfile();
          onClose();
        }}
        onClose={() => setProfileToDelete(null)}
      />
    </>
  );
};
