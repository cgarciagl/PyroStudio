export interface CopilotTabTitleOptions {
  /** Short title suggested directly by the AI model, when available. */
  suggestedTitle?: string | null;
  /** Natural-language request entered by the user. */
  request?: string | null;
  /** Generated, optimized, or corrected SQL statement. */
  sql?: string | null;
  /** Which copilot workflow produced the SQL. */
  kind?: "generate" | "optimize" | "fix";
  /** Current database name, used only as last-resort fallback. */
  database?: string;
  /** Localized short labels for optimize/fix tabs. */
  labels?: {
    optimized?: string;
    fixed?: string;
  };
}

const MAX_TAB_TITLE_LEN = 38;

function cleanAndTruncate(raw: string, maxLen = MAX_TAB_TITLE_LEN): string {
  const firstLine =
    raw
      .split(/\r?\n/)
      .map((line) => line.trim())
      .find(Boolean) ?? "";
  const cleaned = firstLine
    .replace(/^["'`«“]+|["'`»”]+$/g, "")
    .replace(/\s+/g, " ")
    .replace(/[.?!:;]+$/, "")
    .trim();

  if (!cleaned) return "";

  const capitalized = cleaned.charAt(0).toUpperCase() + cleaned.slice(1);
  if (capitalized.length <= maxLen) return capitalized;

  const sliced = capitalized.slice(0, maxLen - 1);
  const lastSpace = sliced.lastIndexOf(" ");
  const cut = lastSpace >= Math.floor(maxLen * 0.55) ? sliced.slice(0, lastSpace) : sliced;
  return `${cut.trimEnd()}…`;
}

function stripLeadingSqlComments(sql: string): string {
  let text = sql.trim();
  while (true) {
    if (text.startsWith("--")) {
      const nl = text.indexOf("\n");
      text = nl === -1 ? "" : text.slice(nl + 1).trimStart();
    } else if (text.startsWith("/*")) {
      const end = text.indexOf("*/");
      text = end === -1 ? "" : text.slice(end + 2).trimStart();
    } else {
      break;
    }
  }
  return text;
}

function extractSqlSummary(sql: string): { verb?: string; target?: string } {
  const clean = stripLeadingSqlComments(sql);
  if (!clean) return {};

  const ident = `(?:[\`"\\[]?[a-zA-Z0-9_]+[\`"\\]]?\\.)?[\`"\\[]?([a-zA-Z0-9_]+)[\`"\\]]?`;

  const createViewMatch = clean.match(
    new RegExp(`^CREATE\\s+(?:OR\\s+REPLACE\\s+)?VIEW\\s+(?:IF\\s+NOT\\s+EXISTS\\s+)?${ident}`, "i"),
  );
  if (createViewMatch?.[1]) return { verb: "VIEW", target: createViewMatch[1] };

  const createTableMatch = clean.match(
    new RegExp(`^CREATE\\s+(?:TEMP(?:ORARY)?\\s+)?TABLE\\s+(?:IF\\s+NOT\\s+EXISTS\\s+)?${ident}`, "i"),
  );
  if (createTableMatch?.[1]) return { verb: "CREATE", target: createTableMatch[1] };

  const alterTableMatch = clean.match(new RegExp(`^ALTER\\s+TABLE\\s+${ident}`, "i"));
  if (alterTableMatch?.[1]) return { verb: "ALTER", target: alterTableMatch[1] };

  const insertMatch = clean.match(new RegExp(`^INSERT\\s+(?:OR\\s+\\w+\\s+)?(?:IGNORE\\s+)?INTO\\s+${ident}`, "i"));
  if (insertMatch?.[1]) return { verb: "INSERT", target: insertMatch[1] };

  const updateMatch = clean.match(new RegExp(`^UPDATE\\s+(?:LOW_PRIORITY\\s+)?(?:IGNORE\\s+)?${ident}`, "i"));
  if (updateMatch?.[1]) return { verb: "UPDATE", target: updateMatch[1] };

  const deleteMatch = clean.match(new RegExp(`^DELETE\\s+FROM\\s+${ident}`, "i"));
  if (deleteMatch?.[1]) return { verb: "DELETE", target: deleteMatch[1] };

  const fromMatch = clean.match(new RegExp(`\\bFROM\\s+${ident}`, "i"));
  const verbMatch = clean.match(/^([a-zA-Z]+)/);
  const rawVerb = verbMatch?.[1]?.toUpperCase();
  const verb = rawVerb === "WITH" ? "SELECT" : rawVerb;

  return { verb, target: fromMatch?.[1] };
}

/**
 * Produces a concise, descriptive tab title for a query opened from the AI assistant.
 * Prefers the AI-suggested title, falls back to the user's request, then a SQL summary,
 * and finally `AI · <database>`.
 */
export function suggestCopilotTabTitle(options: CopilotTabTitleOptions): string {
  if (options.suggestedTitle) {
    const title = cleanAndTruncate(options.suggestedTitle);
    if (title) return title;
  }

  if (options.request) {
    const fromRequest = cleanAndTruncate(options.request);
    if (fromRequest) return fromRequest;
  }

  if (options.sql) {
    const { verb, target } = extractSqlSummary(options.sql);
    if (options.kind === "optimize" && options.labels?.optimized) {
      return cleanAndTruncate(target ? `${options.labels.optimized} · ${target}` : options.labels.optimized);
    }
    if (options.kind === "fix" && options.labels?.fixed) {
      return cleanAndTruncate(target ? `${options.labels.fixed} · ${target}` : options.labels.fixed);
    }
    if (verb && target) {
      return cleanAndTruncate(`${verb} ${target}`);
    }
    if (target) {
      return cleanAndTruncate(target);
    }
  }

  return options.database ? `AI · ${options.database}` : "AI";
}
