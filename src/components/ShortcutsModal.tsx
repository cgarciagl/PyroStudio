import React, { useState, useMemo } from "react";
import { SettingGroup, SettingRow } from "./settings/controls";
import { matchesQuery } from "./settings/searchText";
import { useTranslation } from "react-i18next";
import {
  Keyboard,
  Search,
} from "lucide-react";
import { secondaryBtn } from "./ui/styles";
import { Modal } from "./ui/Modal";

interface ShortcutsModalProps {
  isOpen: boolean;
  onClose: () => void;
}

interface ShortcutItem {
  category: string;
  action: string;
  description: string;
  keys: string[];
}

const isMac = typeof navigator !== "undefined" && /macintosh|mac os x/i.test(navigator.userAgent);
const modKey = isMac ? "⌘" : "Ctrl";

/** Every shortcut with its texts, optionally filtered by `search`. */
export function useShortcuts(search: string): ShortcutItem[] {
  const { t } = useTranslation("settings");

  const shortcutRegistry: ShortcutItem[] = useMemo(() => {
    const generalCat = t("shortcuts.categories.general");
    const editorCat = t("shortcuts.categories.editor");
    const tabsCat = t("shortcuts.categories.tabs");
    return [
      {
        category: generalCat,
        action: t("shortcuts.items.smartSearch.action"),
        description: t("shortcuts.items.smartSearch.description"),
        keys: [modKey, "K"],
      },
      {
        category: generalCat,
        action: t("shortcuts.items.globalPalette.action"),
        description: t("shortcuts.items.globalPalette.description"),
        keys: [modKey, "P"],
      },
      {
        category: generalCat,
        action: t("shortcuts.items.altPalette.action"),
        description: t("shortcuts.items.altPalette.description"),
        keys: [modKey, "Shift", "K"],
      },
      {
        category: generalCat,
        action: t("shortcuts.items.reopenTab.action"),
        description: t("shortcuts.items.reopenTab.description"),
        keys: ["Ctrl", "Shift", "T"],
      },
      {
        category: generalCat,
        action: t("shortcuts.items.settings.action"),
        description: t("shortcuts.items.settings.description"),
        keys: ["Ctrl", ","],
      },
      {
        category: generalCat,
        action: t("shortcuts.items.aiSettings.action"),
        description: t("shortcuts.items.aiSettings.description"),
        keys: ["Ctrl", "Shift", "A"],
      },
      {
        category: generalCat,
        action: t("shortcuts.items.viewShortcuts.action"),
        description: t("shortcuts.items.viewShortcuts.description"),
        keys: ["F1"],
      },
      {
        category: editorCat,
        action: t("shortcuts.items.runQuery.action"),
        description: t("shortcuts.items.runQuery.description"),
        keys: ["Ctrl", "Enter"],
      },
      {
        category: editorCat,
        action: t("shortcuts.items.explainPlan.action"),
        description: t("shortcuts.items.explainPlan.description"),
        keys: ["Ctrl", "Shift", "Enter"],
      },
      {
        category: editorCat,
        action: t("shortcuts.items.explainPlanAlt.action"),
        description: t("shortcuts.items.explainPlanAlt.description"),
        keys: ["Alt", "X"],
      },
      {
        category: editorCat,
        action: t("shortcuts.items.cancelQuery.action"),
        description: t("shortcuts.items.cancelQuery.description"),
        keys: ["Esc"],
      },
      {
        category: editorCat,
        action: t("shortcuts.items.queryHistory.action"),
        description: t("shortcuts.items.queryHistory.description"),
        keys: ["Ctrl", "H"],
      },
      {
        category: editorCat,
        action: t("shortcuts.items.favorites.action"),
        description: t("shortcuts.items.favorites.description"),
        keys: ["Ctrl", "S"],
      },
      {
        category: editorCat,
        action: t("shortcuts.items.fontZoom.action"),
        description: t("shortcuts.items.fontZoom.description"),
        keys: ["Ctrl", "+ / − / 0"],
      },
      {
        category: tabsCat,
        action: t("shortcuts.items.closeTab.action"),
        description: t("shortcuts.items.closeTab.description"),
        keys: ["Ctrl", "W"],
      },
      {
        category: tabsCat,
        action: t("shortcuts.items.middleClickClose.action"),
        description: t("shortcuts.items.middleClickClose.description"),
        keys: [t("shortcuts.keys.middleClick")],
      },
    ];
  }, [t]);

  return useMemo(
    () =>
      search.trim()
        ? shortcutRegistry.filter((s) => matchesQuery(search, s.action, s.description, s.keys.join(" + "), s.keys.join("+")))
        : shortcutRegistry,
    [search, shortcutRegistry],
  );
}

