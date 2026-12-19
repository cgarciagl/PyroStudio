import React, { useState, useEffect, useMemo, useRef } from "react";
import { useTranslation } from "react-i18next";
import { Plus, Search, Star, X } from "lucide-react";
import type { SqlFavorite } from "../types/database";
import {
  FavoriteConflictError,
  FAVORITES_CHANGED_EVENT,
  favoritesStorage,
  newFavoriteId,
  type FavoriteInput,
} from "../services/favoritesStorage";
import { useUIStore } from "../stores/uiStore";
import { useSchemaStore } from "../stores/schemaStore";
import { useWorkspaceStore } from "../stores/workspaceStore";
import { openSavedQuery } from "./SavedQueriesFolder";
import { ObjectIcon } from "./objectIcons";
import { ConfirmModal } from "./ConfirmModal";
import { useSqlDialect } from "../services/sqlDialect";
import { EmptyState } from "./ui/Modal";
import { ghostBtn, iconBtn, inputClass, modalBackdrop, modalHeader, modalTitle, selectClass } from "./ui/styles";
import { uid } from "../utils/uid";
import { errorText } from "../utils/errors";
import { FavoritesList, type FavoriteGroup } from "./favorites/FavoritesList";
import { FavoriteDetail } from "./favorites/FavoriteDetail";
import { FavoriteForm, type FavoriteFormValues } from "./favorites/FavoriteForm";

const BUILT_IN_CATEGORY_IDS: Record<string, string> = {
  Diagnóstico: "diagnostics",
  Usuarios: "users",
  Reportes: "reports",
  Administración: "administration",
  Rendimiento: "performance",
  General: "general",
};
interface FavoritesModalProps {
  isOpen: boolean;
  onClose: () => void;
  onSelectQuery?: (sql: string, runImmediately?: boolean) => void;
  initialQueryToSave?: string;
  /** Active connection/database: new queries are saved there by default. */
  defaultConnectionId?: string;
  defaultDatabase?: string;
  /** Folder for new queries (when created from inside a query folder). */
  defaultFolder?: string;
  /** Suggested title when saving a query from a renamed tab. */
  defaultTitle?: string;
  /** Called after a successful save (e.g. to link the editor tab). */
  onSaved?: (fav: SqlFavorite) => void;
  /** Acoplado al panel derecho del editor en lugar de abrirse como modal. */
  docked?: boolean;
}

