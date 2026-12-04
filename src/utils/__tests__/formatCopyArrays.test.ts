import { describe, expect, it } from "vitest";
import { exportToPhpArray, exportToTsArray } from "../formatCopy";

describe("PHP/TS array export (#67)", () => {
  const columns = ["it's", "data"];
  const rows = [[1, { a: 1, b: "x" }]];

  it("serializes JSON cells and escapes PHP keys", () => {
    const php = exportToPhpArray(columns, rows);
    expect(php).toContain(`'it\\'s' => 1`);
    expect(php).toContain(`'data' => '{"a":1,"b":"x"}'`);
    expect(php).not.toContain("[object Object]");
  });

  it("keeps JSON cells as objects in TypeScript", () => {
    const ts = exportToTsArray(columns, rows);
    expect(ts).toContain(`"data": {"a":1,"b":"x"}`);
    expect(ts).not.toContain("[object Object]");
  });
});
