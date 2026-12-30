//! The light notice shown when a host joins a group with inherited MCP access.

use std::path::Path;

use tterm_core::i18n::keys;
use tterm_core::i18n::translate::{ArgumentValue, TranslationRequest};
use tterm_core::mcp::McpAccessLevel;
use tterm_core::mcp::grants::inherited_group_mcp_level_in;
use tterm_core::profiles::types::ProfileGroup;

use super::view::level_key;
use crate::locale::Locale;

/// Reads the non-hidden MCP level `group_id` grants its hosts and its name.
///
/// Returns `None` when MCP is off, no MCP policy file exists or the resulting
/// effective level is `Hidden`.
pub(crate) fn inherited_group_notice_in(
    config_dir: &Path,
    group_id: &str,
    groups: &[ProfileGroup],
) -> Option<(String, McpAccessLevel)> {
    let level = inherited_group_mcp_level_in(config_dir, group_id, groups)
        .ok()
        .flatten()?;
    let name = groups
        .iter()
        .find(|group| group.id == group_id)
        .map(|group| group.name.clone())
        .unwrap_or_else(|| group_id.to_string());
    Some((name, level))
}

/// Translates the group move notice with the localized level and group name.
pub(crate) fn format_inherited_group_notice(
    locale: &Locale,
    group_name: &str,
    level: McpAccessLevel,
) -> String {
    let key = level_key(level);
    let level_label = locale.text(key).unwrap_or_else(|error| {
        eprintln!("tterm-gpui: failed to translate an MCP access level: {error}");
        key.as_str().to_string()
    });
    let arguments = [
        ("level", ArgumentValue::Text(&level_label)),
        ("group", ArgumentValue::Text(group_name)),
    ];
    locale
        .translate(
            TranslationRequest::new(keys::mcp::GROUP_MOVE_INHERITED_NOTICE).arguments(&arguments),
        )
        .unwrap_or_else(|error| {
            eprintln!("tterm-gpui: failed to translate the MCP group move notice: {error}");
            keys::mcp::GROUP_MOVE_INHERITED_NOTICE.as_str().to_string()
        })
}
