// @vitest-environment jsdom
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { ProfilesTab } from "../ProfilesTab";
import type { BackupRestoreState } from "../useBackupRestore";
import type { BackupProfile } from "../../../types/database";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

const profile: BackupProfile = {
  id: "bp-1",
  name: "Nightly",
  connection_id: "c1",
  engine: "postgres",
  server_database: "shop",
  database: "public",
  target_dir: "/backups",
  backup_format: "sql",
  structured_type: "full",
  compression: "zstd",
  include_views: true,
  include_routines: true,
  include_triggers: true,
  schedule_enabled: true,
  schedule_interval_hours: 24,
  created_at: "2026-12-22T00:00:00Z",
};

const state = (overrides: Partial<BackupRestoreState>) =>
  ({
    databases: [{ name: "public" }],
    profiles: [profile],
    editingProfile: null,
    isPostgres: true,
    setEditingProfile: vi.fn(),
    ...overrides,
  }) as unknown as BackupRestoreState;

describe("ProfilesTab on PostgreSQL", () => {
  let container: HTMLDivElement;
  let root: Root;
  const render = (overrides: Partial<BackupRestoreState>) =>
    act(async () => root.render(<ProfilesTab state={state(overrides)} />));
  const options = () => [...container.querySelectorAll("option")].map((option) => option.value);

  beforeEach(() => {
    container = document.createElement("div");
    root = createRoot(container);
  });
  afterEach(() => act(async () => root.unmount()));

  it("shows the server database next to the schema", async () => {
    await render({});
    expect(container.textContent).toContain("shop.public");
    expect(container.textContent).not.toContain("ZSTD");
  });

  it("offers only the SQL file format, without directory options", async () => {
    await render({ editingProfile: profile });
    const values = options();
    expect(values).toContain("sql");
    expect(values).not.toContain("directory");
    expect(values).not.toContain("zstd");
  });

  it("keeps the directory format on MariaDB/MySQL", async () => {
    const editingProfile: BackupProfile = { ...profile, engine: "mysql", backup_format: "directory" };
    await render({ isPostgres: false, editingProfile });
    const values = options();
    expect(values).toEqual(expect.arrayContaining(["directory", "sql", "zstd", "differential"]));
  });
});
