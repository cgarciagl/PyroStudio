use std::collections::HashMap;

use serde_json::{json, Value};

use super::*;
use crate::db::models::{ColumnMetadata, ForeignKeyMetadata};

pub(crate) fn col(
    name: &str,
    data_type: &str,
    column_type: &str,
    nullable: bool,
) -> ColumnMetadata {
    ColumnMetadata {
        name: name.into(),
        ordinal_position: 0,
        column_default: None,
        is_nullable: nullable,
        data_type: data_type.into(),
        column_type: column_type.into(),
        column_key: String::new(),
        extra: String::new(),
        comment: String::new(),
        collation: None,
        character_set: None,
    }
}

fn numbered(mut columns: Vec<ColumnMetadata>) -> Vec<ColumnMetadata> {
    for (i, c) in columns.iter_mut().enumerate() {
        c.ordinal_position = i as i32 + 1;
    }
    columns
}

fn fk(name: &str, column: &str, table: &str) -> ForeignKeyMetadata {
    ForeignKeyMetadata {
        name: name.into(),
        column_name: column.into(),
        referenced_table: table.into(),
        referenced_column: "id".into(),
        update_rule: "RESTRICT".into(),
        delete_rule: "RESTRICT".into(),
        referenced_schema: None,
    }
}

/// `products` of classicmodels (Ragnos' demo database) as MariaDB reports it.
fn classicmodels_products() -> TableSource {
    let mut code = col("productCode", "varchar", "varchar(15)", false);
    code.column_key = "PRI".into();
    let mut line = col("productLine", "varchar", "varchar(50)", false);
    line.column_key = "MUL".into();
    TableSource {
        table: "products".into(),
        columns: numbered(vec![
            code,
            col("productName", "varchar", "varchar(70)", false),
            line,
            col("productScale", "varchar", "varchar(10)", false),
            col("productVendor", "varchar", "varchar(50)", false),
            col("productDescription", "text", "text", false),
            col("quantityInStock", "smallint", "smallint(6)", false),
            col("buyPrice", "decimal", "decimal(10,2)", false),
            col("MSRP", "decimal", "decimal(10,2)", false),
        ]),
        foreign_keys: vec![fk("products_ibfk_1", "productLine", "productlines")],
        enum_values: HashMap::new(),
        indexes: vec![],
    }
}

fn example() -> Value {
    serde_json::from_str(include_str!("productos.example.json")).unwrap()
}

/// Field properties that must match Ragnos' example (labels and defaults may vary).
fn comparable(field: &Value) -> Value {
    json!({
        "name": field.get("name"),
        "type": field.get("type"),
        "rules": field.get("rules"),
        "searchTable": field.pointer("/search/table"),
    })
}

/// Fields of a spec as comparable values, in order.
pub(crate) fn comparable_fields(spec: &Value) -> Vec<Value> {
    spec["fields"]
        .as_array()
        .unwrap()
        .iter()
        .map(comparable)
        .collect()
}

#[test]
fn embedded_example_is_valid() {
    assert_eq!(validate_spec(&example()), vec![]);
}

#[test]
fn classicmodels_products_matches_ragnos_example() {
    let draft = draft_spec(&classicmodels_products(), "2.0.0");
    let spec = &draft.spec;
    assert_eq!(validate_spec(spec), vec![], "{spec:#}");
    let expected = example();
    assert_eq!(spec["table"], expected["table"]);
    assert_eq!(spec["primaryKey"], expected["primaryKey"]);
    let ours = comparable_fields(spec);
    let theirs = comparable_fields(&expected);
    assert_eq!(ours.len(), theirs.len());
    for (a, b) in ours.iter().zip(&theirs) {
        if b["name"] == "productScale" {
            // The example turns this varchar(10) into a hand-made dropdown;
            // read from the table it is text|max_length[10] (as ragnos:make does).
            assert_eq!(a["rules"], "required|max_length[10]");
            assert_eq!(a["type"], Value::Null);
            continue;
        }
        assert_eq!(a, b);
    }
    assert!(draft.warnings.is_empty());
    assert_eq!(spec["controller"], "Products");
    assert_eq!(
        spec["generator"],
        json!({"name": "PyroStudio", "version": "2.0.0"})
    );
}

