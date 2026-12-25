//! Table changes in DuckDB.
//!
//! `ALTER TABLE` takes one change at a time and refuses most of them while
//! the table has indexes or triggers, or while a foreign key of another table
//! points at it. Keys, foreign keys and constrained columns cannot be altered
//! at all. So a migration, inside one transaction:
//!
//! 1. sets aside the rows of the tables to create again and drops them,
//! 2. alters the others in place, without their indexes meanwhile, and
//! 3. creates the tables with their new definition and brings the rows back.

use std::collections::{BTreeSet, HashMap, HashSet};

use super::backend::schema_or_main;
use super::introspector::{fetch_rows, is_sequence_default, text};
use super::references::{self, SelfReference};
use crate::db::backend::DatabaseBackend;
use crate::db::dialect::{Dialect, DUCKDB_DIALECT};
use crate::db::engine::DbEngine;
use crate::db::error::PyroError;
use crate::db::models::MigrationStatement;
use crate::db::safe_mode::DangerLevel;
use crate::db::schema_design::{
    build_migration, creation_order, data_loss_risks, default_sql, fetch_design_schema,
    foreign_keys_equal, key, key_set, mentions_identifier, primary_key_columns, run_migration,
    same_default, source_name, statement, DesignColumn, DesignForeignKey, DesignTable,
    DesignedSchema, SchemaMigration,
};

/// Copy of a table while it is created again.
const COPY_PREFIX: &str = "pyro_rebuild_";

/// What the design model has no place for and a table must not lose when it
/// is created again.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct TableExtras {
    comment: Option<String>,
    indexes: Vec<Dependent>,
    triggers: Vec<Dependent>,
    /// `CHECK` and `UNIQUE`.
    constraints: Vec<Constraint>,
    /// Lowercase column → collation.
    collations: HashMap<String, String>,
    /// Lowercase column → `nextval('…')` of the sequence that numbers it.
    sequences: HashMap<String, String>,
    /// Highest level of the rows that reference others of the same table.
    last_level: usize,
}

/// An index or a trigger, with its `CREATE` statement.
#[derive(Debug, Clone, PartialEq)]
struct Dependent {
    name: String,
    sql: String,
    comment: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
struct Constraint {
    name: String,
    sql: String,
    columns: Vec<String>,
}

/// Extras of every table of a schema, by lowercase name.
pub async fn table_extras(
    backend: &dyn DatabaseBackend,
    schema: &str,
) -> Result<HashMap<String, TableExtras>, PyroError> {
    let of_schema = format!(
        "database_name = current_database() AND schema_name = {}",
        literal(schema_or_main(schema))
    );
    let mut found: HashMap<String, TableExtras> = HashMap::new();
    let sql = format!(
        "SELECT 'table', table_name, NULL, sql, comment FROM duckdb_tables() WHERE {of_schema} \
         UNION ALL SELECT 'index', table_name, index_name, sql, comment FROM duckdb_indexes() \
             WHERE {of_schema} \
         UNION ALL SELECT 'trigger', table_name, trigger_name, sql, comment FROM duckdb_triggers() \
             WHERE {of_schema} \
         ORDER BY 1, 2, 3"
    );
    for row in fetch_rows(backend, &sql).await? {
        let extras = found.entry(key(&text(&row, 1))).or_default();
        let comment = Some(text(&row, 4)).filter(|comment| !comment.is_empty());
        let dependent = Dependent {
            name: text(&row, 2),
            sql: text(&row, 3).trim().trim_end_matches(';').to_string(),
            comment: comment.clone(),
        };
        match text(&row, 0).as_str() {
            "table" => {
                extras.comment = comment;
                extras.collations = collations(&dependent.sql);
            }
            "index" => extras.indexes.push(dependent),
            _ => extras.triggers.push(dependent),
        }
    }
    let sql = format!(
        "SELECT table_name, constraint_text, to_json(constraint_column_names), constraint_name \
         FROM duckdb_constraints() WHERE {of_schema} AND constraint_type IN ('CHECK', 'UNIQUE') \
         ORDER BY table_name, constraint_index"
    );
    for row in fetch_rows(backend, &sql).await? {
        let extras = found.entry(key(&text(&row, 0))).or_default();
        extras.constraints.push(Constraint {
            name: text(&row, 3),
            sql: text(&row, 1),
            columns: serde_json::from_str(&text(&row, 2)).unwrap_or_default(),
        });
    }
    let sql = format!(
        "SELECT table_name, column_name, column_default FROM duckdb_columns() \
         WHERE {of_schema} AND contains(lower(column_default), 'nextval(')"
    );
    for row in fetch_rows(backend, &sql).await? {
        let default = text(&row, 2);
        if is_sequence_default(&default) {
            let extras = found.entry(key(&text(&row, 0))).or_default();
            extras.sequences.insert(key(&text(&row, 1)), default);
        }
    }
    Ok(found)
}

/// Collations by lowercase column, which only the `CREATE TABLE` has.
fn collations(create_sql: &str) -> HashMap<String, String> {
    let tokens = tokenize(create_sql);
    let words: Vec<&Token> = tokens.iter().filter(|token| !token.is_space()).collect();
    words
        .windows(4)
        .filter(|w| w[1].is_word("VARCHAR") && w[2].is_word("COLLATE"))
        .filter_map(|w| Some((key(&w[0].identifier()?), w[3].text.to_string())))
        .collect()
}

/// References of a table to itself.
fn self_references(table: &DesignTable) -> Vec<SelfReference> {
    table
        .foreign_keys
        .iter()
        .filter(|fk| {
            fk.referenced_schema.is_none() && key(&fk.referenced_table) == key(&table.name)
        })
        .map(|fk| SelfReference {
            columns: fk.columns.clone(),
            referenced: fk.referenced_columns.clone(),
        })
        .collect()
}

/// References of the designed table to itself, with the columns it has today.
/// One with a new column has nothing to follow yet.
fn current_references(old: &DesignTable, new: &DesignTable) -> Vec<SelfReference> {
    let today = |names: &[String]| -> Option<Vec<String>> {
        names
            .iter()
            .map(|name| {
                let column = new.columns.iter().find(|c| key(&c.name) == key(name))?;
                let source = source_name(&column.original_name, &column.name);
                let previous = old.columns.iter().find(|c| key(&c.name) == source)?;
                Some(previous.name.clone())
            })
            .collect()
    };
    self_references(new)
        .into_iter()
        .filter_map(|reference| {
            Some(SelfReference {
                columns: today(&reference.columns)?,
                referenced: today(&reference.referenced)?,
            })
        })
        .collect()
}

/// Notes in `current` how many steps it takes to load the rows of each table that
/// references itself, now or in the design: a migration may have to do it.
pub async fn measure_references(
    backend: &dyn DatabaseBackend,
    schema: &str,
    current: &mut DesignedSchema,
    desired: &DesignedSchema,
) -> Result<(), PyroError> {
    let desired = follow_renames(desired);
    for old in &mut current.tables {
        let wanted = desired
            .tables
            .iter()
            .find(|new| source_name(&new.original_name, &new.name) == key(&old.name))
            .map(|new| current_references(old, new))
            .unwrap_or_default();
        let table_ref = qualified(schema, &old.name);
        let mut last_level = 0;
        for references in [self_references(old), wanted] {
            last_level =
                last_level.max(references::last_level(backend, &table_ref, &references).await?);
        }
        if let Some(extras) = &mut old.duckdb {
            extras.last_level = last_level;
        }
    }
    Ok(())
}

impl TableExtras {
    /// The same extras under the new names of the table and its columns.
    fn renamed(&self, table: &str, columns: &HashMap<String, String>) -> Self {
        let column = |name: &str| columns.get(&key(name)).cloned().unwrap_or(name.to_string());
        let by_column = |map: &HashMap<String, String>| {
            map.iter()
                .map(|(name, value)| (key(&column(name)), value.clone()))
                .collect()
        };
        let dependents = |list: &[Dependent]| {
            list.iter()
                .map(|dependent| Dependent {
                    sql: rename_identifiers(&dependent.sql, Some(table), columns),
                    ..dependent.clone()
                })
                .collect()
        };
        Self {
            comment: self.comment.clone(),
            indexes: dependents(&self.indexes),
            triggers: dependents(&self.triggers),
            constraints: self
                .constraints
                .iter()
                .map(|constraint| Constraint {
                    name: constraint.name.clone(),
                    sql: rename_identifiers(&constraint.sql, None, columns),
                    columns: constraint.columns.iter().map(|name| column(name)).collect(),
                })
                .collect(),
            collations: by_column(&self.collations),
            sequences: by_column(&self.sequences),
            last_level: self.last_level,
        }
    }

