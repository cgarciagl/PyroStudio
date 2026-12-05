//! Picks the tables an AI request is about, so the prompt carries their schema.
//!
//! A request rarely spells table names exactly: it says "clientes" for
//! `customer`, "pagos" for `payment`, or names a column ("email"). Tables are
//! scored by matches in their name, the parts of their name, their columns and
//! their comment, with a small Spanish/English glossary of common business
//! words, so a request in either language finds tables named in the other.

use std::collections::{HashMap, HashSet};

/// Equivalent words, normalized (lowercase, no accents, singular).
const GLOSSARY: &[&[&str]] = &[
    &["cliente", "customer", "client"],
    &["pago", "payment"],
    &["pedido", "order"],
    &["orden", "order"],
    &["producto", "product", "item"],
    &["articulo", "item", "article", "product"],
    &["factura", "invoice", "bill"],
    &["linea", "line"],
    &["detalle", "detail", "line"],
    &["empleado", "employee", "staff"],
    &["personal", "staff"],
    &["venta", "sale", "invoice"],
    &["compra", "purchase"],
    &["proveedor", "supplier", "vendor", "provider"],
    &["usuario", "user", "account"],
    &["cuenta", "account"],
    &["pelicula", "film", "movie"],
    &["categoria", "category"],
    &["ciudad", "city"],
    &["pais", "country"],
    &["direccion", "address"],
    &["tienda", "store", "shop"],
    &["alquiler", "rental", "rent"],
    &["renta", "rental", "rent"],
    &["inventario", "inventory", "stock"],
    &["existencia", "stock", "inventory"],
    &["idioma", "language"],
    &["lenguaje", "language"],
    &["artista", "artist"],
    &["cancion", "track", "song"],
    &["pista", "track"],
    &["genero", "genre"],
    &["lista", "playlist", "list"],
    &["precio", "price"],
    &["monto", "amount"],
    &["importe", "amount", "total"],
    &["fecha", "date"],
    &["nombre", "name"],
    &["apellido", "surname", "last"],
    &["correo", "email", "mail"],
    &["telefono", "phone"],
    &["envio", "shipment", "shipping"],
    &["almacen", "warehouse"],
    &["marca", "brand"],
    &["departamento", "department"],
    &["puesto", "position", "job", "title"],
    &["salario", "salary"],
    &["sueldo", "salary"],
    &["nomina", "payroll"],
    &["estado", "state", "status"],
    &["sucursal", "branch", "office", "store"],
    &["oficina", "office"],
    &["evento", "event"],
    &["registro", "log", "record"],
    &["bitacora", "log"],
    &["mensaje", "message"],
    &["comentario", "comment"],
    &["etiqueta", "tag", "label"],
    &["grupo", "group"],
    &["rol", "role"],
    &["permiso", "permission"],
    &["sesion", "session"],
    &["reserva", "reservation", "booking"],
    &["habitacion", "room"],
    &["paciente", "patient"],
    &["medico", "doctor", "physician"],
    &["cita", "appointment"],
    &["alumno", "student"],
    &["estudiante", "student"],
    &["curso", "course"],
    &["profesor", "teacher", "professor"],
    &["materia", "subject"],
    &["calificacion", "grade", "score"],
    &["libro", "book"],
    &["autor", "author"],
    &["prestamo", "loan"],
    &["miembro", "member"],
    &["socio", "member", "partner"],
    &["contrato", "contract"],
    &["proyecto", "project"],
    &["tarea", "task"],
    &["equipo", "team", "equipment"],
    &["jugador", "player"],
    &["partido", "match", "game"],
    &["vehiculo", "vehicle", "car"],
    &["coche", "car"],
    &["viaje", "trip", "travel"],
    &["vuelo", "flight"],
    &["pasajero", "passenger"],
    &["ruta", "route"],
    &["moneda", "currency"],
    &["impuesto", "tax"],
    &["descuento", "discount"],
    &["carrito", "cart"],
    &["cupon", "coupon"],
    &["resena", "review"],
    &["valoracion", "rating", "review"],
];

/// Words too common to say anything about a table.
const STOPWORDS: &[&str] = &[
    "the", "and", "for", "with", "from", "por", "los", "las", "del", "con", "que", "una", "uno",
    "para", "cada", "todo", "todos", "all", "each", "per", "top", "cual", "cuales", "como",
    "cuantos", "cuantas", "dame", "muestra", "show", "list", "get", "count", "total", "mas",
    "most", "id",
];