#[test]
fn auto_increment_key_stays_out_of_fields() {
    let mut id = col("id", "int", "int(11)", false);
    id.column_key = "PRI".into();
    id.extra = "auto_increment".into();
    let source = TableSource {
        table: "customer_notes".into(),
        columns: numbered(vec![id, col("note", "text", "text", true)]),
        ..Default::default()
    };
    let draft = draft_spec(&source, "2.0.0");
    assert_eq!(
        draft.spec["primaryKey"],
        json!({"name": "id", "autoIncrement": true})
    );
    assert_eq!(draft.spec["fields"].as_array().unwrap().len(), 1);
    assert_eq!(draft.spec["controller"], "Customernotes");
    assert_eq!(draft.spec["title"], "Customer notes");
    assert!(!draft.columns[0].included);
    assert_eq!(validate_spec(&draft.spec), vec![]);
}

#[test]
fn maps_types_like_ragnos() {
    let cases: Vec<(ColumnMetadata, Value)> = vec![
        (
            col("active", "tinyint", "tinyint(1)", false),
            json!({"type": "switch", "rules": "permit_empty"}),
        ),
        (
            col("active", "boolean", "boolean", false),
            json!({"type": "switch", "rules": "permit_empty"}),
        ),
        (
            col("qty", "integer", "integer", true),
            json!({"type": "number", "rules": "permit_empty|integer"}),
        ),
        (
            col("qty", "bigint", "bigint(20) unsigned", false),
            json!({"type": "number", "rules": "required|integer"}),
        ),
        (
            col("price", "numeric", "numeric(10,2)", false),
            json!({"type": "money", "rules": "required|decimal"}),
        ),
        (
            col("ratio", "double precision", "double precision", false),
            json!({"type": "money", "rules": "required|decimal"}),
        ),
        (
            col("born", "date", "date", true),
            json!({"type": "date", "rules": "permit_empty"}),
        ),
        (
            col(
                "at",
                "timestamp without time zone",
                "timestamp(0) without time zone",
                false,
            ),
            json!({"type": "datetime", "rules": "required"}),
        ),
        (
            col("at", "datetime", "datetime", false),
            json!({"type": "datetime", "rules": "required"}),
        ),
        (
            col("notes", "longtext", "longtext", true),
            json!({"type": "textarea", "rules": "permit_empty"}),
        ),
        (
            col("name", "character varying", "character varying(40)", false),
            json!({"type": null, "rules": "required|max_length[40]"}),
        ),
        (
            col("code", "character", "character(3)", false),
            json!({"type": null, "rules": "required|max_length[3]"}),
        ),
        (
            col("free", "character varying", "character varying", false),
            json!({"type": null, "rules": "required"}),
        ),
        (
            col("productImage", "varchar", "varchar(200)", false),
            json!({"type": "imageupload", "rules": "permit_empty"}),
        ),
        // Ragnos leaves tinyint other than (1) as text (see open questions).
        (
            col("level", "tinyint", "tinyint(4)", false),
            json!({"type": null, "rules": "required"}),
        ),
    ];
    for (column, expected) in cases {
        let field = map_column(&column, None, None);
        assert_eq!(
            json!({"type": field.get("type"), "rules": field.get("rules")}),
            expected,
            "{} {}",
            column.name,
            column.column_type
        );
    }
}

#[test]
fn enum_becomes_dropdown_with_in_list() {
    let values = vec!["small".to_string(), "large".to_string()];
    let field = map_column(
        &col("size", "enum", "enum('small','large')", false),
        Some(&values),
        None,
    );
    assert_eq!(field["type"], "dropdown");
    assert_eq!(field["rules"], "required|in_list[small,large]");
    assert_eq!(
        field["options"],
        json!({"small": "Small", "large": "Large"})
    );
    // Declared order, not alphabetical (serde_json "preserve_order").
    let keys: Vec<&String> = field["options"].as_object().unwrap().keys().collect();
    assert_eq!(keys, ["small", "large"]);
}