    /// Whether a constraint of the table names the column.
    fn constrains(&self, column: &str) -> bool {
        self.constraints.iter().any(|constraint| {
            constraint
                .columns
                .iter()
                .any(|name| key(name) == key(column))
        })
    }
}

/// A table of the design next to the one it comes from.
struct Pair<'a> {
    old: &'a DesignTable,
    new: &'a DesignTable,
    /// Lowercase old column → new name, for the columns that stay.
    columns: HashMap<String, String>,
    /// Extras with the names of the new table.
    extras: TableExtras,
    /// `ALTER TABLE` cannot express the change.
    recreate: bool,
    /// `ALTER TABLE` needs the table free of indexes and references.
    blocked: bool,
    /// Its triggers write to a table that cannot change meanwhile.
    triggers_apart: bool,
}

impl Pair<'_> {
    fn previous(&self, column: &DesignColumn) -> Option<&DesignColumn> {
        let source = source_name(&column.original_name, &column.name);
        self.old.columns.iter().find(|c| key(&c.name) == source)
    }

    fn dropped(&self) -> impl Iterator<Item = &DesignColumn> {
        self.old
            .columns
            .iter()
            .filter(|column| !self.columns.contains_key(&key(&column.name)))
    }

    fn renamed_table(&self) -> bool {
        self.old.name != self.new.name
    }
}

/// Statements that turn the tables of `from` into those of `to`, to run
/// inside one transaction, and their warnings.
pub fn diff(
    schema: &str,
    from: &DesignedSchema,
    to: &DesignedSchema,
) -> Result<(Vec<MigrationStatement>, Vec<String>), PyroError> {
    let mut plan = Plan {
        schema: schema_or_main(schema).to_string(),
        statements: Vec::new(),
        warnings: Vec::new(),
    };
    let mut pairs = Vec::new();
    let mut created = Vec::new();
    for new in &to.tables {
        let source = source_name(&new.original_name, &new.name);
        match from.tables.iter().find(|t| key(&t.name) == source) {
            Some(old) => pairs.push(pair(old, new)),
            None => created.push(new),
        }
    }
    let kept: HashSet<String> = pairs.iter().map(|pair| key(&pair.old.name)).collect();
    let dropped: Vec<&DesignTable> = from
        .tables
        .iter()
        .filter(|table| !kept.contains(&key(&table.name)))
        .collect();

    compare_foreign_keys(&mut pairs);
    for index in 0..pairs.len() {
        plan.review(&mut pairs[index])?;
    }
    detach_references(&mut pairs);
    set_triggers_apart(&mut pairs);

    for pair in pairs.iter().filter(|pair| pair.triggers_apart) {
        plan.drop_triggers(pair);
    }
    // 1. Tables to create again, those with foreign keys first.
    let recreated: HashMap<String, &Pair> = pairs
        .iter()
        .filter(|pair| pair.recreate)
        .map(|pair| (key(&pair.old.name), pair))
        .collect();
    let old_tables: Vec<&DesignTable> = recreated.values().map(|pair| pair.old).collect();
    for table in creation_order(&old_tables)?.into_iter().rev() {
        plan.set_aside(recreated[&key(&table.name)]);
    }
    for table in creation_order(&dropped)?.into_iter().rev() {
        plan.warnings
            .push(crate::tr!("db.schema_design.__35", name = table.name));
        plan.push(
            format!("DROP TABLE {};", plan.table(&table.name)),
            crate::tr!("db.schema_design.__36", name = table.name),
            DangerLevel::Critical,
            &table.name,
        );
    }

    // 2. Changes in place.
    for pair in pairs.iter().filter(|pair| !pair.recreate) {
        plan.alter(pair);
    }

    // 3. New tables and those set aside, in the order their keys need.
    let recreated: HashMap<String, &Pair> = pairs
        .iter()
        .filter(|pair| pair.recreate)
        .map(|pair| (key(&pair.new.name), pair))
        .collect();
    let mut tables = created;
    tables.extend(recreated.values().map(|pair| pair.new));
    for table in creation_order(&tables)? {
        plan.create(table, recreated.get(&key(&table.name)).copied());
    }
    // Last, so they do not run with the rows that come back.
    for pair in pairs
        .iter()
        .filter(|pair| pair.recreate || pair.blocked || pair.triggers_apart)
    {
        plan.create_dependents(pair, &pair.extras.triggers, "TRIGGER");
    }
    Ok((plan.statements, plan.warnings))
}