export const FavoritesModal: React.FC<FavoritesModalProps> = ({
  isOpen,
  onClose,
  onSelectQuery,
  initialQueryToSave,
  defaultConnectionId,
  defaultDatabase,
  defaultFolder,
  defaultTitle,
  onSaved,
  docked = false,
}) => {
  const { t } = useTranslation("favorites");
  /** Built-in category names are stored in Spanish; show them in the active language. */
  const categoryLabel = (c: string) => {
    const id = BUILT_IN_CATEGORY_IDS[c];
    return id ? t(`categories.${id}` as never) : c;
  };
  const databases = useSchemaStore((s) => s.databases);
  const canScope = !!(defaultConnectionId && defaultDatabase);
  const [scope, setScope] = useState<"db" | "all">(canScope ? "db" : "all");
  const [favorites, setFavorites] = useState<SqlFavorite[]>([]);
  const [selectedCategory, setSelectedCategory] = useState<string>("Todos");
  const [searchTerm, setSearchTerm] = useState("");
  const [selectedId, setSelectedId] = useState<string | null>(null);
  const [favoriteToDelete, setFavoriteToDelete] = useState<SqlFavorite | null>(null);

  // Create / edit form, shown in the detail pane (the list stays visible on wide layouts).
  const [isFormOpen, setIsFormOpen] = useState(false);
  const [editingId, setEditingId] = useState<string | null>(null);
  const [formConnectionId, setFormConnectionId] = useState<string | undefined>(undefined);
  const [form, setForm] = useState<FavoriteFormValues>({
    title: "",
    category: "General",
    description: "",
    sql: "",
    linked: false,
    database: "",
    folder: "",
  });

  const searchRef = useRef<HTMLInputElement>(null);
  const panelRef = useRef<HTMLDivElement>(null);

  const refreshList = () => {
    setFavorites(favoritesStorage.getFavorites());
  };

  const workspaceVersion = useWorkspaceStore((s) => s.version);

  useEffect(() => {
    if (isOpen) refreshList();
  }, [workspaceVersion]);

  // Saved/renamed/deleted elsewhere (explorer, Ctrl+S in another tab): keep the list fresh.
  useEffect(() => {
    if (!isOpen) return;
    window.addEventListener(FAVORITES_CHANGED_EVENT, refreshList);
    return () => window.removeEventListener(FAVORITES_CHANGED_EVENT, refreshList);
  }, [isOpen]);

  useEffect(() => {
    if (isOpen) {
      refreshList();
      if (initialQueryToSave && initialQueryToSave.trim()) {
        openCreateForm(initialQueryToSave);
      } else {
        // Focus the search box so the user can type right away (not the editor).
        setTimeout(() => searchRef.current?.focus(), 0);
      }
    }
  }, [isOpen, initialQueryToSave]);

  /** Escape closes one layer at a time: form, then search, then the panel. */
  const handleEscape = () => {
    if (isFormOpen) setIsFormOpen(false);
    else if (searchTerm) setSearchTerm("");
    else onClose();
  };

  // Escape with the focus outside the panel (modal just opened). Docked beside the
  // editor, Escape typed in the editor (e.g. to close the autocomplete) is ignored.
  useEffect(() => {
    if (!isOpen || docked) return;
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Escape" && !panelRef.current?.contains(document.activeElement)) handleEscape();
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [isOpen, docked, isFormOpen, searchTerm, onClose]);

  const isThisDb = (f: SqlFavorite) =>
    f.connectionId === defaultConnectionId && f.database === defaultDatabase;

  // Queries written for another engine are hidden (SHOW PROCESSLIST cannot run on SQLite).
  const engine = useSqlDialect().engine;
  const inScope = (f: SqlFavorite) =>
    favoritesStorage.fitsActiveEngine(f, engine) &&
    (!(scope === "db" && canScope) || !f.connectionId || isThisDb(f));

  /** Only categories that have queries in the current scope (empty chips were noise). */
  const categories = useMemo(() => {
    const used = new Set(favorites.filter(inScope).map((f) => f.category));
    return favoritesStorage.getCategories().filter((c) => c === "Todos" || used.has(c));
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [favorites, scope, canScope, defaultConnectionId, defaultDatabase, engine]);

  /** Every category, for the rename datalist. */
  const allCategories = useMemo(() => favoritesStorage.getCategories(), [favorites]);

  const scopeTotal = useMemo(
    () => favorites.filter(inScope).length,
    // eslint-disable-next-line react-hooks/exhaustive-deps
    [favorites, scope, canScope, defaultConnectionId, defaultDatabase, engine]
  );

  // A category that vanished from the scope would leave the list empty with no chip selected.
  useEffect(() => {
    if (!categories.includes(selectedCategory)) setSelectedCategory("Todos");
  }, [categories, selectedCategory]);

  const filteredFavorites = useMemo(() => {
    // While searching, look in every category: the chip should not hide matches.
    const found = favoritesStorage.searchFavorites(
      searchTerm,
      searchTerm.trim() ? "Todos" : selectedCategory
    );
    // "This database" also includes general queries (not tied to any database, e.g. the
    // built-in diagnostics like SHOW PROCESSLIST); queries of other databases are hidden.
    const scoped = found.filter(inScope);
    // Queries of this database first, then the general ones.
    return [...scoped].sort((a, b) => Number(isThisDb(b)) - Number(isThisDb(a)));
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [favorites, searchTerm, selectedCategory, scope, canScope, defaultConnectionId, defaultDatabase, engine]);


  /**
   * List sections. Browsing (no search, all categories): built-in diagnostics first as
   * "Acceso rápido", then the user's queries by category. Searching or filtering: every
   * match grouped by category.
   */
  const groups = useMemo<FavoriteGroup[]>(() => {
    const browsing = !searchTerm.trim() && selectedCategory === "Todos";
    const quick = browsing ? filteredFavorites.filter((f) => favoritesStorage.isPreset(f.id)) : [];
    const rest = browsing ? filteredFavorites.filter((f) => !favoritesStorage.isPreset(f.id)) : filteredFavorites;
    const byCategory = new Map<string, SqlFavorite[]>();
    for (const f of rest) byCategory.set(f.category, [...(byCategory.get(f.category) ?? []), f]);
    const out: FavoriteGroup[] = [];
    if (quick.length) out.push({ key: "__quick__", label: t("quickAccess"), quick: true, items: quick });
    for (const [cat, items] of byCategory) out.push({ key: cat, label: categoryLabel(cat), items });
    return out;
  }, [filteredFavorites, searchTerm, selectedCategory, t]);

  /** Visual order of the rows, for ↑/↓ and Enter. */
  const ordered = useMemo(() => groups.flatMap((g) => g.items), [groups]);
  const selected = ordered.find((f) => f.id === selectedId) ?? ordered[0] ?? null;

  // Keep the selected row visible while moving with the keyboard.
  useEffect(() => {
    if (!selected) return;
    panelRef.current
      ?.querySelector(`[data-favorite-id="${CSS.escape(selected.id)}"]`)
      ?.scrollIntoView({ block: "nearest" });
  }, [selected?.id]);

  const folderSuggestions = useMemo(() => {
    const dbName = form.database.trim();
    const set = new Set<string>();
    for (const f of favorites) {
      if (f.folder && (!dbName || f.database === dbName)) set.add(f.folder);
    }
    return [...set].sort((a, b) => a.localeCompare(b, undefined, { sensitivity: "base" }));
  }, [favorites, form.database]);

  if (!isOpen) return null;

  function openCreateForm(prefilledSql?: string) {
    setEditingId(null);
    setForm({
      title: defaultTitle?.trim() || "",
      category: "General",
      description: "",
      sql: prefilledSql || "",
      linked: canScope,
      database: defaultDatabase || "",
      folder: defaultFolder || "",
    });
    setFormConnectionId(defaultConnectionId);
    setIsFormOpen(true);
  }

  const openEditForm = (fav: SqlFavorite) => {
    setEditingId(fav.id);
    setForm({
      title: fav.title,
      category: fav.category,
      description: fav.description || "",
      sql: fav.sql,
      linked: !!fav.connectionId,
      database: fav.database || defaultDatabase || "",
      folder: fav.folder || "",
    });
    setFormConnectionId(fav.connectionId || defaultConnectionId);
    setIsFormOpen(true);
  };

  const showStorageError = (title: string, e: unknown) => {
    useUIStore.getState().showAlert({
      title,
      message: errorText(e),
      variant: "danger",
      icon: "alert",
    });
  };

  const persistForm = async (input: FavoriteInput, mode?: "overwrite" | "copy") => {
    try {
      await favoritesStorage.persistFavorite(input, mode);
      setIsFormOpen(false);
      refreshList();
      if (mode !== "copy" && input.id) {
        const saved = favoritesStorage.getFavorites().find((f) => f.id === input.id);
        if (saved) onSaved?.(saved);
        // Show what was just saved.
        setSelectedId(input.id);
      }
    } catch (e) {
      if (e instanceof FavoriteConflictError) {
        // External edit detected (other computer / text editor): never overwrite silently.
        useUIStore.getState().showConfirm({
          title: t("conflict.title"),
          message: t("conflict.message"),
          details: t("conflict.details"),
          variant: "warning",
          icon: "alert",
          confirmText: t("conflict.overwrite"),
          cancelText: t("conflict.saveCopy"),
          onConfirm: () => void persistForm(input, "overwrite"),
          onCancel: () => void persistForm(input, "copy"),
        });
        return;
      }
      showStorageError(t("conflict.saveError"), e);
    }
  };

  const renameFavorite = async (fav: SqlFavorite, title: string, category: string) => {
    const unchanged = title.trim() === fav.title && (category.trim() || "General") === fav.category;
    if (!unchanged) await persistForm({ ...fav, title, category });
  };

  const handleSaveForm = () => {
    const linked = form.linked && !!formConnectionId && !!form.database.trim();
    void persistForm({
      id: editingId || newFavoriteId(),
      title: form.title,
      category: form.category,
      sql: form.sql,
      description: form.description,
      connectionId: linked ? formConnectionId : undefined,
      database: linked ? form.database.trim() : undefined,
      folder: linked ? form.folder.trim() || undefined : undefined,
    });
  };

  const handleDelete = (fav: SqlFavorite) => {
    setFavoriteToDelete(fav);
  };

  const executeDeleteFavorite = async () => {
    if (!favoriteToDelete) return;
    try {
      setFavorites(await favoritesStorage.removeFavorite(favoriteToDelete.id));
    } catch (e) {
      showStorageError(
        e instanceof FavoriteConflictError
          ? t("conflict.deleteConflictError")
          : t("conflict.deleteError"),
        e
      );
      refreshList();
    }
    setFavoriteToDelete(null);
  };

  const runHere = (fav: SqlFavorite) => {
    if (onSelectQuery) {
      onSelectQuery(fav.sql, true);
      onClose();
    } else {
      runInNewTab(fav);
    }
  };

  const runInNewTab = (fav: SqlFavorite) => {
    useUIStore.getState().openTab({
      id: `query-${uid()}`,
      title: fav.title,
      type: "query",
      database: (isThisDb(fav) ? fav.database : undefined) || defaultDatabase || fav.database || "",
      queryContent: fav.sql,
      savedQueryId: fav.id,
      autoRun: true,
    });
    onClose();
  };

  /** Built-in queries cannot be deleted inside a workspace (they live in the app). */
  const canDelete = (fav: SqlFavorite) =>
    !(favoritesStorage.isPreset(fav.id) && !favoritesStorage.workspaceQuery(fav.id) && useWorkspaceStore.getState().isFolderMode());

  const metaOf = (fav: SqlFavorite): string[] => {
    const meta = [categoryLabel(fav.category), fav.database ? t("meta.database", { name: fav.database }) : t("meta.anyDatabase")];
    if (fav.folder) meta.push(t("meta.folder", { name: fav.folder }));
    if (favoritesStorage.isPreset(fav.id)) meta.push(t("meta.builtIn"));
    return meta;
  };

  const moveSelection = (delta: number) => {
    if (!ordered.length) return;
    const i = selected ? ordered.findIndex((f) => f.id === selected.id) : -1;
    const next = ordered[Math.max(0, Math.min(ordered.length - 1, i + delta))];
    setSelectedId(next.id);
  };

  const categoryNames = allCategories.filter((c) => c !== "Todos");
  const searching = searchTerm.trim() !== "";

  return (
    <div className={docked ? "h-full w-full" : modalBackdrop} onClick={docked ? undefined : onClose}>
      <div
        data-favorites-panel
        className={
          docked
            ? "@container h-full bg-surface flex flex-col overflow-hidden text-xs"
            : "@container bg-surface border border-line w-full max-w-4xl h-[85vh] rounded-xl shadow-modal flex flex-col overflow-hidden text-xs zoom-in-95"
        }
        onClick={(e) => e.stopPropagation()}
        onKeyDown={(e) => {
          // Keys typed here must not trigger the editor's shortcuts (Alt+X, Ctrl+S…).
          // That also keeps them from reaching window listeners, so Escape is handled here.
          e.stopPropagation();
          if (e.key === "Escape" && !e.defaultPrevented) {
            e.preventDefault();
            handleEscape();
          }
        }}
        ref={panelRef}
        role={docked ? "complementary" : "dialog"}
        aria-label={t("title")}
      >
        {/* Header: icon box + title + count, matching Modal.tsx */}
        <div className={modalHeader}>
          <div className="flex items-center gap-2.5 min-w-0">
            <div className="w-8 h-8 rounded-lg border border-line bg-raised flex items-center justify-center shrink-0">
              <ObjectIcon kind="queries" className="w-4 h-4" />
            </div>
            <div className="min-w-0">
              <h2 className={modalTitle}>{t("title")}</h2>
              <p className="text-[11px] text-fg-muted tabular-nums truncate">
                {searching || selectedCategory !== "Todos"
                  ? t("filteredCount", { filtered: filteredFavorites.length, total: scopeTotal })
                  : t("count", { count: scopeTotal })}
              </p>
            </div>
          </div>
          <div className="flex items-center gap-1 shrink-0">
            <button type="button" onClick={() => openCreateForm()} className={ghostBtn} title={t("newBtnTooltip")}>
              <Plus className="w-3.5 h-3.5" /> {t("newBtn")}
            </button>
            <button type="button" onClick={onClose} className={iconBtn} aria-label={t("closeAriaLabel")} title={t("closeTooltip")}>
              <X className="w-4 h-4" />
            </button>
          </div>
        </div>

        {/* Find: search first, then where and which category */}
        <div data-view-toolbar className="px-3 py-2 border-b border-line bg-surface flex flex-wrap items-center gap-2 shrink-0">
          <div className="relative flex-1 min-w-[12rem]">
            <Search className="w-3.5 h-3.5 absolute left-2.5 top-1/2 -translate-y-1/2 text-fg-subtle pointer-events-none" />
            <input
              ref={searchRef}
              type="search"
              value={searchTerm}
              onChange={(e) => setSearchTerm(e.target.value)}
              onKeyDown={(e) => {
                if (e.key === "ArrowDown" || e.key === "ArrowUp") {
                  e.preventDefault();
                  moveSelection(e.key === "ArrowDown" ? 1 : -1);
                  return;
                }
                // Enter: run the selected query here; Ctrl/Cmd+Enter: in a new tab.
                if (e.key !== "Enter" || !selected || isFormOpen) return;
                e.preventDefault();
                if (e.ctrlKey || e.metaKey) runInNewTab(selected);
                else runHere(selected);
              }}
              aria-label={t("toolbar.searchAriaLabel")}
              aria-controls="favorites-list"
              placeholder={t("toolbar.searchPlaceholder")}
              className={`${inputClass} pl-8 h-8`}
            />
          </div>
          {canScope && (
            <div role="radiogroup" aria-label={t("toolbar.scopeAriaLabel")} className="flex items-center h-8 rounded-md border border-line bg-canvas p-0.5 shrink-0">
              {(
                [
                  ["db", defaultDatabase, t("toolbar.scopeDbTooltip")],
                  ["all", t("toolbar.scopeAll"), t("toolbar.scopeAllTooltip")],
                ] as const
              ).map(([value, label, hint]) => (
                <button
                  key={value}
                  type="button"
                  role="radio"
                  aria-checked={scope === value}
                  onClick={() => setScope(value)}
                  title={hint}
                  className={`h-full px-2 rounded text-[11px] max-w-[10rem] truncate ${
                    scope === value ? "bg-hover text-fg font-medium" : "text-fg-muted hover:text-fg"
                  }`}
                >
                  {label}
                </button>
              ))}
            </div>
          )}
          {categories.length > 2 && (
            <select
              aria-label={t("toolbar.categoryAriaLabel")}
              value={selectedCategory}
              onChange={(e) => setSelectedCategory(e.target.value)}
              disabled={searching}
              title={searching ? t("toolbar.categorySearchTooltip") : t("toolbar.categoryFilterTooltip")}
              className={`${selectClass.replace("w-full", "w-auto")} max-w-[11rem] h-8 py-0`}
            >
              {categories.map((c) => (
                <option key={c} value={c}>
                  {c === "Todos" ? t("toolbar.allCategories") : categoryLabel(c)}
                </option>
              ))}
            </select>
          )}
        </div>

        {/* List + detail: side by side when there is room, stacked in the narrow dock */}
        <div className="flex-1 min-h-0 flex flex-col @2xl:flex-row">
          <div
            id="favorites-list"
            className={`bg-canvas overflow-y-auto border-b border-line @2xl:border-b-0 @2xl:border-r @2xl:w-[40%] @2xl:flex-none @2xl:max-h-none ${
              isFormOpen ? "hidden @2xl:block" : "flex-1 min-h-0"
            }`}
          >
            {ordered.length === 0 ? (
              <EmptyState
                icon={<Star className="w-6 h-6" />}
                title={searching ? t("empty.noMatches") : t("empty.noQueries")}
                description={
                  searching
                    ? scope === "db" && canScope
                      ? t("empty.noMatchesInDb", { db: defaultDatabase })
                      : t("empty.noMatchesHint")
                    : t("empty.noQueriesHint")
                }
                action={
                  searching && scope === "db" && canScope ? (
                    <button type="button" onClick={() => setScope("all")} className={ghostBtn}>
                      {t("empty.searchAllDbs")}
                    </button>
                  ) : !searching ? (
                    <button type="button" onClick={() => openCreateForm()} className={ghostBtn}>
                      <Plus className="w-3.5 h-3.5" /> {t("empty.newQuery")}
                    </button>
                  ) : undefined
                }
              />
            ) : (
              <FavoritesList
                groups={groups}
                selectedId={selected?.id ?? null}
                isThisDb={isThisDb}
                onSelect={(f) => setSelectedId(f.id)}
                onRun={(f) => runHere(f)}
                onRunInNewTab={runInNewTab}
              />
            )}
          </div>

          <div
            className={`min-w-0 bg-surface flex flex-col @2xl:flex-1 @2xl:min-h-0 @2xl:max-h-none ${
              isFormOpen ? "flex-1 min-h-0" : "max-h-[55%]"
            }`}
          >
            {isFormOpen ? (
              <FavoriteForm
                mode={editingId ? "edit" : "create"}
                values={form}
                canLink={!!formConnectionId}
                categories={categoryNames}
                databases={databases.map((d) => d.name)}
                folders={folderSuggestions}
                onChange={setForm}
                onSubmit={handleSaveForm}
                onCancel={() => setIsFormOpen(false)}
              />
            ) : selected ? (
              <FavoriteDetail
                fav={selected}
                meta={metaOf(selected)}
                filePath={favoritesStorage.workspaceQuery(selected.id)?.relPath}
                canDelete={canDelete(selected)}
                categories={categoryNames}
                onRun={() => runHere(selected)}
                onRunInNewTab={() => runInNewTab(selected)}
                onInsert={
                  onSelectQuery
                    ? () => {
                        onSelectQuery(selected.sql, false);
                        onClose();
                      }
                    : undefined
                }
                onOpen={() => {
                  openSavedQuery(selected, selected.database || defaultDatabase || "");
                  onClose();
                }}
                onEdit={() => openEditForm(selected)}
                onDelete={() => handleDelete(selected)}
                onRename={(title, category) => renameFavorite(selected, title, category)}
              />
            ) : null}
          </div>
        </div>

        {/* Keyboard hints, for discoverability */}
        <div className="px-3 py-1.5 border-t border-line bg-surface text-[11px] text-fg-subtle flex flex-wrap gap-x-3 gap-y-0.5 shrink-0">
          <span><kbd className="font-mono">↑↓</kbd> {t("hints.select")}</span>
          <span><kbd className="font-mono">Enter</kbd> {t("hints.run")}</span>
          <span><kbd className="font-mono">Ctrl+Enter</kbd> {t("hints.runNewTab")}</span>
          <span><kbd className="font-mono">Esc</kbd> {searching ? t("hints.clearSearch") : t("hints.close")}</span>
        </div>
      </div>

      <ConfirmModal
        isOpen={!!favoriteToDelete}
        title={t("deleteModal.title")}
        message={t("deleteModal.message", { title: favoriteToDelete?.title ?? "" })}
        details={favoriteToDelete?.sql}
        confirmText={t("deleteModal.confirm")}
        variant="danger"
        onConfirm={executeDeleteFavorite}
        onClose={() => setFavoriteToDelete(null)}
      />
    </div>
  );
};
