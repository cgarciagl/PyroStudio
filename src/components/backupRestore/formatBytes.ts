import { formatBytes as formatSize } from "../../utils/formatBytes";

/** Human-readable byte size (B, KB, MB, GB, TB) with up to two decimals. */
export const formatBytes = (bytes: number): string => formatSize(bytes, 2);
