import { describe, expect, it } from "vitest";
import { shortServerVersion } from "../StatusFooter";

describe("shortServerVersion", () => {
  it("keeps only PostgreSQL's version number", () => {
    expect(
      shortServerVersion("PostgreSQL 17.12 (Debian 17.12-1.pgdg13+1) on x86_64-pc-linux-gnu, compiled by gcc, 64-bit")
    ).toBe("PostgreSQL 17.12");
    expect(shortServerVersion("11.4.2-MariaDB")).toBe("11.4.2-MariaDB");
  });
});
