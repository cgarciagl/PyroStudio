import React, { useId } from "react";
import { useTranslation } from "react-i18next";
import { AlertTriangle, Trash2, Info } from "lucide-react";
import { Modal } from "./ui/Modal";
import { dangerBtn, primaryBtn, secondaryBtn } from "./ui/styles";

export interface ConfirmModalProps {
  isOpen: boolean;
  title: string;
  message: string;
  details?: string;
  confirmText?: string;
  cancelText?: string;
  hideCancel?: boolean;
  variant?: "danger" | "warning" | "primary" | "info";
  icon?: "trash" | "alert" | "info";
  onConfirm?: () => void;
  onClose: () => void;
  /** Optional third button; a `danger` one goes first and in red, away from the main action. */
  secondaryAction?: { text: string; onClick: () => void; danger?: boolean };
  /** Button that Enter presses. Risky dialogs start on «Cancelar» unless the main action is the safe one. */
  defaultAction?: "confirm" | "cancel";
}

export const ConfirmModal: React.FC<ConfirmModalProps> = ({
  isOpen,
  title,
  message,
  details,
  confirmText,
  cancelText,
  hideCancel = false,
  variant = "danger",
  icon,
  onConfirm,
  onClose,
  secondaryAction,
  defaultAction = variant === "danger" || variant === "warning" ? "cancel" : "confirm",
}) => {
  const { t } = useTranslation("modals");
  const messageId = useId();
  const resolvedCancelText = cancelText ?? t("confirm.cancel");
  const defaultConfirmText = hideCancel
    ? t("confirm.understood")
    : variant === "danger"
      ? t("confirm.delete")
      : t("confirm.confirm");

  const iconType = icon || (variant === "danger" ? "trash" : variant === "warning" ? "alert" : "info");
  // Semantic color lives on the icon only.
  const headerIcon =
    iconType === "trash" ? (
      <Trash2 className="w-4 h-4 text-danger" />
    ) : iconType === "alert" ? (
      <AlertTriangle className="w-4 h-4 text-warning" />
    ) : (
      <Info className="w-4 h-4 text-info" />
    );

  return (
    <Modal
      isOpen={isOpen}
      onClose={onClose}
      title={title}
      icon={headerIcon}
      size="sm"
      zIndex="z-[100]"
      describedBy={messageId}
      bodyClassName="p-5 space-y-3 text-xs text-fg"
      footer={
        <>
          {secondaryAction?.danger && (
            <button type="button" onClick={secondaryAction.onClick} className={`${secondaryBtn} text-danger`}>
              {secondaryAction.text}
            </button>
          )}
          {!hideCancel && (
            <button type="button" onClick={onClose} className={secondaryBtn} autoFocus={defaultAction === "cancel"}>
              {resolvedCancelText}
            </button>
          )}
          {secondaryAction && !secondaryAction.danger && (
            <button type="button" onClick={secondaryAction.onClick} className={secondaryBtn}>
              {secondaryAction.text}
            </button>
          )}
          <button
            type="button"
            onClick={() => {
              onConfirm?.();
              onClose();
            }}
            className={variant === "danger" ? dangerBtn : primaryBtn}
            autoFocus={hideCancel || defaultAction === "confirm"}
          >
            {confirmText || defaultConfirmText}
          </button>
        </>
      }
    >
      <p id={messageId} className="leading-relaxed" aria-live={variant === "danger" ? "assertive" : "polite"} aria-atomic="true">{message}</p>
      {details && (
        <div className="p-3 rounded-md font-mono text-[11px] break-all whitespace-pre-wrap max-h-32 overflow-y-auto border border-line bg-canvas text-fg-muted">
          {details}
        </div>
      )}
    </Modal>
  );
};
