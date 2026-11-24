//! The integrations compiled in, each registered once at start.

use std::collections::BTreeMap;
use std::sync::Arc;

use crate::Integration;

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum RegistryError {
    #[error("two integrations are called {0:?}")]
    Duplicate(&'static str),
}

/// Every integration the server has, by id.
#[derive(Default, Clone)]
pub struct Registry {
    integrations: BTreeMap<&'static str, Arc<dyn Integration>>,
}

impl Registry {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn register(&mut self, integration: Arc<dyn Integration>) -> Result<(), RegistryError> {
        let id = integration.id();
        if self.integrations.contains_key(id) {
            return Err(RegistryError::Duplicate(id));
        }
        self.integrations.insert(id, integration);
        Ok(())
    }

    pub fn get(&self, id: &str) -> Option<&Arc<dyn Integration>> {
        self.integrations.get(id)
    }

    pub fn all(&self) -> impl Iterator<Item = &Arc<dyn Integration>> {
        self.integrations.values()
    }
}
