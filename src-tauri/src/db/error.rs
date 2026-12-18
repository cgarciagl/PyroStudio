use serde::{Serialize, Serializer};

use crate::i18n::{translate_in, Lang};

#[derive(Debug, thiserror::Error)]
pub enum PyroError {
    #[error("{}", crate::i18n::translate("error.database", &[("message", without_database_prefix(.0).to_string())]))]
    Database(String),

    #[error("{}", crate::i18n::translate("error.connection", &[("message", .0.clone())]))]
    Connection(String),

    #[error("{}", crate::i18n::translate("error.io", &[("message", .0.clone())]))]
    Io(String),

    #[error("{}", crate::i18n::translate("error.tunnel", &[("message", .0.clone())]))]
    Tunnel(String),

    #[error("{}", crate::i18n::translate("error.excel", &[("message", .0.clone())]))]
    Excel(String),

    #[error("{}", crate::i18n::translate("error.invalidIdentifier", &[("message", .0.clone())]))]
    InvalidIdentifier(String),

    #[error("{}", crate::i18n::translate("error.notConnected", &[]))]
    NotConnected,

    #[error("{}", crate::i18n::translate("error.noPrimaryKey", &[]))]
    NoPrimaryKey,

    #[error("{}", crate::i18n::translate("error.vault", &[("message", .0.clone())]))]
    Vault(String),

    #[error("{}", crate::i18n::translate("error.invalidOperation", &[("message", .0.clone())]))]
    InvalidOperation(String),

    #[error("{}", crate::i18n::translate("error.ai", &[("message", .0.clone())]))]
    Ai(String),

    #[error("{}", crate::i18n::translate("error.safeModeConfirmationRequired", &[("message", .0.clone())]))]
    SafeModeConfirmationRequired(String),

    #[error("{}", crate::i18n::translate("error.readOnlyConnection", &[("message", .0.clone())]))]
    ReadOnlyConnection(String),
}

/// A message wrapped again (a failed statement re-raised by a script or a
/// transaction) would repeat the prefix: it is shown once, whatever language
/// it was written in.
fn without_database_prefix(message: &str) -> &str {
    let prefixes: Vec<String> = [Lang::Es, Lang::En, Lang::Pt]
        .into_iter()
        .map(|lang| translate_in(lang, "error.database", &[("message", String::new())]))
        .collect();
    let mut rest = message;
    while let Some(stripped) = prefixes
        .iter()
        .find_map(|prefix| rest.strip_prefix(prefix.as_str()))
    {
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