fn pair<'a>(old: &'a DesignTable, new: &'a DesignTable) -> Pair<'a> {
    let columns: HashMap<String, String> = new
        .columns
        .iter()
        .filter_map(|column| {
            let source = source_name(&column.original_name, &column.name);
            old.columns
                .iter()
                .find(|c| key(&c.name) == source)
                .map(|_| (source, column.name.clone()))
        })
        .collect();
    let mut extras = old
        .duckdb
        .clone()
        .unwrap_or_default()
        .renamed(&new.name, &columns);
    let mut recreate = false;
    // The designer knows nothing about constraints; other changes may drop one.
    if let Some(wanted) = &new.duckdb {
        let wanted = wanted.renamed(&new.name, &columns).constraints;
        let texts = |list: &[Constraint]| -> BTreeSet<String> {
            list.iter()
                .map(|constraint| constraint.sql.clone())
                .collect()
        };
        recreate = texts(&wanted) != texts(&extras.constraints);
        extras.constraints = wanted;
    }
    Pair {
        old,
        new,
        columns,
        extras,
        recreate,
        blocked: false,
        triggers_apart: false,
    }
}

/// Tables whose foreign keys change are created again: DuckDB can neither add
/// nor drop one.
fn compare_foreign_keys(pairs: &mut [Pair]) {
    let tables: HashMap<String, (String, HashMap<String, String>)> = pairs
        .iter()
        .map(|pair| {
            let renamed = (pair.new.name.clone(), pair.columns.clone());
            (key(&pair.old.name), renamed)
        })
        .collect();
    for pair in pairs.iter_mut() {
        let own: Vec<DesignForeignKey> = pair
            .old
            .foreign_keys
            .iter()
            .map(|fk| {
                let mut fk = fk.clone();
                rename_all(&mut fk.columns, &pair.columns);
                if fk.referenced_schema.is_none() {
                    if let Some((name, columns)) = tables.get(&key(&fk.referenced_table)) {
                        fk.referenced_table = name.clone();
                        rename_all(&mut fk.referenced_columns, columns);
                    }
                }
                fk
            })
            .collect();
        let wanted = &pair.new.foreign_keys;
        let same = own.len() == wanted.len()
            && own
                .iter()
                .all(|fk| wanted.iter().any(|other| foreign_keys_equal(fk, other)));
        pair.recreate |= !same;
    }
}

fn rename_all(names: &mut [String], columns: &HashMap<String, String>) {
    for name in names {
        if let Some(renamed) = columns.get(&key(name)) {
            *name = renamed.clone();
        }
    }
}

/// A table that is dropped, renamed or altered must have no foreign key
/// pointing at it, so the tables with those keys are created again too.
fn detach_references(pairs: &mut [Pair]) {
    loop {
        let blocked: BTreeSet<String> = pairs
            .iter()
            .filter(|pair| pair.recreate || pair.blocked)
            .map(|pair| key(&pair.old.name))
            .collect();
        let mut changed = false;
        for pair in pairs.iter_mut().filter(|pair| !pair.recreate) {
            let detach = pair.old.foreign_keys.iter().any(|fk| {
                fk.referenced_schema.is_none() && blocked.contains(&key(&fk.referenced_table))
            });
            pair.recreate |= detach;
            changed |= detach;
        }
        if !changed {
            return;
        }
    }
}

/// A table cannot be dropped nor altered while a trigger of another writes to it.
fn set_triggers_apart(pairs: &mut [Pair]) {
    let changing: Vec<String> = pairs
        .iter()
        .filter(|pair| pair.recreate || pair.blocked)
        .map(|pair| pair.old.name.clone())
        .collect();
    for pair in pairs.iter_mut() {
        let own = pair.old.name.clone();
        pair.triggers_apart = pair.extras.triggers.iter().any(|trigger| {
            changing
                .iter()
                .any(|name| *name != own && mentions_identifier(&trigger.sql, name))
        });
    }
}

struct Plan {
    schema: String,
    statements: Vec<MigrationStatement>,
    warnings: Vec<String>,
}

impl Plan {
    fn table(&self, name: &str) -> String {
        format!("{}.{}", quoted(&self.schema), quoted(name))
    }

    fn push(&mut self, sql: String, description: String, danger: DangerLevel, target: &str) {
        let destructive = danger == DangerLevel::Critical;
        self.statements
            .push(statement(sql, description, danger, destructive, target));
    }

    fn safe(&mut self, sql: String, description: String, target: &str) {
        self.push(sql, description, DangerLevel::Safe, target);
    }

    /// Decides how a table changes and warns about what can be lost.
    fn review(&mut self, pair: &mut Pair) -> Result<(), PyroError> {
        let old_key: Vec<String> = primary_key_columns(pair.old)
            .iter()
            .map(|name| pair.columns.get(&key(name)).unwrap_or(name).clone())
            .collect();
        let new_key = primary_key_columns(pair.new);
        let key_changes = key_set(&old_key) != key_set(&new_key);
        if key_changes && old_key.is_empty() {
            self.warnings
                .push(crate::tr!("db.schema_design.__22", name = pair.new.name));
        }
        let has_generated = pair.old.columns.iter().any(|column| column.generated);
        let has_index_constraint = !old_key.is_empty()
            || !pair.old.foreign_keys.is_empty()
            || !pair.extras.constraints.is_empty();
        let is_linked = |name: &str| {
            old_key.iter().any(|c| key(c) == key(name))
                || pair.extras.constrains(name)
                || pair
                    .new
                    .foreign_keys
                    .iter()
                    .any(|fk| fk.columns.iter().any(|c| key(c) == key(name)))
        };

        let mut recreate = key_changes;
        let mut blocked = pair.renamed_table();
        for column in &pair.new.columns {
            let Some(old) = pair.previous(column) else {
                if !column.nullable && column.default_value.is_none() && !column.auto_increment {
                    self.warnings.push(crate::tr!(
                        "db.schema_design.__38",
                        name = pair.new.name,
                        name2 = column.name
                    ));
                }
                continue;
            };
            let retyped = !same_type(&old.column_type, &column.column_type);
            let renamed = old.name != column.name;
            if old.generated && (retyped || renamed || !same_default(old, column)) {
                return Err(PyroError::InvalidOperation(crate::tr!(
                    "db.schema_design.__23",
                    name = pair.new.name,
                    name2 = column.name
                )));
            }
            if retyped || old.nullable != column.nullable {
                for risk in data_loss_risks(old, column) {
                    self.warnings.push(format!("{}: {}", pair.new.name, risk));
                }
            }
            blocked |= retyped || renamed || old.nullable != column.nullable;
            recreate |= retyped && is_linked(&column.name);
            recreate |= has_generated && (retyped || renamed);
        }
        for column in pair.dropped() {
            self.warnings.push(crate::tr!(
                "db.schema_design.__25",
                name = pair.old.name,
                name2 = column.name
            ));
            blocked = true;
            recreate |= has_index_constraint || has_generated;
        }
        // Its own foreign key also counts as something that depends on it.
        let references_itself = pair.old.foreign_keys.iter().any(|fk| {
            fk.referenced_schema.is_none() && key(&fk.referenced_table) == key(&pair.old.name)
        });
        recreate |= blocked && references_itself;
        pair.recreate |= recreate;
        pair.blocked = blocked;
        Ok(())
    }