#[test]
fn numeric_enum_values_keep_their_order_for_the_ui() {
    let source = TableSource {
        table: "t".into(),
        columns: numbered(vec![col("size", "enum", "enum('10','2','1')", false)]),
        enum_values: [(
            "size".to_string(),
            vec!["10".into(), "2".into(), "1".into()],
        )]
        .into(),
        ..Default::default()
    };
    let draft = draft_spec(&source, "2.0.0");
    let pairs: Vec<&str> = draft.columns[0]
        .option_list
        .iter()
        .map(|[v, _]| v.as_str())
        .collect();
    assert_eq!(pairs, ["10", "2", "1"]);
    let json = serde_json::to_string(&draft.columns[0]).unwrap();
    assert!(
        json.contains(r#""optionList":[["10","10"],["2","2"],["1","1"]]"#),
        "{json}"
    );
}

#[test]
fn foreign_key_has_search_without_type_or_integer() {
    let field = map_column(
        &col("customer_id", "int", "int(11)", true),
        None,
        Some("customers"),
    );
    assert_eq!(
        field,
        json!({"name": "customer_id", "label": "Customer id", "rules": "permit_empty", "search": {"table": "customers"}})
    );
}

#[test]
fn composite_foreign_keys_are_ignored() {
    let source = TableSource {
        table: "lines".into(),
        columns: numbered(vec![
            col("a", "int", "int", false),
            col("b", "int", "int", false),
        ]),
        foreign_keys: vec![fk("fk_ab", "a", "other"), fk("fk_ab", "b", "other")],
        ..Default::default()
    };
    let draft = draft_spec(&source, "2.0.0");
    assert!(draft.columns.iter().all(|c| c.references.is_none()));
}

#[test]
fn label_comes_from_comment() {
    let mut c = col("qty", "int", "int", false);
    c.comment = "Cantidad en stock".into();
    assert_eq!(label_for(&c), "Cantidad en stock");
    assert_eq!(
        label_for(&col("quantity_in_stock", "int", "int", false)),
        "Quantity in stock"
    );
}

#[test]
fn literal_defaults_only() {
    let with_default = |data_type: &str, column_type: &str, default: &str| {
        let mut c = col("c", data_type, column_type, false);
        c.column_default = Some(default.into());
        map_column(&c, None, None).get("default").cloned()
    };
    assert_eq!(with_default("int", "int(11)", "0"), Some(json!(0)));
    assert_eq!(with_default("integer", "integer", "0"), Some(json!(0)));
    assert_eq!(
        with_default("numeric", "numeric(10,2)", "9.5"),
        Some(json!(9.5))
    );
    assert_eq!(
        with_default("varchar", "varchar(10)", "'abc'"),
        Some(json!("abc"))
    );
    assert_eq!(
        with_default(
            "character varying",
            "character varying(10)",
            "'it''s'::character varying"
        ),
        Some(json!("it's"))
    );
    assert_eq!(
        with_default("varchar", "varchar(10)", "abc"),
        Some(json!("abc"))
    );
    assert_eq!(with_default("boolean", "boolean", "true"), Some(json!(1)));
    assert_eq!(with_default("tinyint", "tinyint(1)", "0"), Some(json!(0)));
    assert_eq!(
        with_default("timestamp", "timestamp", "current_timestamp()"),
        None
    );
    assert_eq!(
        with_default("timestamp", "timestamp", "CURRENT_TIMESTAMP"),
        None
    );
    assert_eq!(
        with_default("integer", "integer", "nextval('t_id_seq'::regclass)"),
        None
    );
    assert_eq!(with_default("varchar", "varchar(10)", "NULL"), None);
}

#[test]
fn composite_key_uses_single_unique_column() {
    let mut a = col("customerNumber", "int", "int(11)", false);
    a.column_key = "PRI".into();
    let mut b = col("checkNumber", "varchar", "varchar(50)", false);
    b.column_key = "PRI".into();
    let source = TableSource {
        table: "payments".into(),
        columns: numbered(vec![a, b, col("idPayment", "int", "int(11)", false)]),
        indexes: vec![crate::db::models::IndexMetadata {
            key_name: "uq".into(),
            is_primary: false,
            is_unique: true,
            index_type: "BTREE".into(),
            columns: vec![crate::db::models::IndexColumn {
                seq_in_index: 1,
                column_name: "idPayment".into(),
                sub_part: None,
                collation: None,
            }],
            comment: None,
        }],
        ..Default::default()
    };
    let draft = draft_spec(&source, "2.0.0");
    assert_eq!(draft.spec["primaryKey"]["name"], "idPayment");
    assert_eq!(draft.warnings[0].code, "compositePrimaryKey");
    assert_eq!(validate_spec(&draft.spec), vec![]);
}

#[test]
fn table_without_key_needs_a_choice() {
    let source = TableSource {
        table: "log".into(),
        columns: numbered(vec![col("msg", "text", "text", false)]),
        ..Default::default()
    };
    let draft = draft_spec(&source, "2.0.0");
    assert_eq!(draft.warnings[0].code, "noPrimaryKey");
    let issues = validate_spec(&draft.spec);
    assert_eq!(issues[0].code.as_deref(), Some("manualKeyNotInFields"));
}

#[test]
fn reports_errors_with_paths() {
    let mut spec = example();
    spec["fields"][3]["type"] = json!("combo");
    spec["fields"][0]["colour"] = json!("red");
    spec["menu"]["icon"] = json!("box");
    spec["x-pyrostudio"] = json!({"anything": true});
    spec["fields"][1]["x-note"] = json!("ok");
    let issues = validate_spec(&spec);
    let paths: Vec<&str> = issues.iter().map(|i| i.path.as_str()).collect();
    assert!(paths.contains(&"fields[3].type"), "{issues:?}");
    assert!(paths.contains(&"fields[0].colour"), "{issues:?}");
    assert!(paths.contains(&"menu.icon"), "{issues:?}");
    let code_of = |path: &str| {
        issues
            .iter()
            .find(|i| i.path == path)
            .and_then(|i| i.code.clone())
    };
    assert_eq!(
        code_of("fields[3].type").as_deref(),
        Some("notAllowedValue")
    );
    assert_eq!(
        code_of("fields[0].colour").as_deref(),
        Some("unknownProperty")
    );
    assert_eq!(code_of("menu.icon").as_deref(), Some("iconPattern"));
    assert_eq!(issues.len(), 3, "{issues:?}");

    let mut missing = example();
    missing.as_object_mut().unwrap().remove("controller");
    missing["controller"] = json!("tienda/productos");
    let controller = &validate_spec(&missing)[0];
    assert_eq!(controller.path, "controller");
    assert_eq!(controller.code.as_deref(), Some("controllerPattern"));
    assert_eq!(controller.params["value"], "tienda/productos");
    missing.as_object_mut().unwrap().remove("table");
    assert!(validate_spec(&missing).iter().any(|i| i.path == "$"));
}

#[test]
fn guide_rules_are_checked() {
    let mut spec = example();
    spec["fields"][2]["type"] = json!("number");
    spec["fields"][2]["rules"] = json!("required|integer");
    spec["grid"] = json!(["nope"]);
    spec["sorting"]["field"] = json!("missing");
    let codes: Vec<String> = validate_spec(&spec)
        .into_iter()
        .filter_map(|i| i.code)
        .collect();
    assert_eq!(
        codes,
        vec![
            "searchWithType",
            "searchWithInteger",
            "unknownGridField",
            "unknownSortField"
        ]
    );

    let mut auto = example();
    auto["primaryKey"]["autoIncrement"] = json!(true);
    assert_eq!(validate_spec(&auto)[0].path, "fields[0]");
}

#[test]
fn paths_from_pointers() {
    use super::validate::pointer_to_path;
    assert_eq!(pointer_to_path(""), "$");
    assert_eq!(pointer_to_path("/fields/3/type"), "fields[3].type");
    assert_eq!(pointer_to_path("/a~1b"), "a/b");
}

#[test]
fn controller_suggestions_match_the_schema_pattern() {
    assert_eq!(suggest_controller("product_lines"), "Productlines");
    assert_eq!(suggest_controller("products"), "Products");
    assert_eq!(suggest_controller("2024_sales"), "T2024sales");
    assert_eq!(suggest_controller("órdenes"), "Rdenes");
    assert_eq!(suggest_controller("___"), "Catalogo");
}

#[test]
fn file_names_and_commands() {
    assert_eq!(
        suggested_file_name(&json!({"controller": "Tienda/Productos"})),
        "productos.json"
    );
    assert_eq!(make::safe_file_name("../../x y.json"), "x_y.json");
    assert_eq!(make::safe_file_name("spec"), "spec.json");
    assert_eq!(
        make::command_line("productos.json", true),
        "php spark ragnos:make --from-spec=productos.json --dry-run"
    );
}

/// No connection data (host, user, password, tunnel) may end up in a spec.
pub(crate) fn assert_no_connection_data(spec: &Value, secrets: &[&str]) {
    let text = spec_to_file_text(spec);
    for secret in secrets.iter().filter(|s| !s.is_empty()) {
        assert!(
            !text.contains(secret),
            "spec contains connection data '{secret}':\n{text}"
        );
    }
    for key in ["host", "user", "password", "tunnel", "port"] {
        assert!(
            !text.contains(&format!("\"{key}\"")),
            "spec has key '{key}'"
        );
    }
}

/// Checks the specs drafted from the integration fixture (same tables in every
/// engine: `productlines`/`products` from classicmodels, `customers` and `orders`).
/// `secrets` are the connection values that must not appear in any spec.
pub(crate) async fn check_fixture_specs(
    backend: &dyn crate::db::backend::DatabaseBackend,
    database: &str,
    secrets: &[&str],
) {
    let draft = |table: &'static str| async move {
        let draft = draft_from_database(backend, database, table)
            .await
            .unwrap_or_else(|e| panic!("draft {table}: {e}"));
        assert_eq!(
            validate_spec(&draft.spec),
            vec![],
            "{table}: {:#}",
            draft.spec
        );
        assert_no_connection_data(&draft.spec, secrets);
        draft
    };

    // Text key + foreign key: equivalent to Ragnos' example.
    let products = draft("products").await.spec;
    let expected = example();
    assert_eq!(products["table"], expected["table"]);
    assert_eq!(products["primaryKey"], expected["primaryKey"]);
    let ours = comparable_fields(&products);
    let uppercase_names = matches!(
        backend.engine(),
        crate::db::engine::DbEngine::Oracle | crate::db::engine::DbEngine::Firebird
    );
    // None of them has an enum type.
    let no_enum = uppercase_names || backend.engine() == crate::db::engine::DbEngine::SqlServer;
    let mut theirs = comparable_fields(&expected);
    if uppercase_names {
        // Ragnos reads an unquoted MSRP in lowercase (OracleNames::ragnos).
        for field in &mut theirs {
            if field["name"] == "MSRP" {
                field["name"] = json!("msrp");
            }
        }
    }
    assert_eq!(ours.len(), theirs.len(), "{products:#}");
    for (a, b) in ours.iter().zip(&theirs) {
        if b["name"] == "productScale" {
            assert_eq!(a["rules"], "required|max_length[10]");
            continue;
        }
        assert_eq!(a, b);
    }

    // Auto-increment key, comment label, boolean, enum, timestamp, decimal default.
    let customers = draft("customers").await;
    let spec = &customers.spec;
    assert_eq!(
        spec["primaryKey"],
        json!({"name": "id", "autoIncrement": true})
    );
    let fields = spec["fields"].as_array().unwrap();
    let by_name = |name: &str| {
        fields
            .iter()
            .find(|f| f["name"] == name)
            .unwrap_or_else(|| panic!("no field {name}: {spec:#}"))
            .clone()
    };
    assert!(fields.iter().all(|f| f["name"] != "id"));
    let name = by_name("name");
    assert_eq!(name["label"], "Nombre del cliente");
    assert_eq!(name["rules"], "required|max_length[80]");
    assert_eq!(name.get("type"), None);
    let active = by_name("active");
    assert_eq!(active["type"], "switch");
    assert_eq!(active["rules"], "permit_empty");
    assert_eq!(active["default"], json!(1));
    let size = by_name("size");
    if no_enum {
        // A text column, as Ragnos reads it.
        assert_eq!(size.get("type"), None);
        assert_eq!(size["rules"], "permit_empty|max_length[6]");
    } else {
        assert_eq!(size["type"], "dropdown");
        assert_eq!(size["rules"], "permit_empty|in_list[small,medium,large]");
        assert_eq!(
            size["options"],
            json!({"small": "Small", "medium": "Medium", "large": "Large"})
        );
        let keys: Vec<&String> = size["options"].as_object().unwrap().keys().collect();
        assert_eq!(keys, ["small", "medium", "large"]);
    }
    assert_eq!(by_name("created_at")["type"], "datetime");
    assert_eq!(by_name("created_at").get("default"), None);
    let credit = by_name("credit");
    assert_eq!(credit["type"], "money");
    assert_eq!(credit["rules"], "required|decimal");
    assert_eq!(credit["default"], json!(0));
    assert_eq!(by_name("visits")["rules"], "permit_empty|integer");
    assert_eq!(by_name("birthday")["type"], "date");
    assert_eq!(by_name("notes")["type"], "textarea");

    // Foreign key to an auto-increment table.
    let orders = draft("orders").await.spec;
    let customer = orders["fields"]
        .as_array()
        .unwrap()
        .iter()
        .find(|f| f["name"] == "customer_id")
        .unwrap()
        .clone();
    assert_eq!(
        customer,
        json!({"name": "customer_id", "label": "Customer id", "rules": "required", "search": {"table": "customers"}})
    );
}

