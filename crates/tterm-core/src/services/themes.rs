//! Typed custom-theme storage on the shared services.
//!
//! The database keeps themes as JSON text because the web view wrote them.
//! The typed service turns those rows into [`CustomTheme`] values before a
//! client sees them and writes the objects back in the same shape, so both
//! clients read and store the same data.

use serde_json::Value;

use crate::services::AppServices;
use crate::theme::types::CustomTheme;
use crate::themes::service;

impl AppServices {
    /// The saved custom themes and preset overrides, in display order.
    ///
    /// On the first call, `legacy` (the list the web view kept in
    /// localStorage) is taken over when given.
    pub async fn load_custom_themes(
        &self,
        legacy: Option<Vec<Value>>,
    ) -> Result<Vec<CustomTheme>, String> {
        service::load_custom_themes(legacy).await
    }

    /// Replaces every saved custom theme with `themes`.
    pub async fn save_custom_themes(&self, themes: Vec<CustomTheme>) -> Result<(), String> {
        service::save_custom_themes(themes).await
    }
}