/** Shortcuts by category. Plain list: whoever shows it provides the search. */
export const ShortcutsTable: React.FC<{ shortcuts: ShortcutItem[] }> = ({ shortcuts }) => {
  const categories = Array.from(new Set(shortcuts.map((s) => s.category)));
  return (
    <>
      {categories.map((category) => (
        <SettingGroup key={category} title={category}>
          {shortcuts
            .filter((s) => s.category === category)
            .map((item) => (
              <SettingRow key={`${item.action}-${item.keys.join("+")}`} title={item.action} description={item.description}>
                <div className="flex items-center gap-1">
                  {item.keys.map((k, i) => (
                    <React.Fragment key={k}>
                      {i > 0 && <span className="text-[11px] text-fg-subtle font-mono">+</span>}
                      <kbd className="px-2 py-1 text-[11px] font-mono font-semibold text-fg bg-surface border border-line-strong rounded">
                        {k}
                      </kbd>
                    </React.Fragment>
                  ))}
                </div>
              </SettingRow>
            ))}
        </SettingGroup>
      ))}
    </>
  );
};

/** Shortcuts with their own search box, for the F1 dialog. */
export const ShortcutsList: React.FC = () => {
  const { t } = useTranslation("settings");
  const [search, setSearch] = useState("");
  const shortcuts = useShortcuts(search);

  return (
    <div className="flex flex-col h-full overflow-hidden">
      {/* Search Filter */}
      <div className="px-6 py-3 border-b border-line bg-canvas shrink-0">
        <div className="relative">
          <Search className="w-4 h-4 text-fg-subtle absolute left-3 top-2.5" />
          <input
            type="text"
            value={search}
            onChange={(e) => setSearch(e.target.value)}
            placeholder={t("shortcuts.searchPlaceholder")}
            className="w-full pl-9 pr-4 py-1.5 text-xs bg-raised border border-line rounded-md text-fg placeholder:text-fg-subtle focus:outline-none focus:border-accent transition-colors"
          />
        </div>
      </div>

      {/* Body / Categorized List */}
      <div className="flex-1 overflow-y-auto p-6 space-y-6">
        {shortcuts.length === 0 ? (
          <div className="text-center py-8 text-fg-subtle text-xs">
            {t("shortcuts.emptySearch", { query: search })}
          </div>
        ) : (
          <ShortcutsTable shortcuts={shortcuts} />
        )}
      </div>
    </div>
  );
};

export const ShortcutsModal: React.FC<ShortcutsModalProps> = ({
  isOpen,
  onClose,
}) => {
  const { t } = useTranslation("settings");

  React.useEffect(() => {
    if (!isOpen) return;
    const handleKeyDown = (e: KeyboardEvent) => {
      if (e.key === "Escape") {
        onClose();
      }
    };
    window.addEventListener("keydown", handleKeyDown);
    return () => window.removeEventListener("keydown", handleKeyDown);
  }, [isOpen, onClose]);

  if (!isOpen) return null;

  return (
    <Modal
      isOpen={true}
      onClose={onClose}
      title={<>{t("shortcuts.modalTitle")}</>}
      subtitle={<>{t("shortcuts.modalSubtitle")}</>}
      icon={<Keyboard className="w-5 h-5" />}
      size="md"
      className="max-h-[85vh]"
      bodyClassName="flex flex-col overflow-hidden"
    >
      <ShortcutsList />
      <div className="px-6 py-3 border-t border-line bg-surface flex items-center justify-between text-[11px] text-fg-muted font-mono">
        <span>{t("shortcuts.tipBefore")} <kbd className="px-1.5 py-0.5 bg-raised rounded border border-line-strong text-fg">Ctrl+P</kbd></span>
        <button
          onClick={onClose}
          className={secondaryBtn}
        >
          {t("shortcuts.close")}
        </button>
      </div>
    </Modal>
  );
};