    fn set_aside(&mut self, pair: &Pair) {
        let table = pair.old;
        let copy = self.table(&format!("{COPY_PREFIX}{}", table.name));
        let source = self.table(&table.name);
        let references = current_references(table, pair.new);
        self.safe(
            if references.is_empty() {
                format!("CREATE TABLE {copy} AS SELECT * FROM {source};")
            } else {
                format!(
                    "CREATE TABLE {copy} AS {};",
                    references::rows_with_levels(&source, &references)
                )
            },
            crate::tr!("db.duckdb.design.setAside", name = table.name),
            &table.name,
        );
        self.push(
            format!("DROP TABLE {};", self.table(&table.name)),
            crate::tr!("db.duckdb.design.dropToRecreate", name = table.name),
            DangerLevel::Medium,
            &table.name,
        );
    }

    /// `CREATE TABLE`, with the rows set aside when it existed.
    fn create(&mut self, table: &DesignTable, pair: Option<&Pair>) {
        let extras = pair.map(|pair| pair.extras.clone()).unwrap_or_default();
        self.create_table(table, pair, &extras);
    }

    fn create_table(&mut self, table: &DesignTable, pair: Option<&Pair>, extras: &TableExtras) {
        let name = &table.name;
        let mut lines = Vec::new();
        for column in &table.columns {
            let default = self.default_of(name, column, extras);
            lines.push(format!("  {}", column_definition(column, default, extras)));
        }
        let primary_key = primary_key_columns(table);
        if !primary_key.is_empty() {
            lines.push(format!("  PRIMARY KEY ({})", quoted_list(&primary_key)));
        }
        for constraint in &extras.constraints {
            match self.lost_column(pair, &constraint.columns, &constraint.sql) {
                Some(column) => self.warnings.push(crate::tr!(
                    "db.duckdb.design.constraintDropped",
                    name = name,
                    column = column
                )),
                None => lines.push(format!("  {}", constraint.sql)),
            }
        }
        for fk in &table.foreign_keys {
            let referenced = match &fk.referenced_schema {
                Some(schema) => format!("{}.{}", quoted(schema), quoted(&fk.referenced_table)),
                None => self.table(&fk.referenced_table),
            };
            lines.push(format!(
                "  FOREIGN KEY ({}) REFERENCES {referenced} ({})",
                quoted_list(&fk.columns),
                quoted_list(&fk.referenced_columns)
            ));
        }
        self.safe(
            format!(
                "CREATE TABLE {} (\n{}\n);",
                self.table(name),
                lines.join(",\n")
            ),
            crate::tr!("db.schema_design._b11", name = name),
            name,
        );
        if let Some(pair) = pair {
            self.bring_back(pair);
        }
        if let Some(comment) = &extras.comment {
            self.safe(
                format!(
                    "COMMENT ON TABLE {} IS {};",
                    self.table(name),
                    literal(comment)
                ),
                crate::tr!("db.duckdb.design.tableComment", name = name),
                name,
            );
        }
        for column in table.columns.iter().filter(|c| !c.comment.is_empty()) {
            self.comment(name, column);
        }
        if let Some(pair) = pair {
            self.create_dependents(pair, &pair.extras.indexes, "INDEX");
        }
    }

    /// Rows of the copy into the new table.
    fn bring_back(&mut self, pair: &Pair) {
        let copy = format!("{COPY_PREFIX}{}", pair.old.name);
        let copied: Vec<(&str, &str)> = pair
            .new
            .columns
            .iter()
            .filter(|column| !column.generated)
            .filter_map(|column| {
                let previous = pair.previous(column)?;
                Some((column.name.as_str(), previous.name.as_str()))
            })
            .collect();
        if !copied.is_empty() {
            let list = |names: Vec<&str>| {
                let names: Vec<String> = names.into_iter().map(quoted).collect();
                names.join(", ")
            };
            let insert = format!(
                "INSERT INTO {} ({}) SELECT {}",
                self.table(&pair.new.name),
                list(copied.iter().map(|(new, _)| *new).collect()),
                list(copied.iter().map(|(_, old)| *old).collect()),
            );
            let copy = self.table(&copy);
            let inserts = if current_references(pair.old, pair.new).is_empty() {
                vec![format!("{insert} FROM {copy};")]
            } else {
                references::insert_each_level(&insert, &copy, pair.extras.last_level)
            };
            for insert in inserts {
                self.safe(
                    insert,
                    crate::tr!("db.duckdb.design.bringBack", name = pair.new.name),
                    &pair.new.name,
                );
            }
        }
        for column in &pair.new.columns {
            self.number_after_rows(pair, column);
        }
        self.safe(
            format!("DROP TABLE {};", self.table(&copy)),
            crate::tr!("db.duckdb.design.dropCopy", name = pair.new.name),
            &pair.new.name,
        );
    }

    /// `ALTER TABLE` of everything that changes in a table.
    fn alter(&mut self, pair: &Pair) {
        let name = &pair.new.name;
        let table = self.table(name);
        if pair.blocked {
            self.drop_dependents(pair);
        }
        if pair.renamed_table() {
            self.push(
                format!(
                    "ALTER TABLE {} RENAME TO {};",
                    self.table(&pair.old.name),
                    quoted(name)
                ),
                crate::tr!(
                    "db.schemaDesign.renameTable",
                    old_name = pair.old.name,
                    name = name
                ),
                DangerLevel::Medium,
                name,
            );
        }
        for column in pair.dropped() {
            self.push(
                format!("ALTER TABLE {table} DROP COLUMN {};", quoted(&column.name)),
                crate::tr!("db.schema_design.__26", name = column.name, name2 = name),
                DangerLevel::Critical,
                name,
            );
        }
        for column in &pair.new.columns {
            match pair.previous(column) {
                Some(old) => self.alter_column(pair, old, column),
                None => self.add_column(pair, column),
            }
        }
        if pair.blocked {
            self.create_dependents(pair, &pair.extras.indexes, "INDEX");
        }
    }

    fn add_column(&mut self, pair: &Pair, column: &DesignColumn) {
        let name = &pair.new.name;
        let default = self.default_of(name, column, &pair.extras);
        let definition = column_definition(column, default, &pair.extras);
        self.safe(
            format!("ALTER TABLE {} ADD COLUMN {definition};", self.table(name)),
            crate::tr!("db.schema_design._b5", name = column.name, name2 = name),
            name,
        );
        if !column.comment.is_empty() {
            self.comment(name, column);
        }
    }

