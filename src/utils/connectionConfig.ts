import { connectionEngine, databaseCredentialId, type ConnectionConfig, type SavedConnection } from "../types/database";

/**
 * Configuration to connect with a saved profile without opening its form. Every
 * transport and engine setting travels with it (TLS, SSH, Firebird role…): leaving
 * one out would silently connect in a different way than the form does.
 * Secrets are not in the profile, only their vault ids.
 */
export function configFromProfile(profile: SavedConnection): ConnectionConfig {
  const engine = connectionEngine(profile);
  const tunnel = profile.tunnel;
  return {
    engine,
    file_path: profile.filePath,
    host: profile.host,
    port: profile.port,
    user: profile.user,
    password: profile.password,
    credential_id: !profile.password ? databaseCredentialId(profile) : undefined,
    database: profile.database,
    role: profile.role,
    legacy_charset: profile.legacyCharset,
    environment: profile.environment || "local",
    read_only: profile.readOnly || undefined,
    tunnel: tunnel
      ? {
          ...tunnel,
          tunnel_credential_id: !tunnel.http_password
            ? tunnel.tunnel_credential_id || profile.tunnelCredentialId || `tunnel-cred-${profile.id}`
            : undefined,
        }
      : undefined,
    tls: profile.tls,
    ssh_tunnel: profile.ssh_tunnel,
    savedConnectionId: profile.id,
    savedConnectionName: profile.name,
  };
}