fn strip_accents(c: char) -> char {
    match c {
        'á' | 'à' | 'ä' | 'â' => 'a',
        'é' | 'è' | 'ë' | 'ê' => 'e',
        'í' | 'ì' | 'ï' | 'î' => 'i',
        'ó' | 'ò' | 'ö' | 'ô' => 'o',
        'ú' | 'ù' | 'ü' | 'û' => 'u',
        'ñ' => 'n',
        other => other,
    }
}

fn normalize(word: &str) -> String {
    word.to_lowercase().chars().map(strip_accents).collect()
}

/// The word plus its singular stems (`pagos` → `pago`, `ciudades` → `ciudad`).
fn forms(word: &str) -> Vec<String> {
    let mut out = vec![word.to_string()];
    for suffix in ["s", "es"] {
        if let Some(stem) = word.strip_suffix(suffix).filter(|s| s.len() >= 3) {
            out.push(stem.to_string());
        }
    }
    out
}

/// Lowercase parts of an identifier: `film_actor` → film, actor;
/// `InvoiceLine` → invoice, line.
fn identifier_parts(name: &str) -> Vec<String> {
    let mut parts = Vec::new();
    let mut current = String::new();
    let mut prev_lower = false;
    for c in name.chars() {
        if !c.is_alphanumeric() {
            if !current.is_empty() {
                parts.push(std::mem::take(&mut current));
            }
            prev_lower = false;
            continue;
        }
        if c.is_uppercase() && prev_lower && !current.is_empty() {
            parts.push(std::mem::take(&mut current));
        }
        prev_lower = c.is_lowercase() || c.is_ascii_digit();
        current.push(c);
    }
    if !current.is_empty() {
        parts.push(current);
    }
    parts.into_iter().map(|p| normalize(&p)).collect()
}

/// Words of the request, their singular forms and their glossary equivalents.
fn request_terms(text: &str) -> HashSet<String> {
    let mut terms: HashSet<String> = normalize(text)
        .split(|c: char| !(c.is_alphanumeric() || c == '_'))
        .filter(|w| w.len() >= 3 && !STOPWORDS.contains(w))
        .flat_map(forms)
        .collect();
    let mut extra = Vec::new();
    for group in GLOSSARY {
        if group.iter().any(|w| terms.contains(*w)) {
            extra.extend(group.iter().map(|w| w.to_string()));
        }
    }
    terms.extend(extra);
    terms
}

fn matches(terms: &HashSet<String>, word: &str) -> bool {
    word.len() >= 3 && forms(word).iter().any(|f| terms.contains(f))
}

/// One candidate table and what is known about it.
pub struct TableFacts<'a> {
    pub name: &'a str,
    pub comment: Option<&'a str>,
    pub columns: &'a [String],
}

fn score(terms: &HashSet<String>, table: &TableFacts) -> u32 {
    let full = normalize(table.name);
    let mut score = 0;
    if matches(terms, &full) {
        score += 10;
    }
    let parts = identifier_parts(table.name);
    if parts.len() > 1 {
        score += 5 * parts.iter().filter(|p| matches(terms, p)).count() as u32;
    }
    let column_hits = table
        .columns
        .iter()
        .filter(|c| {
            matches(terms, &normalize(c)) || identifier_parts(c).iter().any(|p| matches(terms, p))
        })
        .count() as u32;
    score += (2 * column_hits).min(6);
    if let Some(comment) = table.comment {
        if normalize(comment)
            .split(|c: char| !c.is_alphanumeric())
            .any(|w| matches(terms, w))
        {
            score += 3;
        }
    }
    score
}

/// Tables most related to `request`, best first, at most `limit`. Tables that
/// join two picked tables through foreign keys fill the remaining room.
/// `links` maps a table to the tables its foreign keys point at.
pub fn rank_tables(
    request: &str,
    tables: &[TableFacts],
    links: &HashMap<String, Vec<String>>,
    limit: usize,
) -> Vec<String> {
    let terms = request_terms(request);
    if terms.is_empty() || limit == 0 {
        return Vec::new();
    }
    let mut scored: Vec<(u32, &str)> = tables
        .iter()
        .map(|t| (score(&terms, t), t.name))
        .filter(|(s, _)| *s > 0)
        .collect();
    scored.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(b.1)));
    let mut picked: Vec<String> = scored
        .iter()
        .take(limit)
        .map(|(_, n)| n.to_string())
        .collect();

    if picked.len() >= 2 && picked.len() < limit {
        let chosen: HashSet<String> = picked.iter().map(|t| t.to_lowercase()).collect();
        let mut bridges: Vec<&str> = tables
            .iter()
            .map(|t| t.name)
            .filter(|name| !chosen.contains(&name.to_lowercase()))
            .filter(|name| {
                let joined: HashSet<String> = links
                    .get(*name)
                    .into_iter()
                    .flatten()
                    .map(|t| t.to_lowercase())
                    .filter(|t| chosen.contains(t))
                    .collect();
                joined.len() >= 2
            })
            .collect();
        bridges.sort();
        for bridge in bridges {
            if picked.len() >= limit {
                break;
            }
            picked.push(bridge.to_string());
        }
    }
    picked
}

