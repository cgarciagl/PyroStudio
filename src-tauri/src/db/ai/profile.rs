//! Reads a data profile and points out what is odd in it.

use super::provider::{AiCompletionRequest, AiMessage, AiProvider};
use super::security::{format_isolated_context, is_english_lang, system_instructions_for};
use crate::db::engine::DbEngine;
use crate::db::error::PyroError;

/// Longest summary accepted: a few hundred columns.
const MAX_SUMMARY_CHARS: usize = 60_000;

/// `summary` is the text the interface shows to the user before sending it: totals
/// and shares per column, never rows nor personal data.
pub async fn explain_profile(
    engine: DbEngine,
    summary: &str,
    provider: &dyn AiProvider,
    language: &str,
) -> Result<String, PyroError> {
    let summary: String = summary.chars().take(MAX_SUMMARY_CHARS).collect();
    let context = format_isolated_context("data_profile", &summary);
    let prompt = if is_english_lang(Some(language)) {
        format!(
            "The following is a statistical summary of the columns of a table or query result. It has no rows.\n\n\
             {context}\n\n\
             Explain entirely in English, for someone who knows the business but not statistics:\n\
             1. What stands out: empty or nearly empty columns, outliers, impossible dates or amounts, skewed distributions, columns with a single value\n\
             2. What may be a data entry or loading error, and how to check it with a query\n\
             3. Which columns are worth analyzing and with which chart (histogram, scatter, violin, over time)\n\
             Quote the figures of the summary and do not invent any. If something cannot be known from the summary, say so. \
             Be brief: at most 12 bullet points in clear Markdown."
        )
    } else {
        format!(
            "The following is a statistical summary of the columns of a table or query result. It has no rows.\n\n\
             {context}\n\n\
             Explain entirely in Spanish (Español), for someone who knows the business but not statistics:\n\
             1. Qué llama la atención: columnas vacías o casi vacías, valores atípicos, fechas o importes imposibles, distribuciones cargadas a un lado, columnas con un solo valor\n\
             2. Qué puede ser un error de captura o de carga, y cómo comprobarlo con una consulta\n\
             3. Qué columnas conviene analizar y con qué gráfica (histograma, dispersión, violín, en el tiempo)\n\
             Quote the figures of the summary and do not invent any. If something cannot be known from the summary, say so. \
             Be brief: at most 12 bullet points. Respond in clear, structured Markdown in Spanish."
        )
    };
    let request = AiCompletionRequest {
        system_prompt: Some(system_instructions_for(engine, Some(language))),
        messages: vec![AiMessage::user(prompt)],
        tools: vec![],
        temperature: Some(0.2),
        max_tokens: Some(2048),
    };
    Ok(without_fence(&provider.complete(&request).await?.content))
}

/// Small models wrap the whole answer in a code block, which would show it as code.
fn without_fence(answer: &str) -> String {
    let text = answer.trim();
    let inner = ["```markdown\n", "```md\n", "```\n"]
        .iter()
        .find_map(|start| text.strip_prefix(start))
        .and_then(|rest| rest.strip_suffix("```"));
    // An answer that starts and ends with blocks of its own is left as it is.
    match inner {
        Some(inner) if inner.matches("```").count() % 2 == 0 => inner.trim().to_string(),
        _ => text.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::without_fence;

    #[test]
    fn unwraps_an_answer_sent_as_a_code_block() {
        assert_eq!(without_fence("```markdown\n# A\n- b\n```\n"), "# A\n- b");
        assert_eq!(
            without_fence("```markdown\nA\n```sql\nSELECT 1\n```\nB\n```"),
            "A\n```sql\nSELECT 1\n```\nB"
        );
        assert_eq!(
            without_fence("A\n```sql\nSELECT 1\n```"),
            "A\n```sql\nSELECT 1\n```"
        );
    }
}