/// `run_make` against a fake project whose `spark` prints what it receives.
/// Skipped when PHP is not installed.
#[tokio::test]
async fn run_make_passes_the_spec_and_dry_run() {
    if std::process::Command::new("php")
        .arg("-v")
        .output()
        .is_err()
    {
        eprintln!("php no disponible: se omite la prueba de ragnos:make");
        return;
    }
    let project = tempfile::tempdir().unwrap();
    std::fs::write(
        project.path().join("spark"),
        "<?php\necho implode(' ', array_slice($argv, 1)), \"\\n\";\n\
         $spec = substr($argv[2], strlen('--from-spec='));\n\
         echo json_decode(file_get_contents($spec), true)['table'], \"\\n\";\n\
         fwrite(STDERR, 'warn');\nexit(3);\n",
    )
    .unwrap();
    let text = serde_json::to_string_pretty(&example()).unwrap();
    let out = make::run_make(project.path(), &text, "../productos.json", true, None)
        .await
        .unwrap();
    let lines: Vec<&str> = out.stdout.lines().collect();
    assert!(lines[0].starts_with("ragnos:make --from-spec="), "{out:?}");
    assert!(lines[0].ends_with("productos.json --dry-run"), "{out:?}");
    assert_eq!(lines[1], "products");
    assert_eq!(out.stderr, "warn");
    assert_eq!(out.exit_code, Some(3));
    assert!(out
        .command
        .starts_with("php spark ragnos:make --from-spec="));

    // An invalid spec never reaches PHP; neither does a folder without spark.
    let mut bad = example();
    bad["fields"][0]["type"] = json!("combo");
    let bad = serde_json::to_string(&bad).unwrap();
    assert!(make::run_make(project.path(), &bad, "x.json", true, None)
        .await
        .is_err());
    let empty = tempfile::tempdir().unwrap();
    assert!(make::run_make(empty.path(), &text, "x.json", true, None)
        .await
        .is_err());
}