    fn alter_column(&mut self, pair: &Pair, old: &DesignColumn, new: &DesignColumn) {
        let name = &pair.new.name;
        let table = self.table(name);
        let column = quoted(&new.name);
        if old.name != new.name {
            self.push(
                format!(
                    "ALTER TABLE {table} RENAME COLUMN {} TO {column};",
                    quoted(&old.name)
                ),
                crate::tr!(
                    "db.schemaDesign.renameColumn",
                    name = old.name,
                    name2 = new.name,
                    name3 = name
                ),
                DangerLevel::Medium,
                name,
            );
        }
        let mut changes = Vec::new();
        if !same_type(&old.column_type, &new.column_type) {
            changes.push(format!("TYPE {}", new.column_type.trim()));
        }
        if old.nullable != new.nullable {
            let change = if new.nullable { "DROP" } else { "SET" };
            changes.push(format!("{change} NOT NULL"));
        }
        if !same_default(old, new) || old.auto_increment != new.auto_increment {
            changes.push(match self.default_of(name, new, &pair.extras) {
                Some(default) => format!("SET DEFAULT {default}"),
                None => "DROP DEFAULT".into(),
            });
        }
        let danger = if data_loss_risks(old, new).is_empty() {
            DangerLevel::Medium
        } else {
            DangerLevel::Critical
        };
        for change in changes {
            self.push(
                format!("ALTER TABLE {table} ALTER COLUMN {column} {change};"),
                crate::tr!("db.schema_design._b9", name = new.name, name2 = name),
                danger,
                name,
            );
        }
        if old.comment != new.comment {
            self.comment(name, new);
        }
        self.number_after_rows(pair, new);
    }

    fn comment(&mut self, table: &str, column: &DesignColumn) {
        let value = if column.comment.is_empty() {
            "NULL".to_string()
        } else {
            literal(&column.comment)
        };
        self.safe(
            format!(
                "COMMENT ON COLUMN {}.{} IS {value};",
                self.table(table),
                quoted(&column.name)
            ),
            crate::tr!("db.schema_design._b6", name = column.name, name2 = table),
            table,
        );
    }

    /// Default of a column. One that starts to number its rows gets its own
    /// sequence first.
    fn default_of(
        &mut self,
        table: &str,
        column: &DesignColumn,
        extras: &TableExtras,
    ) -> Option<String> {
        if column.generated || !column.auto_increment {
            return column
                .default_value
                .as_deref()
                .map(|value| default_sql(DbEngine::DuckDb, value, column.default_is_expression));
        }
        if let Some(default) = extras.sequences.get(&key(&column.name)) {
            return Some(default.clone());
        }
        let (create, default) = new_sequence(&self.schema, table, &column.name);
        self.safe(
            create,
            crate::tr!(
                "db.duckdb.design.sequence",
                name = column.name,
                name2 = table
            ),
            table,
        );
        Some(default)
    }

    /// A column that starts to number rows continues after the ones there are.
    fn number_after_rows(&mut self, pair: &Pair, column: &DesignColumn) {
        let starts = column.auto_increment
            && pair
                .previous(column)
                .is_some_and(|previous| !previous.auto_increment);
        if !starts || pair.extras.sequences.contains_key(&key(&column.name)) {
            return;
        }
        let name = &pair.new.name;
        let sequence = sequence_name(name, &column.name);
        self.safe(
            advance_sequence(&self.schema, &sequence, &self.table(name), &column.name),
            crate::tr!(
                "db.duckdb.design.sequence",
                name = column.name,
                name2 = name
            ),
            name,
        );
    }

    fn drop_dependents(&mut self, pair: &Pair) {
        let description = crate::tr!("db.duckdb.design.dropDependents", name = pair.old.name);
        for index in &pair.extras.indexes {
            self.push(
                format!("DROP INDEX {};", self.table(&index.name)),
                description.clone(),
                DangerLevel::Medium,
                &pair.new.name,
            );
        }
        if !pair.triggers_apart {
            self.drop_triggers(pair);
        }
    }

    fn drop_triggers(&mut self, pair: &Pair) {
        for trigger in &pair.extras.triggers {
            self.push(
                format!(
                    "DROP TRIGGER {} ON {};",
                    quoted(&trigger.name),
                    self.table(&pair.old.name)
                ),
                crate::tr!("db.duckdb.design.dropDependents", name = pair.old.name),
                DangerLevel::Medium,
                &pair.new.name,
            );
        }
    }

    fn create_dependents(&mut self, pair: &Pair, dependents: &[Dependent], object: &str) {
        let name = &pair.new.name;
        for dependent in dependents {
            if let Some(column) = self.lost_column(Some(pair), &[], &dependent.sql) {
                self.warnings.push(crate::tr!(
                    "db.schema_design.__41",
                    name = name,
                    column = column
                ));
                continue;
            }
            let description = crate::tr!("db.schema_design.__42", name = name);
            self.safe(format!("{};", dependent.sql), description.clone(), name);
            if let (Some(comment), "INDEX") = (&dependent.comment, object) {
                self.safe(
                    format!(
                        "COMMENT ON INDEX {} IS {};",
                        self.table(&dependent.name),
                        literal(comment)
                    ),
                    description,
                    name,
                );
            }
        }
    }

    /// Dropped column that a constraint, an index or a trigger needs.
    fn lost_column(&self, pair: Option<&Pair>, columns: &[String], sql: &str) -> Option<String> {
        pair?
            .dropped()
            .find(|dropped| {
                if columns.is_empty() {
                    mentions_identifier(sql, &dropped.name)
                } else {
                    columns.iter().any(|name| key(name) == key(&dropped.name))
                }
            })
            .map(|dropped| dropped.name.clone())
    }
}

/// `name TYPE DEFAULT … NOT NULL`, or the expression of a generated column.
fn column_definition(
    column: &DesignColumn,
    default: Option<String>,
    extras: &TableExtras,
) -> String {
    let mut sql = format!("{} {}", quoted(&column.name), column.column_type.trim());
    let is_text = same_type(&column.column_type, "VARCHAR");
    if let Some(collation) = extras
        .collations
        .get(&key(&column.name))
        .filter(|_| is_text)
    {
        sql.push_str(&format!(" COLLATE {collation}"));
    }
    if column.generated {
        let expression = column.default_value.as_deref().unwrap_or("NULL");
        return format!("{sql} GENERATED ALWAYS AS ({expression}) VIRTUAL");
    }
    if let Some(default) = default {
        sql.push_str(&format!(" DEFAULT {default}"));
    }
    if !column.nullable {
        sql.push_str(" NOT NULL");
    }
    sql
}

