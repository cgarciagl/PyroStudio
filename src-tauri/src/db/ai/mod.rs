pub mod agent;
pub mod anthropic;
pub mod context;
pub mod copilot;
pub mod gemini;
pub mod intelligence;
pub mod mock;
pub mod ollama;
pub mod openai;
pub mod provider;
pub mod reports;
pub mod security;
pub mod table_relevance;

pub use agent::*;
pub use context::*;
pub use copilot::*;
pub use intelligence::*;
pub use provider::*;
pub use reports::*;

use crate::db::credentials::get_credential;
use crate::db::error::PyroError;

/// Returns true if the endpoint's host is loopback or a private local network address.
///
/// The URL is parsed and only its host is checked (#34): substring matching let
/// remote URLs such as `https://api.example.com/v10.0/` or
/// `https://localhost.example.com/` through Privacy Mode.
pub fn is_local_endpoint(endpoint: &str) -> bool {
    use std::net::IpAddr;
    let Ok(url) = reqwest::Url::parse(endpoint.trim()) else {
        return false;
    };
    let Some(host) = url.host_str() else {
        return false;
    };
    let host = host.trim_start_matches('[').trim_end_matches(']');
    match host.parse::<IpAddr>() {
        Ok(ip) => is_local_ip(ip),
        Err(_) => host.eq_ignore_ascii_case("localhost"),
    }
}

fn is_local_ip(ip: std::net::IpAddr) -> bool {
    match ip {
        std::net::IpAddr::V4(v4) => v4.is_loopback() || v4.is_private(),
        std::net::IpAddr::V6(v6) => {
            if let Some(v4) = v6.to_ipv4_mapped() {
                return v4.is_loopback() || v4.is_private();
            }
            // ::1 or unique local addresses (fc00::/7).
            v6.is_loopback() || (v6.segments()[0] & 0xfe00) == 0xfc00
        }
    }
}

#[cfg(test)]
mod local_endpoint_tests {
    use super::is_local_endpoint;

    #[test]
    fn only_local_hosts_pass_privacy_mode() {
        for local in [
            "http://localhost:11434/v1",
            "http://127.0.0.1:8080",
            "http://[::1]:8080/v1",
            "http://192.168.1.20/v1",
            "http://10.0.0.5:1234",
            "http://172.20.0.2/v1",
            "http://[fd00::1]/v1",
        ] {
            assert!(is_local_endpoint(local), "{local}");
        }
        for remote in [
            "https://api.provider.com/v10.0/chat",
            "https://localhost.example.com/v1",
            "https://evil.com/?h=127.0.0.1",
            "https://172.32.0.1/v1",
            "https://8.8.8.8/v1",
            "not a url",
            "",
        ] {
            assert!(!is_local_endpoint(remote), "{remote}");
        }
    }
}

/// Factory function to instantiate an AI Provider based on configuration and secure vault credentials.
pub fn create_ai_provider(config: &AiConfig) -> Result<Box<dyn AiProvider>, PyroError> {
    let provider = create_base_ai_provider(config)?;
    Ok(security::localize_provider(
        provider,
        config.language_code(),
    ))
}