#[test]
fn maps_oracle_types_like_ragnos() {
    let field = |data_type: &str, column_type: &str| {
        map_column(&col("c", data_type, column_type, true), None, None)
    };
    assert_eq!(field("NUMBER", "NUMBER(1)")["type"], "switch");
    assert_eq!(
        field("NUMBER", "NUMBER(10)")["rules"],
        "permit_empty|integer"
    );
    assert_eq!(field("NUMBER", "INTEGER")["type"], "number");
    assert_eq!(field("NUMBER", "NUMBER(10,2)")["type"], "money");
    assert_eq!(field("NUMBER", "NUMBER")["type"], "money");
    assert_eq!(
        field("VARCHAR2", "VARCHAR2(80 CHAR)")["rules"],
        "permit_empty|max_length[80]"
    );
    assert_eq!(field("CLOB", "CLOB")["type"], "textarea");
    // Like Ragnos, an Oracle DATE is a date field.
    assert_eq!(field("DATE", "DATE")["type"], "date");
    assert_eq!(field("TIMESTAMP(6)", "TIMESTAMP")["type"], "datetime");
    assert_eq!(ragnos_name("CUSTOMER_ID"), "customer_id");
    assert_eq!(ragnos_name("productLine"), "productLine");
    assert_eq!(uppercase_stored_name("gen_usuarios"), "GEN_USUARIOS");
    assert_eq!(uppercase_stored_name("productLine"), "productLine");
}

