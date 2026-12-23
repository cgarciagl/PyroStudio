import { describe, expect, it } from "vitest";
import { configFromProfile } from "../connectionConfig";
import { splitSystemDatabases } from "../systemDatabases";
import type { SavedConnection } from "../../types/database";

const profile: SavedConnection = {
  id: "p1",
  name: "Inventario",
  engine: "firebird",
  host: "10.0.0.5",
  port: 3050,
  user: "SYSDBA",
  database: "/data/inv.fdb",
  role: "LECTOR",
  legacyCharset: "WIN1252",
  environment: "production",
  readOnly: true,
  createdAt: 1,
  tls: { enabled: true, verify_certificate: true, allow_insecure_tls: false },
  ssh_tunnel: {
    enabled: true,
    ssh_host: "bastion",
    ssh_port: 22,
    ssh_user: "deploy",
    remote_host: "127.0.0.1",
    remote_port: 3050,
    authentication: "agent",
  },
};

describe("configFromProfile", () => {
  it("conserva túnel SSH, TLS, rol y charset al conectar sin pasar por el formulario", () => {
    expect(configFromProfile(profile)).toMatchObject({
      engine: "firebird",
      role: "LECTOR",
      legacy_charset: "WIN1252",
      read_only: true,
      tls: profile.tls,
      ssh_tunnel: profile.ssh_tunnel,
      credential_id: "cred-p1",
      savedConnectionId: "p1",
    });
  });
});

describe("splitSystemDatabases", () => {
  it("separa las bases del servidor de las del usuario según el motor", () => {
    const dbs = ["information_schema", "mysql", "tienda", "sys"].map((name) => ({ name }));
    expect(splitSystemDatabases(dbs, "mysql")).toEqual({
      user: [{ name: "tienda" }],
      system: [{ name: "information_schema" }, { name: "mysql" }, { name: "sys" }],
    });
    // Outside MySQL those names are ordinary ones.
    expect(splitSystemDatabases([{ name: "mysql" }], "postgres").user).toHaveLength(1);
  });
});
