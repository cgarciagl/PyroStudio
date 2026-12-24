//! Integration tests against a real MariaDB/MySQL server. They run only when
//! `PYRO_TEST_MYSQL_URL` is set (CI sets it for its MariaDB and MySQL services), e.g.
//! `PYRO_TEST_MYSQL_URL=mysql://root:pyro@127.0.0.1:3306 cargo test db::mysql`.

use crate::db::backend::DatabaseBackend;
use crate::db::engine::DbEngine;
use crate::db::models::ConnectionConfig;
use crate::db::restore::split_sql_statements_for_engine;

pub(crate) fn config_from_env() -> Option<ConnectionConfig> {
    let url = reqwest::Url::parse(&std::env::var("PYRO_TEST_MYSQL_URL").ok()?).ok()?;
    let database = url.path().trim_start_matches('/');
    Some(ConnectionConfig {
        engine: DbEngine::MySql,
        file_path: None,
        host: url.host_str()?.to_string(),
        port: url.port().unwrap_or(3306),
        user: url.username().to_string(),
        password: url.password().map(str::to_string),
        credential_id: None,
        database: (!database.is_empty()).then(|| database.to_string()),
        tunnel: None,
        tls: None,
        ssh_tunnel: None,
        saved_connection_id: None,
        saved_connection_name: None,
        environment: None,
        read_only: false,
        role: None,
        legacy_charset: None,
    })
}

const RAGNOS_FIXTURE: &str = r#"
DROP DATABASE IF EXISTS pyro_ragnos;
CREATE DATABASE pyro_ragnos CHARACTER SET utf8mb4;
CREATE TABLE pyro_ragnos.productlines (
  `productLine` varchar(50) NOT NULL,
  `textDescription` varchar(4000) DEFAULT NULL,
  PRIMARY KEY (`productLine`)
) ENGINE=InnoDB;
CREATE TABLE pyro_ragnos.products (
  `productCode` varchar(15) NOT NULL,
  `productName` varchar(70) NOT NULL,
  `productLine` varchar(50) NOT NULL,
  `productScale` varchar(10) NOT NULL,
  `productVendor` varchar(50) NOT NULL,
  `productDescription` text NOT NULL,
  `quantityInStock` smallint(6) NOT NULL,
  `buyPrice` decimal(10,2) NOT NULL,
  `MSRP` decimal(10,2) NOT NULL,
  PRIMARY KEY (`productCode`),
  KEY `productLine` (`productLine`),
  CONSTRAINT `products_ibfk_1` FOREIGN KEY (`productLine`) REFERENCES `productlines` (`productLine`)
) ENGINE=InnoDB;
CREATE TABLE pyro_ragnos.customers (
  id int NOT NULL AUTO_INCREMENT PRIMARY KEY,
  name varchar(80) NOT NULL COMMENT 'Nombre del cliente',
  active tinyint(1) NOT NULL DEFAULT 1,
  size enum('small','medium','large') DEFAULT NULL,
  created_at timestamp NOT NULL DEFAULT CURRENT_TIMESTAMP,
  credit decimal(10,2) NOT NULL DEFAULT 0,
  visits int DEFAULT NULL,
  birthday date DEFAULT NULL,
  notes text
) ENGINE=InnoDB;
CREATE TABLE pyro_ragnos.orders (
  id int NOT NULL AUTO_INCREMENT PRIMARY KEY,
  customer_id int NOT NULL,
  CONSTRAINT fk_orders_customer FOREIGN KEY (customer_id) REFERENCES customers (id)
) ENGINE=InnoDB;
"#;

#[tokio::test]
async fn ragnos_specs_from_real_tables() {
    let Some(config) = config_from_env() else {
        eprintln!("PYRO_TEST_MYSQL_URL no definida: se omite la prueba de MariaDB/MySQL");
        return;
    };
    let (backend, _) = super::connect::open_backend(&config).await.unwrap();
    let setup = split_sql_statements_for_engine(RAGNOS_FIXTURE, DbEngine::MySql);
    let result = backend
        .execute_script(&setup, None, None, true)
        .await
        .unwrap();
    assert!(result.success, "{result:?}");
    let password = config.password.clone().unwrap_or_default();
    crate::db::ragnos::tests::check_fixture_specs(
        &backend,
        "pyro_ragnos",
        &[&config.host, &config.user, &password],
    )
    .await;
    backend
        .execute_query("DROP DATABASE pyro_ragnos", None)
        .await
        .unwrap();
}