/// DuckDB ignores the length of a text and names each type in one way.
pub fn same_type(a: &str, b: &str) -> bool {
    fn canonical(column_type: &str) -> String {
        let lower = column_type.trim().to_lowercase();
        let lower: String = lower.split_whitespace().collect::<Vec<_>>().join(" ");
        let (base, arguments) = match lower.split_once('(') {
            Some((base, rest)) if rest.ends_with(')') => (base.trim(), Some(rest)),
            _ => (lower.as_str(), None),
        };
        let base = match base {
            "varchar" | "char" | "bpchar" | "text" | "string" | "nvarchar"
            | "character varying" | "character" => return "varchar".into(),
            "int" | "int4" | "signed" | "integer" => "integer",
            "int8" | "long" | "bigint" => "bigint",
            "int2" | "short" | "smallint" => "smallint",
            "int1" | "tinyint" => "tinyint",
            "bool" | "logical" | "boolean" => "boolean",
            "float4" | "real" | "float" => "float",
            "float8" | "double precision" | "double" => "double",
            "numeric" | "decimal" => {
                let arguments = arguments.unwrap_or("18,3)").replace(' ', "");
                return format!("decimal({arguments}");
            }
            "datetime" | "timestamp" | "timestamp without time zone" => "timestamp",
            "timestamptz" | "timestamp with time zone" => "timestamptz",
            "bytea" | "binary" | "varbinary" | "blob" => "blob",
            _ => return lower,
        };
        base.into()
    }
    canonical(a) == canonical(b)
}

/// Name of the sequence PyroStudio creates for a column.
pub fn sequence_name(table: &str, column: &str) -> String {
    format!("{table}_{column}_seq")
}

/// `CREATE SEQUENCE` for an auto-numbered column and its default.
pub fn new_sequence(schema: &str, table: &str, column: &str) -> (String, String) {
    let sequence = qualified(schema, &sequence_name(table, column));
    (
        format!("CREATE SEQUENCE IF NOT EXISTS {sequence};"),
        format!("nextval({})", literal(&sequence)),
    )
}

/// Moves a sequence past the highest value of a column. DuckDB can neither
/// restart a sequence nor set its value, only ask it for more numbers.
fn advance_sequence(schema: &str, sequence: &str, table_ref: &str, column: &str) -> String {
    advance(
        &qualified(schema, sequence),
        &literal(schema_or_main(schema)),
        sequence,
        table_ref,
        column,
    )
}

/// The same for the current schema of whoever runs it, from the default of the
/// column. `None` when its sequence is in another schema.
pub fn advance_sequence_here(
    schema: &str,
    default: &str,
    table: &str,
    column: &str,
) -> Option<String> {
    let (sequence_schema, sequence) = sequence_of_default(default)?;
    sequence_schema
        .is_none_or(|owner| key(&owner) == key(schema))
        .then(|| {
            advance(
                &quoted(&sequence),
                "current_schema()",
                &sequence,
                &quoted(table),
                column,
            )
        })
}

fn advance(
    sequence_ref: &str,
    schema_sql: &str,
    sequence: &str,
    table_ref: &str,
    column: &str,
) -> String {
    format!(
        "SELECT count(nextval({})) FROM range((\
            SELECT coalesce(ceil((t.highest - coalesce(s.last_value, s.start_value - s.increment_by)) \
                / greatest(s.increment_by, 1)), 0)::BIGINT \
            FROM (SELECT max({})::HUGEINT AS highest FROM {table_ref}) t, duckdb_sequences() s \
            WHERE s.database_name = current_database() AND s.schema_name = {schema_sql} \
              AND s.sequence_name = {}));",
        literal(sequence_ref),
        quoted(column),
        literal(sequence)
    )
}

/// After rows came in with their own numbers, moves the sequence of each
/// column past them.
pub async fn sync_sequences(
    backend: &dyn DatabaseBackend,
    schema: &str,
    table: &str,
) -> Result<Vec<String>, PyroError> {
    let schema = schema_or_main(schema);
    let sql = format!(
        "SELECT column_name, column_default FROM duckdb_columns() \
         WHERE database_name = current_database() AND schema_name = {} AND table_name = {} \
             AND contains(lower(column_default), 'nextval(')",
        literal(schema),
        literal(table)
    );
    let table_ref = qualified(schema, table);
    Ok(fetch_rows(backend, &sql)
        .await?
        .iter()
        .filter_map(|row| {
            let (sequence_schema, sequence) = sequence_of_default(&text(row, 1))?;
            Some(advance_sequence(
                sequence_schema.as_deref().unwrap_or(schema),
                &sequence,
                &table_ref,
                &text(row, 0),
            ))
        })
        .collect())
}

/// Schema and name in `nextval('"main"."t_id_seq"')`.
fn sequence_of_default(default: &str) -> Option<(Option<String>, String)> {
    let inner = default.split_once('\'')?.1.rsplit_once('\'')?.0;
    let inner = inner.replace("''", "'");
    let mut names: Vec<String> = tokenize(&inner)
        .iter()
        .filter_map(Token::identifier)
        .collect();
    let name = names.pop()?;
    Some((names.pop(), name))
}

/// Applies a change to one table of a schema and returns its statements:
/// nothing runs yet.
pub async fn plan_table_change(
    backend: &dyn DatabaseBackend,
    schema: &str,
    table: &str,
    change: impl FnOnce(&mut DesignTable) -> Result<(), PyroError>,
) -> Result<SchemaMigration, PyroError> {
    let mut current = fetch_design_schema(backend, schema_or_main(schema)).await?;
    let mut desired = current.clone();
    let edited = desired
        .tables
        .iter_mut()
        .find(|t| key(&t.name) == key(table))
        .ok_or_else(|| {
            PyroError::InvalidOperation(crate::tr!("common.db_table___2", table = table))
        })?;
    change(edited)?;
    measure_references(backend, schema, &mut current, &desired).await?;
    build_migration(schema_or_main(schema), DbEngine::DuckDb, &current, &desired)
}

/// Foreign keys written with the previous name of a table or a column follow
/// it to the new one.
pub fn follow_renames(design: &DesignedSchema) -> DesignedSchema {
    fn current_name<'a>(
        name: &str,
        mut named: impl Iterator<Item = (&'a str, &'a Option<String>)> + Clone,
    ) -> Option<String> {
        if named.clone().any(|(current, _)| key(current) == key(name)) {
            return None;
        }
        named
            .find(|(_, original)| original.as_deref().map(key) == Some(key(name)))
            .map(|(current, _)| current.to_string())
    }
    fn follow_columns(names: &mut [String], table: Option<&DesignTable>) {
        let Some(table) = table else { return };
        for name in names {
            let columns = table.columns.iter();
            let renamed = current_name(name, columns.map(|c| (c.name.as_str(), &c.original_name)));
            if let Some(renamed) = renamed {
                *name = renamed;
            }
        }
    }
    let mut followed = design.clone();
    for table in &mut followed.tables {
        let own = design.tables.iter().find(|t| t.name == table.name);
        for fk in &mut table.foreign_keys {
            follow_columns(&mut fk.columns, own);
            if fk.referenced_schema.is_some() {
                continue;
            }
            let tables = design.tables.iter();
            let renamed = current_name(
                &fk.referenced_table,
                tables.map(|t| (t.name.as_str(), &t.original_name)),
            );
            if let Some(renamed) = renamed {
                fk.referenced_table = renamed;
            }
            let referenced = key(&fk.referenced_table);
            let target = design.tables.iter().find(|t| key(&t.name) == referenced);
            follow_columns(&mut fk.referenced_columns, target);
        }
    }
    followed
}

