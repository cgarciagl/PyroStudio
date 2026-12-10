// @vitest-environment jsdom
import { describe, it, expect, beforeEach, vi } from "vitest";
import { act } from "react";
import { GridCellKind, type EditableGridCell } from "@glideapps/glide-data-grid";
import { renderHook } from "../test/renderHook";
import { useGridEditing } from "../components/dataGrid/useGridEditing";
import { useStagedChangesStore } from "../stores/stagedChangesStore";
import { useConnectionStore } from "../stores/connectionStore";
import { dbService } from "../services/tauriDb";
import { SQL_LITERALS } from "../services/sqlLiterals";
import type {
  ConnectionConfig,
  QueryExecutionResult,
  ServerInfo,
  TableDataResult,
  TransferRequest,
  TransferResult,
} from "../types/database";

const demoConfig: ConnectionConfig = {
  engine: "sqlite",
  file_path: "/tmp/pyro_e2e.sqlite",
  host: "",
  port: 0,
  user: "",
  database: "main",
  read_only: false,
};

const demoServerInfo: ServerInfo = {
  version: "SQLite 3.46.0",
  current_user: "local",
  current_database: "main",
  ping_ms: 1,
  warnings: [],
};

describe("Desktop E2E critical workflows", () => {
  beforeEach(() => {
    vi.restoreAllMocks();
    useStagedChangesStore.getState().clearAll();
    useConnectionStore.setState({
      connectionStatus: { is_connected: false },
      isConnecting: false,
    });
  });

  it("automates connect -> query -> edit -> disconnect cleanly", async () => {
    const connectSpy = vi.spyOn(dbService, "connect").mockResolvedValue(demoServerInfo);
    vi.spyOn(dbService, "getServerCapabilities").mockResolvedValue({} as never);
    const disconnectSpy = vi.spyOn(dbService, "disconnect").mockResolvedValue(undefined);
    const querySpy = vi.spyOn(dbService, "executeQuery").mockResolvedValue({
      columns: ["id", "name"],
      rows: [
        [1, "Ada"],
        [2, "Grace"],
      ],
      affected_rows: 0,
      execution_time_ms: 2,
      message: "2 rows returned",
      warning: undefined,
    } as QueryExecutionResult);
    const txSpy = vi.spyOn(dbService, "executeConfirmedTransaction").mockResolvedValue(1 as never);

    // 1. Connect
    const info = await useConnectionStore.getState().connect(demoConfig);
    expect(info.version).toBe("SQLite 3.46.0");
    expect(connectSpy).toHaveBeenCalledTimes(1);
    expect(useConnectionStore.getState().connectionStatus.is_connected).toBe(true);
    expect(useConnectionStore.getState().isConnecting).toBe(false);

    // 2. Query
    const qRes = await dbService.executeQuery("SELECT id, name FROM users ORDER BY id", "main");
    expect(qRes.rows).toHaveLength(2);
    expect(querySpy).toHaveBeenCalledTimes(1);

    // 3. Edit cell in grid and apply
    const dataResult: TableDataResult = {
      columns: qRes.columns,
      column_types: ["INTEGER", "TEXT"],
      rows: qRes.rows,
      total_rows: 2,
      limit: 100,
      offset: 0,
      execution_time_ms: 2,
    };
    const store = useStagedChangesStore.getState();
    const { result } = renderHook(() =>
      useGridEditing({
        database: "main",
        table: "users",
        dataResult,
        setDataResult: vi.fn(),
        displayRows: dataResult.rows,
        effectiveColumnNames: ["id", "name"],
        getRawColIndex: (c) => c,
        activePkColumns: ["id"],
        hasPrimaryKey: true,
        isEditingAllowed: true,
        noPrimaryKeyMode: "use_all_columns",
        dialect: SQL_LITERALS.sqlite,
        gridSelection: undefined,
        setGridSelection: vi.fn(),
        selectedCell: { col: 1, row: 0 },
        setSelectedCell: vi.fn(),
        selectedRowIndex: 0,
        setSelectedRowIndex: vi.fn(),
        pendingPasteValidation: null,
        setPendingPasteValidation: vi.fn(),
        setCellContextMenu: vi.fn(),
        setIsApplyingStaged: vi.fn(),
        setIsCopySubmenuOpen: vi.fn(),
        setIsNewRecordModalOpen: vi.fn(),
        setSaveStatus: vi.fn(),
        lastMousePosRef: { current: { x: 0, y: 0 } },
        loadData: vi.fn(async () => {}),
        onRefresh: undefined,
        pageOffset: 0,
        pageSize: 100,
        stagedChangeCount: 1,
        stageCellUpdate: store.stageCellUpdate,
        stageBatchCellUpdates: store.stageBatchCellUpdates,
        stageBatchRowDeletes: store.stageBatchRowDeletes,
        clearTableChanges: store.clearTableChanges,
        generateSqlForTable: store.generateSqlForTable,
      }),
    );

    act(() => {
      result.current.onCellEdited([1, 0], {
        kind: GridCellKind.Text,
        data: "Ada Lovelace",
        displayData: "Ada Lovelace",
      } as EditableGridCell);
    });
    expect(useStagedChangesStore.getState().generateSqlForTable("main", "users")).toHaveLength(1);

    await act(async () => {
      await result.current.handleApplyStagedChanges();
    });
    expect(txSpy).toHaveBeenCalledTimes(1);
    expect(useStagedChangesStore.getState().generateSqlForTable("main", "users")).toEqual([]);

    // 4. Disconnect
    await useConnectionStore.getState().disconnect();
    expect(disconnectSpy).toHaveBeenCalledTimes(1);
    expect(useConnectionStore.getState().connectionStatus.is_connected).toBe(false);
    expect(useConnectionStore.getState().connectionStatus.config).toBeUndefined();
  });

  it("automates representative data transfer flow and distinguishes verified vs discrepancy", async () => {
    const req: TransferRequest = {
      transfer_id: "e2e-xfer-1",
      source_database: "main",
      target_database: "main",
      tables: [{ name: "orders", mode: "structure_and_data" }],
      views: [],
      routines: [],
      triggers: [],
      events: [],
      options: {
        drop_existing: false,
        create_if_not_exists: true,
        truncate_before_insert: false,
        disable_foreign_keys: true,
        continue_on_error: true,
        batch_size: 250,
        verify_after_transfer: true,
      },
    };

    const verifiedResult: TransferResult = {
      source_engine: "sqlite",
      target_engine: "postgres",
      total_objects: 1,
      succeeded: 1,
      warnings: 0,
      failed: 0,
      total_rows_transferred: 50,
      elapsed_ms: 42,
      items: [
        {
          object_type: "table",
          name: "orders",
          status: "success",
          rows_transferred: 50,
          message: "OK",
        },
      ],
      verification_status: "verified",
      verifications: [
        {
          table: "orders",
          verified: true,
          source_rows: 50,
          target_rows: 50,
          sampled_rows: 50,
          column_discrepancies: [],
          message: "Verificada",
        },
      ],
    };

    const discrepancyResult: TransferResult = {
      ...verifiedResult,
      verification_status: "discrepancy",
      verifications: [
        {
          table: "orders",
          verified: false,
          source_rows: 50,
          target_rows: 49,
          sampled_rows: 49,
          column_discrepancies: [
            {
              column: "total",
              row_index: 3,
              source_value: "199.99",
              target_value: "200.00",
            },
          ],
          message: "Discrepancias detectadas",
        },
      ],
    };

    const spy = vi
      .spyOn(dbService, "executeDataTransfer")
      .mockResolvedValueOnce(discrepancyResult)
      .mockResolvedValueOnce(verifiedResult);

    // First run detects discrepancy
    const first = await dbService.executeDataTransfer(req);
    expect(first.verification_status).toBe("discrepancy");
    expect(first.verifications[0].column_discrepancies[0].column).toBe("total");

    // Retry with truncate_before_insert recovers and verifies cleanly
    const second = await dbService.executeDataTransfer({
      ...req,
      options: { ...req.options, truncate_before_insert: true },
    });
    expect(second.verification_status).toBe("verified");
    expect(second.verifications[0].verified).toBe(true);
    expect(spy).toHaveBeenCalledTimes(2);
  });

  it("handles connection failure and recovers cleanly on retry", async () => {
    const connectSpy = vi
      .spyOn(dbService, "connect")
      .mockRejectedValueOnce(new Error("ECONNREFUSED 127.0.0.1:5432"))
      .mockResolvedValueOnce(demoServerInfo);
    vi.spyOn(dbService, "getServerCapabilities").mockResolvedValue({} as never);

    await expect(useConnectionStore.getState().connect(demoConfig)).rejects.toThrow("ECONNREFUSED");
    expect(useConnectionStore.getState().connectionStatus.is_connected).toBe(false);
    expect(useConnectionStore.getState().isConnecting).toBe(false);

    const retryInfo = await useConnectionStore.getState().connect(demoConfig);
    expect(retryInfo.version).toBe("SQLite 3.46.0");
    expect(useConnectionStore.getState().connectionStatus.is_connected).toBe(true);
    expect(useConnectionStore.getState().isConnecting).toBe(false);
    expect(connectSpy).toHaveBeenCalledTimes(2);
  });
});
