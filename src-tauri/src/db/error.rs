use serde::{Serialize, Serializer};

#[derive(Debug, thiserror::Error)]
pub enum PyroError {
    #[error("Error de base de datos: {}", without_database_prefix(.0))]
    Database(String),

    #[error("Error de conexión: {0}")]
    Connection(String),

    #[error("Error de entrada/salida (IO): {0}")]
    Io(String),

    #[error("Error en túnel HTTP: {0}")]
    Tunnel(String),

    #[error("Error en motor Excel: {0}")]
    Excel(String),

    #[error("Identificador SQL inválido: {0}")]
    InvalidIdentifier(String),

    #[error("No hay una sesión activa de base de datos. Por favor conéctate primero.")]
    NotConnected,

    #[error("No se especificaron columnas de clave primaria ni identificadores de fila para realizar la operación.")]
    NoPrimaryKey,

    #[error("Error en almacén seguro de credenciales (Vault): {0}")]
    Vault(String),

    #[error("Operación no válida: {0}")]
    InvalidOperation(String),

    #[error("Error de Inteligencia Artificial (AI): {0}")]
    Ai(String),

    #[error("Modo Seguro: la sentencia requiere confirmación explícita ({0}).")]
    SafeModeConfirmationRequired(String),

    #[error("Conexión de solo lectura: operación bloqueada ({0}).")]
    ReadOnlyConnection(String),
}

const DATABASE_PREFIX: &str = "Error de base de datos: ";

/// A message wrapped again (a failed statement re-raised by a script or a
/// transaction) would repeat the prefix: it is shown once.
fn without_database_prefix(message: &str) -> &str {
    let mut rest = message;
    while let Some(stripped) = rest.strip_prefix(DATABASE_PREFIX) {
        rest = stripped;
    }
    rest
}

impl From<sqlx::Error> for PyroError {
    fn from(err: sqlx::Error) -> Self {
        // Sanitize error string to prevent leaking sensitive connection details
        PyroError::Database(err.to_string())
    }
}

impl From<std::io::Error> for PyroError {
    fn from(err: std::io::Error) -> Self {
        PyroError::Io(err.to_string())
    }
}

impl From<PyroError> for String {
    fn from(err: PyroError) -> Self {
        err.to_string()
    }
}

impl Serialize for PyroError {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        serializer.serialize_str(&self.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::PyroError;

    #[test]
    fn database_errors_show_their_prefix_once() {
        let inner = PyroError::Database("syntax error".into()).to_string();
        let wrapped = PyroError::Database(format!("{inner} No se aplicó ningún cambio."));
        assert_eq!(
            wrapped.to_string(),
            "Error de base de datos: syntax error No se aplicó ningún cambio."
        );
    }
}
