//! Trait `PostProcessor` : `Passthrough` et le combinateur séquentiel `Chain`.
//! Crate volontairement vide de logique métier : c'est le point d'insertion des
//! traitements à venir (nettoyage LLM, reformulation, dictionnaire de
//! corrections...). Le nettoyage LLM devra tourner sur [`Stage::Final`]
//! uniquement (trop lent par segment).

use async_trait::async_trait;

/// Étape du pipeline à laquelle le texte est soumis au post-traitement.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stage {
    /// Un segment individuel vient d'être transcrit ; le texte final n'est
    /// pas encore connu (affichage progressif).
    Segment,
    /// La session est terminée, tous les segments sont concaténés.
    Final,
}

/// Contexte transmis à chaque étape, extensible (application active à terme).
#[derive(Debug, Clone)]
pub struct Context {
    pub language: String,
}

/// `PostProcessor` — asynchrone. Prend le texte, l'étape et le contexte,
/// rend le texte transformé.
#[async_trait]
pub trait PostProcessor: Send + Sync {
    async fn process(&self, text: String, stage: Stage, context: &Context) -> String;
}

/// Ne modifie jamais le texte : implémentation par défaut.
pub struct Passthrough;

#[async_trait]
impl PostProcessor for Passthrough {
    async fn process(&self, text: String, _stage: Stage, _context: &Context) -> String {
        text
    }
}

/// Combinateur séquentiel : chaque étape reçoit la sortie de la précédente.
pub struct Chain {
    steps: Vec<Box<dyn PostProcessor>>,
}

impl Chain {
    pub fn new(steps: Vec<Box<dyn PostProcessor>>) -> Self {
        Self { steps }
    }
}

#[async_trait]
impl PostProcessor for Chain {
    async fn process(&self, text: String, stage: Stage, context: &Context) -> String {
        let mut text = text;
        for step in &self.steps {
            text = step.process(text, stage, context).await;
        }
        text
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn context() -> Context {
        Context {
            language: "fr".to_string(),
        }
    }

    #[tokio::test]
    async fn passthrough_returns_the_text_unchanged() {
        let result = Passthrough
            .process("bonjour".to_string(), Stage::Segment, &context())
            .await;
        assert_eq!(result, "bonjour");
    }

    struct Shout;

    #[async_trait]
    impl PostProcessor for Shout {
        async fn process(&self, text: String, _stage: Stage, _context: &Context) -> String {
            text.to_uppercase()
        }
    }

    struct Exclaim;

    #[async_trait]
    impl PostProcessor for Exclaim {
        async fn process(&self, text: String, _stage: Stage, _context: &Context) -> String {
            format!("{text}!")
        }
    }

    #[tokio::test]
    async fn chain_applies_each_step_in_order() {
        let chain = Chain::new(vec![Box::new(Shout), Box::new(Exclaim)]);
        let result = chain
            .process("bonjour".to_string(), Stage::Final, &context())
            .await;
        assert_eq!(result, "BONJOUR!");
    }

    #[tokio::test]
    async fn empty_chain_is_a_passthrough() {
        let chain = Chain::new(vec![]);
        let result = chain
            .process("bonjour".to_string(), Stage::Final, &context())
            .await;
        assert_eq!(result, "bonjour");
    }
}