#[test]
fn maps_sqlserver_types_like_ragnos() {
    let field = |data_type: &str, column_type: &str| {
        map_column(&col("c", data_type, column_type, true), None, None)
    };
    assert_eq!(field("bit", "bit")["type"], "switch");
    assert_eq!(field("bit", "bit(8)").get("type"), None);
    assert_eq!(
        field("nvarchar", "nvarchar(80)")["rules"],
        "permit_empty|max_length[80]"
    );
    assert_eq!(field("nvarchar", "nvarchar(max)")["type"], "textarea");
    assert_eq!(field("varchar", "varchar(max)")["type"], "textarea");
    assert_eq!(field("ntext", "ntext")["type"], "textarea");
    assert_eq!(
        field("uniqueidentifier", "uniqueidentifier").get("type"),
        None
    );
    for date in ["datetime", "datetime2", "smalldatetime", "datetimeoffset"] {
        assert_eq!(field(date, date)["type"], "datetime", "{date}");
    }
    assert_eq!(field("date", "date")["type"], "date");
    for money in ["money", "smallmoney", "decimal", "float", "real"] {
        assert_eq!(field(money, money)["type"], "money", "{money}");
    }
}

#[test]
fn sqlserver_defaults_lose_parentheses_and_prefix() {
    for (stored, literal) in [
        ("((0))", "0"),
        ("((-1.50))", "-1.50"),
        ("(N'it''s')", "'it''s'"),
        ("('abc')", "'abc'"),
        ("(getdate())", "getdate()"),
        ("(NULL)", "NULL"),
    ] {
        assert_eq!(sqlserver_default_literal(stored), literal);
    }
}