/// Renames a table along with whatever stops DuckDB from doing it: its
/// indexes and the foreign keys that point at it.
pub async fn rename_table(
    backend: &dyn DatabaseBackend,
    schema: &str,
    table: &str,
    new_name: &str,
) -> Result<(), PyroError> {
    // Also checks the name.
    DUCKDB_DIALECT.quote_identifier(new_name)?;
    let migration = plan_table_change(backend, schema, table, |table| {
        table.name = new_name.trim().to_string();
        Ok(())
    })
    .await?;
    run_migration(backend, schema_or_main(schema), &migration).await?;
    Ok(())
}

/// Drops an index, the primary key (`PRIMARY`) or a `UNIQUE` constraint.
pub async fn drop_index(
    backend: &dyn DatabaseBackend,
    schema: &str,
    table: &str,
    index: &str,
) -> Result<(), PyroError> {
    let schema = schema_or_main(schema);
    let extras = table_extras(backend, schema)
        .await?
        .remove(&key(table))
        .unwrap_or_default();
    let is_unique = extras.constraints.iter().any(|c| c.name == index);
    if index != "PRIMARY" && !is_unique {
        let sql = DUCKDB_DIALECT.drop_index(Some(schema), table, index)?;
        backend.execute_query(&sql, None).await?;
        return Ok(());
    }
    let migration = plan_table_change(backend, schema, table, |table| {
        if let Some(extras) = &mut table.duckdb {
            extras
                .constraints
                .retain(|constraint| constraint.name != index);
        }
        if index == "PRIMARY" {
            for column in table.columns.iter_mut().filter(|c| c.primary_key) {
                column.primary_key = false;
                if column.auto_increment {
                    // It still numbers its rows, now as a plain default.
                    column.auto_increment = false;
                    column.default_value = extras.sequences.get(&key(&column.name)).cloned();
                    column.default_is_expression = true;
                }
            }
        }
        Ok(())
    })
    .await?;
    run_migration(backend, schema, &migration).await?;
    Ok(())
}

/// Copies a table with its keys, constraints and comments, but not its
/// indexes: their names would be taken.
pub async fn duplicate_table(
    backend: &dyn DatabaseBackend,
    schema: &str,
    table: &str,
    new_name: &str,
    with_data: bool,
) -> Result<(), PyroError> {
    DUCKDB_DIALECT.quote_identifier(new_name)?;
    let schema = schema_or_main(schema);
    let design = fetch_design_schema(backend, schema).await?;
    let original = design
        .tables
        .iter()
        .find(|t| key(&t.name) == key(table))
        .ok_or_else(|| {
            PyroError::InvalidOperation(crate::tr!("common.db_table___2", table = table))
        })?;
    let mut copy = original.clone();
    copy.name = new_name.trim().to_string();
    for fk in &mut copy.foreign_keys {
        if fk.referenced_schema.is_none() && key(&fk.referenced_table) == key(&original.name) {
            fk.referenced_table = copy.name.clone();
        }
    }
    let extras = TableExtras {
        // The copy numbers its rows on its own.
        sequences: HashMap::new(),
        indexes: Vec::new(),
        triggers: Vec::new(),
        ..original.duckdb.clone().unwrap_or_default()
    };
    let mut plan = Plan {
        schema: schema.to_string(),
        statements: Vec::new(),
        warnings: Vec::new(),
    };
    plan.create_table(&copy, None, &extras);
    if with_data {
        let columns: Vec<String> = copy
            .columns
            .iter()
            .filter(|column| !column.generated)
            .map(|column| column.name.clone())
            .collect();
        let columns = quoted_list(&columns);
        let source = plan.table(&original.name);
        let insert = format!(
            "INSERT INTO {} ({columns}) SELECT {columns}",
            plan.table(&copy.name)
        );
        let references = self_references(original);
        if references.is_empty() {
            plan.safe(
                format!("{insert} FROM {source};"),
                String::new(),
                &copy.name,
            );
        } else {
            let last_level = references::last_level(backend, &source, &references).await?;
            let staging = plan.table(&format!("{COPY_PREFIX}{}", copy.name));
            let mut statements = vec![format!(
                "CREATE TABLE {staging} AS {};",
                references::rows_with_levels(&source, &references)
            )];
            statements.extend(references::insert_each_level(&insert, &staging, last_level));
            statements.push(format!("DROP TABLE {staging};"));
            for statement in statements {
                plan.safe(statement, String::new(), &copy.name);
            }
        }
        for column in copy.columns.iter().filter(|c| c.auto_increment) {
            let sequence = sequence_name(&copy.name, &column.name);
            let table_ref = plan.table(&copy.name);
            plan.safe(
                advance_sequence(schema, &sequence, &table_ref, &column.name),
                String::new(),
                &copy.name,
            );
        }
    }
    let migration = SchemaMigration {
        up: plan.statements,
        down: Vec::new(),
        up_sql: String::new(),
        down_sql: String::new(),
        warnings: Vec::new(),
        has_changes: true,
    };
    run_migration(backend, schema, &migration).await?;
    Ok(())
}

/// Extras of a table as the migration leaves them, to undo it.
pub fn extras_after(original: &DesignTable, designed: &DesignTable) -> TableExtras {
    let pair = pair(original, designed);
    let mut extras = pair.extras.clone();
    for column in designed.columns.iter().filter(|c| c.auto_increment) {
        extras
            .sequences
            .entry(key(&column.name))
            .or_insert_with(|| {
                // The migration created it; only the name matters here.
                format!(
                    "nextval({})",
                    literal(&sequence_name(&designed.name, &column.name))
                )
            });
    }
    let lost: Vec<String> = pair.dropped().map(|column| column.name.clone()).collect();
    extras.constraints.retain(|c| {
        !c.columns
            .iter()
            .any(|name| lost.iter().any(|l| key(l) == key(name)))
    });
    let survives = |dependent: &Dependent| {
        !lost
            .iter()
            .any(|name| mentions_identifier(&dependent.sql, name))
    };
    extras.indexes.retain(survives);
    extras.triggers.retain(survives);
    extras
}

fn quoted(name: &str) -> String {
    DUCKDB_DIALECT.quote_name(name)
}

fn quoted_list(names: &[String]) -> String {
    let names: Vec<String> = names.iter().map(|name| quoted(name)).collect();
    names.join(", ")
}

fn qualified(schema: &str, name: &str) -> String {
    format!("{}.{}", quoted(schema_or_main(schema)), quoted(name))
}

fn literal(text: &str) -> String {
    DUCKDB_DIALECT.string_literal(text)
}

/// Piece of a statement of the catalog, which has no comments.
struct Token<'a> {
    text: &'a str,
}

