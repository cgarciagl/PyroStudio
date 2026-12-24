import { useCallback, useRef, useState } from "react";
import type { Rectangle } from "@glideapps/glide-data-grid";
import { dbService } from "../../services/tauriDb";
import { useUIStore } from "../../stores/uiStore";
import i18n from "../../i18n";
import type { QueryExecutionResult, TableDataResult } from "../../types/database";

/** Below this estimate the exact COUNT(*) runs automatically in the background. */
const EXACT_COUNT_AUTO_LIMIT = 1_000_000;

interface TableDataLoaderParams {
  database: string;
  table: string;
  externalData: TableDataResult | QueryExecutionResult | null | undefined;
  onRefresh: (() => void) | undefined;
  infiniteScroll: boolean;
  sortColumn: string | null;
  sortDirection: "ASC" | "DESC" | null;
  serverFilter: string;
  isServerFilterActive: boolean;
}

/**
 * Table data fetching: paged or continuous (infinite scroll) loading, the
 * deferred exact row count and stale-response protection via a fetch id.
 */
export function useTableDataLoader({
  database,
  table,
  externalData,
  onRefresh,
  infiniteScroll,
  sortColumn,
  sortDirection,
  serverFilter,
  isServerFilterActive,
}: TableDataLoaderParams) {
  const [dataResult, setDataResult] = useState<TableDataResult | null>(null);
  const [isCountingRows, setIsCountingRows] = useState(false);
  const [isLoading, setIsLoading] = useState(false);
  const [hasMore, setHasMore] = useState(false);
  const [isLoadingMore, setIsLoadingMore] = useState(false);
  const [nextOffset, setNextOffset] = useState<number>(0);
  const [lastPkValues, setLastPkValues] = useState<any[] | null>(null);
  const activeFetchIdRef = useRef<number>(0);
  // Synchronous re-entrancy guard for infinite scroll (React state lags behind fast scroll events).
  const isLoadingMoreRef = useRef(false);
  // Reuse an exact count across page turns of the same (database, table, filter)
  // so paging never re-runs COUNT(*) or reverts a user-requested exact count.
  const exactCountCacheRef = useRef<{ key: string; total: number } | null>(null);

  /** Size of the whole table, once known: tells whether counting a filter is cheap. */
  const tableSizeRef = useRef<{ key: string; total: number } | null>(null);
  const noteTableSize = (filterSql: string | null, total: number | null | undefined) => {
    if (!filterSql && total != null) tableSizeRef.current = { key: `${database}\0${table}`, total };
  };
  /** A filter may scan the whole table, so it is counted alone only on tables known to be small. */
  const canAutoCount = (filterSql: string | null) =>
    !filterSql ||
    (tableSizeRef.current?.key === `${database}\0${table}` && tableSizeRef.current.total < EXACT_COUNT_AUTO_LIMIT);

  /** Runs the exact COUNT(*) off the critical path and patches the total in place. */
  const countExactRows = useCallback(
    async (filterSql: string | null, fetchId: number = activeFetchIdRef.current) => {
      if (!table || externalData) return;
      const cacheKey = `${database}\0${table}\0${filterSql ?? ""}`;
      setIsCountingRows(true);
      try {
        const total = await dbService.countTableRows(database, table, filterSql || undefined);
        if (fetchId !== activeFetchIdRef.current) return;
        exactCountCacheRef.current = { key: cacheKey, total };
        if (!filterSql) tableSizeRef.current = { key: `${database}\0${table}`, total };
        setDataResult((prev) =>
          prev ? { ...prev, total_rows: total, total_rows_estimated: false } : prev,
        );
      } catch (err) {
        console.error("Failed to count table rows:", err);
      } finally {
        if (fetchId === activeFetchIdRef.current) setIsCountingRows(false);
      }
    },
    [database, table, externalData],
  );

  const loadData = useCallback(
    async (
      offset: number,
      limit: number,
      orderBy: string | null = sortColumn,
      orderDir: "ASC" | "DESC" | null = sortDirection,
      filterSql: string | null = isServerFilterActive ? serverFilter : null,
      resetContinuous: boolean = true,
    ) => {
      if (externalData) {
        onRefresh?.();
        return;
      }
      if (!table) return;

      const fetchId = ++activeFetchIdRef.current;
      // Invalidates any in-flight chunk fetch: its finally no longer resets the flag, so do it here.
      isLoadingMoreRef.current = false;
      setIsLoadingMore(false);
      const cacheKey = `${database}\0${table}\0${filterSql ?? ""}`;
      if (resetContinuous) {
        exactCountCacheRef.current = null;
      }
      setIsLoading(true);
      try {
        if (infiniteScroll && resetContinuous) {
          const chunk = await dbService.fetchTableChunk({
            database,
            table,
            chunk_size: limit > 0 ? limit : 500,
            offset: 0,
            order_by: orderBy || undefined,
            order_dir: orderDir || undefined,
            filter_sql: filterSql || undefined,
            last_primary_key_values: undefined,
            include_total_count: true,
          });
          if (fetchId !== activeFetchIdRef.current) return;
          setDataResult({
            columns: chunk.columns,
            column_types: chunk.column_types,
            rows: chunk.rows,
            total_rows: chunk.total_rows ?? (chunk.has_more ? undefined : chunk.rows.length),
            total_rows_estimated: chunk.total_rows_estimated,
            limit: chunk.rows.length,
            offset: 0,
            execution_time_ms: chunk.execution_time_ms,
          });
          setIsCountingRows(false);
          noteTableSize(filterSql, chunk.total_rows);
          // Data is already on screen; the exact count runs afterwards. Huge tables
          // keep the instant estimate and count only on demand.
          const needsExactCount = chunk.total_rows_estimated
            ? (chunk.total_rows ?? 0) < EXACT_COUNT_AUTO_LIMIT
            : chunk.has_more && chunk.total_rows == null && canAutoCount(filterSql);
          if (needsExactCount) void countExactRows(filterSql, fetchId);
          setHasMore(chunk.has_more);
          setNextOffset(chunk.next_offset);
          setLastPkValues(chunk.next_primary_key_values ?? null);
        } else {
          const result = await dbService.queryTableData(
            database,
            table,
            limit,
            offset,
            orderBy || undefined,
            orderDir || undefined,
            filterSql || undefined,
          );
          if (fetchId !== activeFetchIdRef.current) return;
          const pageHasMore = Boolean(result.has_more);
          const cachedExact =
            !resetContinuous && exactCountCacheRef.current?.key === cacheKey
              ? exactCountCacheRef.current.total
              : undefined;

          let resolvedTotal: number | undefined;
          let resolvedEstimated: boolean;
          if (!pageHasMore && (offset === 0 || result.rows.length > 0)) {
            resolvedTotal = offset + result.rows.length;
            resolvedEstimated = false;
            exactCountCacheRef.current = { key: cacheKey, total: resolvedTotal };
          } else if (cachedExact !== undefined && cachedExact >= offset + result.rows.length) {
            resolvedTotal = cachedExact;
            resolvedEstimated = false;
          } else {
            // The backend sends null when it does not know the total.
            resolvedTotal = result.total_rows ?? undefined;
            resolvedEstimated = Boolean(result.total_rows_estimated);
          }

          setDataResult({
            ...result,
            total_rows: resolvedTotal,
            total_rows_estimated: resolvedEstimated,
            has_more: pageHasMore,
          });
          setHasMore(pageHasMore);
          setIsCountingRows(false);
          noteTableSize(filterSql, resolvedTotal);
          // Data is already on screen; the exact count runs afterwards. Huge tables
          // keep the instant estimate and count only on demand.
          const needsExactCount = resolvedEstimated
            ? (resolvedTotal ?? 0) < EXACT_COUNT_AUTO_LIMIT
            : pageHasMore && resolvedTotal === undefined && canAutoCount(filterSql);
          if (needsExactCount) void countExactRows(filterSql, fetchId);
        }
      } catch (err: any) {
        if (fetchId !== activeFetchIdRef.current) return;
        console.error("Failed to load table data:", err);
        useUIStore.getState().showAlert({
          title: i18n.t("messages:hooks.loadDataTitle"),
          message:
            typeof err === "string"
              ? err
              : err?.message || i18n.t("messages:hooks.loadDataFallback"),
          variant: "danger",
        });
      } finally {
        if (fetchId === activeFetchIdRef.current) {
          setIsLoading(false);
        }
      }
    },
    [
      externalData,
      onRefresh,
      database,
      table,
      sortColumn,
      sortDirection,
      isServerFilterActive,
      serverFilter,
      infiniteScroll,
      countExactRows,
    ],
  );

  const fetchNextChunk = useCallback(async () => {
    if (!infiniteScroll || !table || externalData || isLoading || isLoadingMoreRef.current || !hasMore) {
      return;
    }
    const fetchId = activeFetchIdRef.current;
    isLoadingMoreRef.current = true;
    setIsLoadingMore(true);
    try {
      const chunk = await dbService.fetchTableChunk({
        database,
        table,
        chunk_size: 500,
        offset: nextOffset,
        order_by: sortColumn || undefined,
        order_dir: sortDirection || undefined,
        filter_sql: isServerFilterActive ? serverFilter : undefined,
        last_primary_key_values: lastPkValues || undefined,
        include_total_count: false,
      });
      if (fetchId !== activeFetchIdRef.current) return;

      setDataResult((prev) => {
        if (!prev) return null;
        return {
          ...prev,
          rows: [...prev.rows, ...chunk.rows],
          execution_time_ms: chunk.execution_time_ms,
        };
      });
      setHasMore(chunk.has_more);
      setNextOffset(chunk.next_offset);
      setLastPkValues(chunk.next_primary_key_values ?? null);
    } catch (err) {
      console.warn("Error cargando bloque de filas continuo:", err);
    } finally {
      if (fetchId === activeFetchIdRef.current) {
        isLoadingMoreRef.current = false;
        setIsLoadingMore(false);
      }
    }
  }, [
    infiniteScroll,
    table,
    externalData,
    isLoading,
    isLoadingMore,
    hasMore,
    database,
    nextOffset,
    sortColumn,
    sortDirection,
    isServerFilterActive,
    serverFilter,
    lastPkValues,
  ]);

  const handleVisibleRegionChanged = useCallback(
    (range: Rectangle) => {
      if (!infiniteScroll || !hasMore || isLoadingMore || isLoading || !table || externalData) {
        return;
      }
      const loadedCount = dataResult?.rows?.length ?? 0;
      if (loadedCount === 0) return;

      const visibleBottom = range.y + range.height;
      if (visibleBottom >= loadedCount - 50 || visibleBottom >= loadedCount * 0.8) {
        fetchNextChunk();
      }
    },
    [
      infiniteScroll,
      hasMore,
      isLoadingMore,
      isLoading,
      table,
      externalData,
      dataResult?.rows?.length,
      fetchNextChunk,
    ],
  );

  const cancelLoad = useCallback(() => {
    activeFetchIdRef.current++;
    isLoadingMoreRef.current = false;
    setIsLoading(false);
    setIsLoadingMore(false);
    setIsCountingRows(false);
  }, []);

  return {
    dataResult,
    setDataResult,
    isCountingRows,
    isLoading,
    hasMore,
    isLoadingMore,
    countExactRows,
    loadData,
    cancelLoad,
    handleVisibleRegionChanged,
  };
}