#[test]
fn maps_firebird_types_like_ragnos() {
    let field = |data_type: &str, column_type: &str| {
        map_column(&col("c", data_type, column_type, true), None, None)
    };
    assert_eq!(field("BOOLEAN", "BOOLEAN")["type"], "switch");
    assert_eq!(field("SMALLINT", "SMALLINT")["type"], "number");
    assert_eq!(field("INT128", "INT128")["type"], "number");
    for decimal in ["DECFLOAT", "DOUBLE PRECISION", "FLOAT", "NUMERIC"] {
        assert_eq!(field(decimal, decimal)["type"], "money", "{decimal}");
    }
    assert_eq!(
        field("VARCHAR", "VARCHAR(80)")["rules"],
        "permit_empty|max_length[80]"
    );
    assert_eq!(
        field("BLOB SUB_TYPE TEXT", "BLOB SUB_TYPE TEXT")["type"],
        "textarea"
    );
    let zoned = "TIMESTAMP WITH TIME ZONE";
    assert_eq!(field(zoned, zoned)["type"], "datetime");
}

#[test]
fn firebird_smallint_checked_as_0_or_1_is_a_switch() {
    let source = |checks: &[&str]| {
        let checks: Vec<String> = checks.iter().map(|c| c.to_string()).collect();
        let source = TableSource {
            columns: vec![
                col("ACTIVE", "SMALLINT", "SMALLINT", false),
                col("INACTIVE", "SMALLINT", "SMALLINT", false),
            ],
            ..Default::default()
        };
        with_firebird_booleans(source, &checks)
            .columns
            .iter()
            .map(|c| c.column_type == "BOOLEAN")
            .collect::<Vec<_>>()
    };
    assert_eq!(source(&["CHECK (ACTIVE IN (0, 1))"]), [true, false]);
    assert_eq!(source(&["check (inactive in (1,0))"]), [false, true]);
    assert_eq!(source(&["CHECK (\"ACTIVE\" IN (0,1))"]), [true, false]);
    assert_eq!(source(&["CHECK (ACTIVE IN (0, 1, 2))"]), [false, false]);
}
