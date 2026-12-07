//! Merges the AI agent badge settings a Tab Appearance edit sets into a
//! `config.json`, keeping the keys inside `tab_agent_indicator` this version
//! does not own.

use super::{AgentIndicatorFields, Fields, insert};
use crate::config::tab_agent_indicator::TabAgentIndicatorConfig;
use crate::workspace::tab_agent_indicator::{
    TabAgentIndicatorConfig as CheckedTabAgentIndicatorConfig, normalize_tab_agent_indicator,
};

/// The edit's settings with an unknown animation or mark and a malformed color
/// set back to what the settings page would store.
pub(super) fn normalized(
    edit: &TabAgentIndicatorConfig,
) -> Result<CheckedTabAgentIndicatorConfig, String> {
    let raw = serde_json::to_value(edit).map_err(|error| error.to_string())?;
    Ok(normalize_tab_agent_indicator(&raw))
}

/// The config form of settings that passed normalization.
pub(super) fn stored(
    indicator: &CheckedTabAgentIndicatorConfig,
) -> Result<TabAgentIndicatorConfig, String> {
    let raw = serde_json::to_value(indicator).map_err(|error| error.to_string())?;
    serde_json::from_value(raw).map_err(|error| error.to_string())
}

/// Merges `indicator` into `fields`' nested `tab_agent_indicator` object,
/// keeping any key inside it this version does not own.
pub(super) fn write_fields(
    fields: &mut Fields,
    indicator: &CheckedTabAgentIndicatorConfig,
) -> Result<(), String> {
    let mut saved: AgentIndicatorFields = match fields
        .get("tab_agent_indicator")
        .map(|raw| serde_json::from_str(raw.get()))
    {
        Some(Ok(saved)) => saved,
        // A value that is not an object is replaced rather than kept, since
        // the four settings below cannot be written into it.
        Some(Err(_)) | None => AgentIndicatorFields::new(),
    };
    insert(&mut saved, "working", &indicator.working)?;
    insert(&mut saved, "waiting", &indicator.waiting)?;
    insert(&mut saved, "working_color", &indicator.working_color)?;
    insert(&mut saved, "waiting_color", &indicator.waiting_color)?;
    insert(fields, "tab_agent_indicator", &saved)
}