impl Token<'_> {
    fn is_space(&self) -> bool {
        self.text.starts_with(char::is_whitespace)
    }

    fn is_word(&self, word: &str) -> bool {
        self.text.eq_ignore_ascii_case(word)
    }

    /// Content of a text between single quotes.
    fn string(&self) -> Option<String> {
        let inner = self.text.strip_prefix('\'')?.strip_suffix('\'')?;
        Some(inner.replace("''", "'"))
    }

    /// Name without its quotes; `None` for texts, numbers and symbols.
    fn identifier(&self) -> Option<String> {
        if let Some(inner) = self.text.strip_prefix('"') {
            return Some(inner.strip_suffix('"')?.replace("\"\"", "\""));
        }
        self.text
            .starts_with(|c: char| c.is_alphabetic() || c == '_')
            .then(|| self.text.to_string())
    }
}

fn tokenize(sql: &str) -> Vec<Token<'_>> {
    let mut tokens = Vec::new();
    let mut rest = sql;
    while let Some(first) = rest.chars().next() {
        let length = if first == '\'' || first == '"' {
            quoted_length(rest, first)
        } else if first.is_whitespace() {
            length_while(rest, char::is_whitespace)
        } else if first.is_alphanumeric() || first == '_' {
            length_while(rest, |c| c.is_alphanumeric() || c == '_' || c == '$')
        } else {
            first.len_utf8()
        };
        let (text, tail) = rest.split_at(length);
        tokens.push(Token { text });
        rest = tail;
    }
    tokens
}

/// Schema and name at the start of a text: `ventas.precio (x) AS …`.
pub fn leading_name(sql: &str) -> Option<(Option<String>, String)> {
    let tokens = tokenize(sql);
    let mut tokens = tokens.iter().filter(|token| !token.is_space());
    let first = tokens.next()?.identifier()?;
    if tokens.next().is_some_and(|token| token.text == ".") {
        return Some((Some(first), tokens.next()?.identifier()?));
    }
    Some((None, first))
}

/// Removes the schema from the names of its own objects, also in the text of
/// `nextval('…')`, so that the statement works in any other schema. `objects` has
/// their lowercase names: `ventas.total` may be a column of a table `ventas`.
pub fn unqualify(sql: &str, schema: &str, objects: &HashSet<String>) -> String {
    let tokens = tokenize(sql);
    let is_dot = |index: usize| tokens.get(index).is_some_and(|token| token.text == ".");
    let mut out = String::with_capacity(sql.len());
    let mut index = 0;
    while let Some(token) = tokens.get(index) {
        let owner = token.identifier().filter(|name| key(name) == key(schema));
        let object = tokens.get(index + 2).and_then(Token::identifier);
        let is_prefix = owner.is_some()
            && is_dot(index + 1)
            && !(index > 0 && is_dot(index - 1))
            && object.is_some_and(|name| objects.contains(&key(&name)));
        if is_prefix {
            index += 2;
            continue;
        }
        let in_sequence_call = index > 1
            && tokens[index - 1].text == "("
            && (tokens[index - 2].is_word("nextval") || tokens[index - 2].is_word("currval"));
        if let (true, Some(inner)) = (in_sequence_call, token.string()) {
            out.push_str(&literal(&unqualify(&inner, schema, objects)));
        } else {
            out.push_str(token.text);
        }
        index += 1;
    }
    out
}

fn length_while(text: &str, belongs: impl Fn(char) -> bool) -> usize {
    text.find(|c| !belongs(c)).unwrap_or(text.len())
}

/// Length of a quoted text; a doubled quote does not close it.
fn quoted_length(text: &str, quote: char) -> usize {
    let mut chars = text.char_indices().skip(1).peekable();
    while let Some((index, c)) = chars.next() {
        if c == quote && chars.next_if(|(_, next)| *next == quote).is_none() {
            return index + 1;
        }
    }
    text.len()
}

/// Rewrites the names of columns, and of the table after the first `ON`.
fn rename_identifiers(sql: &str, table: Option<&str>, columns: &HashMap<String, String>) -> String {
    let tokens = tokenize(sql);
    let table_at = table.and_then(|_| {
        let on = tokens.iter().position(|token| token.is_word("ON"))?;
        let mut name = on + 1;
        while tokens.get(name)?.is_space() {
            name += 1;
        }
        // `schema.table`
        while tokens.get(name + 1).is_some_and(|token| token.text == ".") {
            name += 2;
        }
        Some(name)
    });
    tokens
        .iter()
        .enumerate()
        .map(|(index, token)| {
            if Some(index) == table_at {
                return table.map_or_else(|| token.text.to_string(), quoted);
            }
            if table.is_some() && table_at.is_none_or(|at| index < at) {
                return token.text.to_string();
            }
            token
                .identifier()
                .and_then(|name| {
                    let renamed = columns.get(&key(&name))?;
                    (renamed != &name).then(|| quoted(renamed))
                })
                .unwrap_or_else(|| token.text.to_string())
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn renames(pairs: &[(&str, &str)]) -> HashMap<String, String> {
        pairs
            .iter()
            .map(|(old, new)| (old.to_string(), new.to_string()))
            .collect()
    }

    #[test]
    fn names_change_only_where_they_are_names() {
        let columns = renames(&[("b", "c d"), ("on", "x")]);
        assert_eq!(
            rename_identifiers(
                "CREATE INDEX b ON \"o x\".t(b, lower(\"B\"))",
                Some("t2"),
                &columns
            ),
            "CREATE INDEX b ON \"o x\".\"t2\"(\"c d\", lower(\"c d\"))"
        );
        assert_eq!(
            rename_identifiers("CHECK((b <> 'b''s b'))", None, &columns),
            "CHECK((\"c d\" <> 'b''s b'))"
        );
    }

    #[test]
    fn collations_and_sequences_are_read_from_the_catalog_text() {
        let found =
            collations("CREATE TABLE t(a INTEGER, \"n m\" VARCHAR COLLATE nocase, b VARCHAR);");
        assert_eq!(found, renames(&[("n m", "nocase")]));
        assert_eq!(
            sequence_of_default("nextval('s')"),
            Some((None, "s".into()))
        );
        assert_eq!(
            sequence_of_default("nextval('\"o x\".\"t_id_seq\"')"),
            Some((Some("o x".into()), "t_id_seq".into()))
        );
    }

    #[test]
    fn types_with_several_names_are_the_same() {
        assert!(same_type("varchar(50)", "VARCHAR"));
        assert!(same_type("int", "INTEGER"));
        assert!(same_type("numeric(10, 2)", "DECIMAL(10,2)"));
        assert!(same_type("timestamptz", "TIMESTAMP WITH TIME ZONE"));
        assert!(!same_type("DECIMAL(10,2)", "DECIMAL(12,2)"));
        assert!(!same_type("INTEGER[]", "INTEGER"));
        assert!(!same_type("STRUCT(a INTEGER)", "STRUCT(a BIGINT)"));
    }
}
