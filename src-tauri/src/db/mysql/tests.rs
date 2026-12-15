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