/// The structured backup as the backup screen asks for it: same JSON, then
/// verification, a differential on top and both restores.
#[tokio::test]
async fn directory_backup_round_trip() {
    use crate::db::backup::{
        check_binlog_requirements, execute_backup, execute_binlog_backup,
        execute_directory_restore, execute_point_in_time_restore, new_copy_dir, verify_backup,
        BackupOptions,
    };
    let Some(config) = config_from_env() else {
        eprintln!("PYRO_TEST_MYSQL_URL no definida: se omite la prueba de MariaDB/MySQL");
        return;
    };
    let (backend, _) = super::connect::open_backend(&config).await.unwrap();
    let setup = split_sql_statements_for_engine(
        r#"
DROP DATABASE IF EXISTS pyro_dir_copy;
DROP DATABASE IF EXISTS pyro_dir;
CREATE DATABASE pyro_dir CHARACTER SET utf8mb4;
CREATE TABLE pyro_dir.zones (id int PRIMARY KEY, name varchar(40)) ENGINE=InnoDB;
CREATE TABLE pyro_dir.clients (id int PRIMARY KEY, zone_id int,
  CONSTRAINT fk_zone FOREIGN KEY (zone_id) REFERENCES pyro_dir.zones (id)) ENGINE=InnoDB;
CREATE TABLE pyro_dir.audit (id int AUTO_INCREMENT PRIMARY KEY, note varchar(40)) ENGINE=InnoDB;
CREATE VIEW pyro_dir.zone_names AS SELECT name FROM pyro_dir.zones;
CREATE TRIGGER pyro_dir.audit_bi BEFORE INSERT ON pyro_dir.audit FOR EACH ROW SET NEW.note = UPPER(NEW.note);
INSERT INTO pyro_dir.zones SELECT seq.n, CONCAT('zone ', seq.n) FROM (
  SELECT a.x + b.x*10 + c.x*100 + d.x*1000 AS n FROM
  (SELECT 0 x UNION SELECT 1 UNION SELECT 2 UNION SELECT 3 UNION SELECT 4 UNION SELECT 5 UNION SELECT 6 UNION SELECT 7 UNION SELECT 8 UNION SELECT 9) a,
  (SELECT 0 x UNION SELECT 1 UNION SELECT 2 UNION SELECT 3 UNION SELECT 4 UNION SELECT 5 UNION SELECT 6 UNION SELECT 7 UNION SELECT 8 UNION SELECT 9) b,
  (SELECT 0 x UNION SELECT 1 UNION SELECT 2 UNION SELECT 3 UNION SELECT 4 UNION SELECT 5 UNION SELECT 6 UNION SELECT 7 UNION SELECT 8 UNION SELECT 9) c,
  (SELECT 0 x UNION SELECT 1 UNION SELECT 2 UNION SELECT 3 UNION SELECT 4) d) seq;
INSERT INTO pyro_dir.clients VALUES (1, 7), (2, 9);
"#,
        DbEngine::MySql,
    );
    let result = backend
        .execute_script(&setup, None, None, true)
        .await
        .unwrap();
    assert!(result.success, "{result:?}");

    let tmp = tempfile::tempdir().unwrap();
    crate::file_grants::grant(tmp.path());
    let options = |extra: serde_json::Value| -> BackupOptions {
        let mut json = serde_json::json!({
            "database": "pyro_dir",
            "output_dir": new_copy_dir(tmp.path(), "pyro_dir", "manual"),
            "compression": "zstd",
            "chunk_size_rows": 2000,
            "zstd_level": 5,
            "include_views": true,
            "include_routines": true,
            "include_triggers": true,
            "include_replication_coordinates": false,
        });
        json.as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        serde_json::from_value(json).unwrap()
    };
    let count = |table: &'static str| {
        let backend = &backend;
        async move {
            let sql = format!("SELECT COUNT(*) FROM {table}");
            let rows = backend.execute_query(&sql, None).await.unwrap().rows;
            rows[0][0].to_string().trim_matches('"').to_string()
        }
    };
    let restore = |dir: String| {
        let backend = &backend;
        async move {
            let request = serde_json::from_value(serde_json::json!({
                "backup_dir": dir,
                "target_database": "pyro_dir_copy",
                "create_database_if_not_exists": true,
                "disable_foreign_keys": true,
                "stop_on_error": false,
            }))
            .unwrap();
            execute_directory_restore(backend, None, request)
                .await
                .unwrap()
        }
    };

    let full = execute_backup(
        &backend,
        options(serde_json::json!({ "backup_type": "full" })),
    )
    .await
    .unwrap();
    assert_eq!((full.total_tables, full.total_rows), (3, 5002));
    assert!(full.total_chunks >= 3, "{full:?}");
    assert!(full.consistent_snapshot);
    crate::file_grants::grant(std::path::Path::new(&full.directory));
    let check = verify_backup(std::path::Path::new(&full.directory)).unwrap();
    assert!(check.valid, "{check:?}");

    let restored = restore(full.directory.clone()).await;
    assert_eq!(restored.errors, Vec::<String>::new());
    assert_eq!(count("pyro_dir_copy.zones").await, "5000");
    assert_eq!(count("pyro_dir_copy.clients").await, "2");
    assert_eq!(count("pyro_dir_copy.zone_names").await, "5000");

    backend
        .execute_query("INSERT INTO pyro_dir.clients VALUES (3, 1)", None)
        .await
        .unwrap();
    let diff = execute_backup(
        &backend,
        options(
            serde_json::json!({ "backup_type": "differential", "base_backup_dir": full.directory }),
        ),
    )
    .await
    .unwrap();
    assert_ne!(diff.directory, full.directory);
    let restored = restore(diff.directory.clone()).await;
    assert_eq!(restored.errors, Vec::<String>::new());
    assert_eq!(count("pyro_dir_copy.clients").await, "3");
    assert_eq!(count("pyro_dir_copy.zones").await, "5000");

    // Incrementals need the binlog on and not in ROW format.
    let requirements = check_binlog_requirements(&backend).await.unwrap();
    if requirements.can_use_binlog {
        let base = execute_backup(
            &backend,
            options(serde_json::json!({ "include_replication_coordinates": true })),
        )
        .await
        .unwrap();
        let changes = split_sql_statements_for_engine(
            "USE pyro_dir; INSERT INTO clients VALUES (4, 2); DELETE FROM clients WHERE id = 1;",
            DbEngine::MySql,
        );
        let changed = backend
            .execute_script(&changes, None, None, true)
            .await
            .unwrap();
        assert!(changed.success, "{changed:?}");
        let incremental = execute_binlog_backup(
            &backend,
            serde_json::from_value(serde_json::json!({
                "database": "pyro_dir",
                "base_backup_dir": base.directory,
                "output_dir": new_copy_dir(tmp.path(), "pyro_dir", "incremental"),
                "compression": "zstd",
            }))
            .unwrap(),
        )
        .await
        .unwrap();
        assert!(incremental.total_events > 0);
        execute_point_in_time_restore(
            &backend,
            serde_json::from_value(serde_json::json!({
                "base_backup_dir": base.directory,
                "incremental_dirs": [incremental.target_dir],
                "target_database": "pyro_dir_copy",
                "create_database_if_not_exists": true,
                "disable_foreign_keys": true,
                "stop_on_error": true,
            }))
            .unwrap(),
        )
        .await
        .unwrap();
        let ids = backend
            .execute_query(
                "SELECT GROUP_CONCAT(id ORDER BY id) FROM pyro_dir_copy.clients",
                None,
            )
            .await
            .unwrap();
        assert_eq!(ids.rows[0][0].as_str(), Some("2,3,4"));
    } else {
        eprintln!("Binlog no disponible: se omite la copia incremental");
    }

    let bare = execute_backup(
        &backend,
        options(serde_json::json!({ "structure_only": true, "tables": ["zones"] })),
    )
    .await
    .unwrap();
    assert_eq!(
        (bare.total_tables, bare.total_rows, bare.total_chunks),
        (1, 0, 0)
    );
    assert!(!std::path::Path::new(&bare.directory)
        .join("schema/triggers.sql")
        .exists());
    let check = verify_backup(std::path::Path::new(&bare.directory)).unwrap();
    assert!(check.valid && check.total_files == 1, "{check:?}");

    std::fs::remove_file(std::path::Path::new(&bare.directory).join("schema/zones.sql")).unwrap();
    let check = verify_backup(std::path::Path::new(&bare.directory)).unwrap();
    assert!(!check.valid);
    assert_eq!(check.missing_files, ["schema/zones.sql"]);

    for db in ["pyro_dir_copy", "pyro_dir"] {
        backend
            .execute_query(&format!("DROP DATABASE {db}"), None)
            .await
            .unwrap();
    }
}