fn create_base_ai_provider(config: &AiConfig) -> Result<Box<dyn AiProvider>, PyroError> {
    if !config.enabled {
        return Err(PyroError::InvalidOperation(
            "La integración de IA está deshabilitada en la configuración de PyroStudio.".into(),
        ));
    }

    // Strict Privacy Mode verification
    if config.privacy_mode {
        match config.provider {
            AiProviderType::Gemini
            | AiProviderType::OpenAi
            | AiProviderType::OpenRouter
            | AiProviderType::Anthropic => {
                return Err(PyroError::InvalidOperation(
                    "Modo Privado (Privacy Mode) ACTIVO: Las solicitudes a proveedores de IA externos en la nube están estrictamente bloqueadas. Para usar IA en Modo Privado, configura un modelo local (Ollama) o desactiva el Modo Privado en Ajustes de IA.".into(),
                ));
            }
            AiProviderType::Custom => {
                let endpoint = config.custom_endpoint.as_deref().unwrap_or("");
                if !is_local_endpoint(endpoint) {
                    return Err(PyroError::InvalidOperation(
                        "Modo Privado ACTIVO: La URL personalizada del proveedor apunta a una dirección remota o externa. En Modo Privado solo se permiten endpoints locales (localhost, 127.0.0.1 o LAN privada).".into(),
                    ));
                }
            }
            _ => {}
        }
    }

    match config.provider {
        AiProviderType::Gemini => {
            let cred_id = config.credential_id.as_deref().ok_or_else(|| {
                PyroError::InvalidOperation(
                    "Se requiere configurar la API Key para Gemini en los Ajustes de IA.".into(),
                )
            })?;
            let api_key = get_credential(cred_id).map_err(|_| {
                PyroError::InvalidOperation(format!(
                    "No se encontró la clave de API para Gemini en el almacén seguro (ID: '{cred_id}')."
                ))
            })?;
            Ok(Box::new(gemini::GeminiProvider::new(
                api_key,
                Some(config.model.clone()),
                config.custom_endpoint.clone(),
            )))
        }

        AiProviderType::OpenAi => {
            let cred_id = config.credential_id.as_deref().ok_or_else(|| {
                PyroError::InvalidOperation(
                    "Se requiere configurar la API Key para OpenAI en los Ajustes de IA.".into(),
                )
            })?;
            let api_key = get_credential(cred_id).map_err(|_| {
                PyroError::InvalidOperation(format!(
                    "No se encontró la clave de API para OpenAI en el almacén seguro (ID: '{cred_id}')."
                ))
            })?;
            Ok(Box::new(openai::OpenAiProvider::new(
                api_key,
                Some(config.model.clone()),
                config.custom_endpoint.clone(),
            )))
        }

        AiProviderType::OpenRouter => {
            let cred_id = config.credential_id.as_deref().ok_or_else(|| {
                PyroError::InvalidOperation(
                    "Se requiere configurar la API Key para OpenRouter en los Ajustes de IA."
                        .into(),
                )
            })?;
            let api_key = get_credential(cred_id).map_err(|_| {
                PyroError::InvalidOperation(format!(
                    "No se encontró la clave de API para OpenRouter en el almacén seguro (ID: '{cred_id}')."
                ))
            })?;
            let endpoint = config
                .custom_endpoint
                .clone()
                .unwrap_or_else(|| "https://openrouter.ai/api/v1/chat/completions".to_string());
            Ok(Box::new(openai::OpenAiProvider::new(
                api_key,
                Some(config.model.clone()),
                Some(endpoint),
            )))
        }

        AiProviderType::Anthropic => {
            let cred_id = config.credential_id.as_deref().ok_or_else(|| {
                PyroError::InvalidOperation(
                    "Se requiere configurar la API Key para Anthropic en los Ajustes de IA.".into(),
                )
            })?;
            let api_key = get_credential(cred_id).map_err(|_| {
                PyroError::InvalidOperation(format!(
                    "No se encontró la clave de API para Anthropic en el almacén seguro (ID: '{cred_id}')."
                ))
            })?;
            Ok(Box::new(anthropic::AnthropicProvider::new(
                api_key,
                Some(config.model.clone()),
            )))
        }

        AiProviderType::Ollama => Ok(Box::new(ollama::OllamaProvider::new(
            Some(config.model.clone()),
            config.custom_endpoint.clone(),
        ))),

        AiProviderType::Custom => {
            let api_key = if let Some(cred_id) = config.credential_id.as_deref() {
                get_credential(cred_id).unwrap_or_else(|_| "not-needed".to_string())
            } else {
                "not-needed".to_string()
            };
            let endpoint = config
                .custom_endpoint
                .clone()
                .unwrap_or_else(|| "http://localhost:1234/v1/chat/completions".to_string());
            Ok(Box::new(openai::OpenAiProvider::new(
                api_key,
                Some(config.model.clone()),
                Some(endpoint),
            )))
        }

        AiProviderType::Mock => Ok(Box::new(mock::MockAiProvider::new())),

        AiProviderType::None => Err(PyroError::InvalidOperation(
            "Ningún proveedor de IA seleccionado.".into(),
        )),
    }
}