#[cfg(test)]
mod tests {
    use super::*;

    fn facts<'a>(defs: &'a [(&'a str, Vec<String>)]) -> Vec<TableFacts<'a>> {
        defs.iter()
            .map(|(name, columns)| TableFacts {
                name,
                comment: None,
                columns,
            })
            .collect()
    }

    fn cols(names: &[&str]) -> Vec<String> {
        names.iter().map(|s| s.to_string()).collect()
    }

    fn pagila() -> Vec<(&'static str, Vec<String>)> {
        vec![
            ("actor", cols(&["actor_id", "first_name", "last_name"])),
            (
                "address",
                cols(&["address_id", "address", "city_id", "phone"]),
            ),
            ("category", cols(&["category_id", "name"])),
            (
                "customer",
                cols(&["customer_id", "store_id", "first_name", "email"]),
            ),
            ("film", cols(&["film_id", "title", "rental_rate"])),
            ("film_actor", cols(&["actor_id", "film_id"])),
            (
                "payment",
                cols(&["payment_id", "customer_id", "rental_id", "amount"]),
            ),
            (
                "rental",
                cols(&["rental_id", "inventory_id", "customer_id"]),
            ),
            ("inventory", cols(&["inventory_id", "film_id", "store_id"])),
        ]
    }

    #[test]
    fn spanish_request_finds_english_tables() {
        let defs = pagila();
        let ranked = rank_tables(
            "Top 5 clientes por total de pagos",
            &facts(&defs),
            &HashMap::new(),
            8,
        );
        let top: HashSet<&str> = ranked.iter().take(2).map(String::as_str).collect();
        assert_eq!(top, HashSet::from(["customer", "payment"]), "{ranked:?}");
        assert!(!ranked.iter().any(|t| t == "actor"), "{ranked:?}");
    }

    #[test]
    fn english_request_finds_spanish_tables_and_plurals() {
        let defs = vec![
            ("clientes", cols(&["id", "nombre"])),
            ("pedidos", cols(&["id", "cliente_id", "fecha"])),
            ("productos", cols(&["id", "precio"])),
            ("bitacora", cols(&["id"])),
        ];
        let ranked = rank_tables(
            "orders per customer in 2024",
            &facts(&defs),
            &HashMap::new(),
            8,
        );
        assert_eq!(ranked[0], "pedidos", "{ranked:?}");
        assert!(ranked.contains(&"clientes".to_string()), "{ranked:?}");
        assert!(!ranked.contains(&"productos".to_string()), "{ranked:?}");
        assert!(!ranked.contains(&"bitacora".to_string()), "{ranked:?}");
    }

    #[test]
    fn columns_and_camel_case_parts_count() {
        let defs = vec![
            ("Customer", cols(&["CustomerId", "Email"])),
            (
                "InvoiceLine",
                cols(&["InvoiceLineId", "TrackId", "UnitPrice"]),
            ),
            ("Genre", cols(&["GenreId", "Name"])),
        ];
        let ranked = rank_tables(
            "líneas de factura por canción",
            &facts(&defs),
            &HashMap::new(),
            8,
        );
        assert_eq!(ranked[0], "InvoiceLine", "{ranked:?}");
        let ranked = rank_tables("clientes sin correo", &facts(&defs), &HashMap::new(), 8);
        assert_eq!(ranked[0], "Customer", "{ranked:?}");
    }

    #[test]
    fn join_tables_between_picked_tables_are_added() {
        let defs = pagila();
        let mut links = HashMap::new();
        links.insert(
            "film_actor".to_string(),
            vec!["actor".to_string(), "film".to_string()],
        );
        let ranked = rank_tables("películas de cada actor", &facts(&defs), &links, 8);
        for t in ["actor", "film", "film_actor"] {
            assert!(ranked.iter().any(|r| r == t), "{t} missing in {ranked:?}");
        }
    }

    #[test]
    fn respects_the_limit_and_ignores_stopwords() {
        let defs = pagila();
        assert!(rank_tables("dame todos por", &facts(&defs), &HashMap::new(), 8).is_empty());
        assert_eq!(
            rank_tables(
                "clientes pagos películas",
                &facts(&defs),
                &HashMap::new(),
                2
            )
            .len(),
            2
        );
    }
}
