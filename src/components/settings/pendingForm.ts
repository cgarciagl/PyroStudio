/** Settings forms with their own Save button expose this to the dialog that hosts them. */
export interface PendingForm {
  /** Saves the draft; false when it could not be saved (the form explains why). */
  save: () => Promise<boolean>;
}

export interface PendingFormProps {
  ref?: React.Ref<PendingForm>;
  /** Called when the draft starts or stops differing from what is saved. */
  onDirtyChange?: (dirty: boolean) => void;
}
