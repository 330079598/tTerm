//! Stable element ids for the AI access (MCP) settings page and its tests.

pub(crate) const PAGE_ID: &str = "settings-mcp-page";
pub(crate) const MASTER_SECTION_ID: &str = "settings-mcp-master";
pub(crate) const MASTER_ROW_ID: &str = "settings-mcp-master-row";
pub(crate) const MASTER_SWITCH_ID: &str = "settings-mcp-master-switch";
pub(crate) const RISK_DIALOG_ID: &str = "settings-mcp-risk-dialog";
pub(crate) const RISK_TRAP_ID: &str = "settings-mcp-risk-trap";
pub(crate) const RISK_CANCEL_ID: &str = "settings-mcp-risk-cancel";
pub(crate) const RISK_CONFIRM_ID: &str = "settings-mcp-risk-confirm";

pub(crate) const STATUS_SECTION_ID: &str = "settings-mcp-status";
pub(crate) const STATUS_BADGE_ID: &str = "settings-mcp-status-badge";
pub(crate) const STATUS_ERROR_ID: &str = "settings-mcp-status-error";
pub(crate) const CLIENTS_TITLE_ID: &str = "settings-mcp-clients-title";
pub(crate) const NO_CLIENTS_ID: &str = "settings-mcp-no-clients";
pub(crate) const CLIENT_ROW_PREFIX: &str = "settings-mcp-client-";
pub(crate) const CLIENT_DISCONNECT_PREFIX: &str = "settings-mcp-client-disconnect-";

pub(crate) const SETUP_SECTION_ID: &str = "settings-mcp-setup";
pub(crate) const SETUP_ERROR_ID: &str = "settings-mcp-setup-error";
pub(crate) const SETUP_ROW_PREFIX: &str = "settings-mcp-setup-client-";
pub(crate) const SETUP_ADD_PREFIX: &str = "settings-mcp-setup-add-";
pub(crate) const SETUP_REMOVE_PREFIX: &str = "settings-mcp-setup-remove-";
pub(crate) const SETUP_REPAIR_PREFIX: &str = "settings-mcp-setup-repair-";
pub(crate) const SETUP_STALE_PREFIX: &str = "settings-mcp-setup-stale-";

pub(crate) const COPY_SECTION_ID: &str = "settings-mcp-copy";
pub(crate) const COPY_BUTTON_ID: &str = "settings-mcp-copy-button";
pub(crate) const COPY_ERROR_ID: &str = "settings-mcp-copy-error";
pub(crate) const COPY_COPIED_ID: &str = "settings-mcp-copy-copied";

pub(crate) const POLICY_SECTION_ID: &str = "settings-mcp-policy";
pub(crate) const DEFAULT_ACCESS_ROW_ID: &str = "settings-mcp-default-access";
pub(crate) const DEFAULT_ACCESS_PREFIX: &str = "settings-mcp-default-access-";
pub(crate) const ACCESS_CEILING_ROW_ID: &str = "settings-mcp-access-ceiling";
pub(crate) const ACCESS_CEILING_PREFIX: &str = "settings-mcp-access-ceiling-";
pub(crate) const CAPABILITY_EXEC_ROW_ID: &str = "settings-mcp-capability-exec-row";
pub(crate) const CAPABILITY_EXEC_SWITCH_ID: &str = "settings-mcp-capability-exec";
pub(crate) const CAPABILITY_SFTP_ROW_ID: &str = "settings-mcp-capability-sftp-row";
pub(crate) const CAPABILITY_SESSIONS_ROW_ID: &str = "settings-mcp-capability-sessions-row";
pub(crate) const CAPABILITY_TUNNELS_ROW_ID: &str = "settings-mcp-capability-tunnels-row";
pub(crate) const CAPABILITY_UI_HANDOFF_ROW_ID: &str = "settings-mcp-capability-ui-handoff-row";
pub(crate) const CAPABILITY_SUDO_ROW_ID: &str = "settings-mcp-capability-sudo-row";
pub(crate) const CAPABILITY_SUDO_SWITCH_ID: &str = "settings-mcp-capability-sudo";
pub(crate) const CAPABILITY_SFTP_SWITCH_ID: &str = "settings-mcp-capability-sftp";
pub(crate) const CAPABILITY_SESSIONS_SWITCH_ID: &str = "settings-mcp-capability-sessions";
pub(crate) const CAPABILITY_TUNNELS_SWITCH_ID: &str = "settings-mcp-capability-tunnels";
pub(crate) const CAPABILITY_UI_HANDOFF_SWITCH_ID: &str = "settings-mcp-capability-ui-handoff";
pub(crate) const LOCAL_SESSIONS_ROW_ID: &str = "settings-mcp-local-sessions-row";
pub(crate) const LOCAL_SESSIONS_SWITCH_ID: &str = "settings-mcp-local-sessions";
pub(crate) const ALLOW_LAUNCH_ROW_ID: &str = "settings-mcp-allow-launch-row";
pub(crate) const ALLOW_LAUNCH_SWITCH_ID: &str = "settings-mcp-allow-launch";
pub(crate) const EXPOSE_ADDRESSES_ROW_ID: &str = "settings-mcp-expose-addresses-row";
pub(crate) const EXPOSE_ADDRESSES_SWITCH_ID: &str = "settings-mcp-expose-addresses";
pub(crate) const APPROVAL_TIMEOUT_ROW_ID: &str = "settings-mcp-approval-timeout-row";
pub(crate) const APPROVAL_TIMEOUT_INPUT_ID: &str = "settings-mcp-approval-timeout";

pub(crate) const LOCAL_PATHS_SECTION_ID: &str = "settings-mcp-local-paths";
pub(crate) const LOCAL_PATHS_ADD_ID: &str = "settings-mcp-local-paths-add";
pub(crate) const LOCAL_PATHS_EMPTY_ID: &str = "settings-mcp-local-paths-empty";
pub(crate) const LOCAL_PATH_ROW_PREFIX: &str = "settings-mcp-local-path-row-";
pub(crate) const LOCAL_PATH_REMOVE_PREFIX: &str = "settings-mcp-local-path-remove-";

/// The selector of the allowed local directory row at `index`.
pub(crate) fn local_path_row_id(index: usize) -> String {
    format!("{LOCAL_PATH_ROW_PREFIX}{index}")
}

/// The selector of the remove button for the allowed local directory at `index`.
pub(crate) fn local_path_remove_id(index: usize) -> String {
    format!("{LOCAL_PATH_REMOVE_PREFIX}{index}")
}

pub(crate) const GRANTS_SECTION_ID: &str = "settings-mcp-grants";
pub(crate) const GROUPS_LIST_ID: &str = "settings-mcp-groups";
pub(crate) const HOSTS_LIST_ID: &str = "settings-mcp-hosts";
pub(crate) const GROUP_ROW_PREFIX: &str = "settings-mcp-group-";
pub(crate) const HOST_ROW_PREFIX: &str = "settings-mcp-host-";
pub(crate) const GROUP_LEVEL_PREFIX: &str = "settings-mcp-group-level-";
pub(crate) const HOST_LEVEL_PREFIX: &str = "settings-mcp-host-level-";
pub(crate) const GROUP_CLEAR_PREFIX: &str = "settings-mcp-group-clear-";
pub(crate) const HOST_CLEAR_PREFIX: &str = "settings-mcp-host-clear-";
pub(crate) const GROUP_PROTECTED_PREFIX: &str = "settings-mcp-group-protected-";
pub(crate) const HOST_PROTECTED_PREFIX: &str = "settings-mcp-host-protected-";
pub(crate) const HOST_SUDO_PREFIX: &str = "settings-mcp-host-sudo-";
pub(crate) const SUDO_RISK_DIALOG_ID: &str = "settings-mcp-sudo-risk-dialog";
pub(crate) const SUDO_RISK_CANCEL_ID: &str = "settings-mcp-sudo-risk-cancel";
pub(crate) const SUDO_RISK_CONFIRM_ID: &str = "settings-mcp-sudo-risk-confirm";

pub(crate) const LOAD_ERROR_ID: &str = "settings-mcp-load-error";
pub(crate) const SAVE_ERROR_ID: &str = "settings-mcp-save-error";
pub(crate) const GRANTS_ERROR_ID: &str = "settings-mcp-grants-error";
pub(crate) const LOADING_ID: &str = "settings-mcp-loading";

pub(crate) const AUDIT_SECTION_ID: &str = "settings-mcp-audit";
pub(crate) const AUDIT_RETENTION_ROW_ID: &str = "settings-mcp-audit-retention-row";
pub(crate) const AUDIT_RETENTION_INPUT_ID: &str = "settings-mcp-audit-retention";
pub(crate) const AUDIT_HOST_FILTER_ID: &str = "settings-mcp-audit-host-filter";
pub(crate) const AUDIT_CLIENT_FILTER_ID: &str = "settings-mcp-audit-client-filter";
pub(crate) const AUDIT_RESULT_FILTER_PREFIX: &str = "settings-mcp-audit-result-filter-";
pub(crate) const AUDIT_FILTER_REMOTE_ID: &str = "settings-mcp-audit-filter-remote";
pub(crate) const AUDIT_APPLY_ID: &str = "settings-mcp-audit-apply";
pub(crate) const AUDIT_CLEAR_ID: &str = "settings-mcp-audit-clear";
pub(crate) const AUDIT_CLEAR_DIALOG_ID: &str = "settings-mcp-audit-clear-dialog";
pub(crate) const AUDIT_CLEAR_TRAP_ID: &str = "settings-mcp-audit-clear-trap";
pub(crate) const AUDIT_CLEAR_CANCEL_ID: &str = "settings-mcp-audit-clear-cancel";
pub(crate) const AUDIT_CLEAR_CONFIRM_ID: &str = "settings-mcp-audit-clear-confirm";
pub(crate) const AUDIT_EXPORT_ID: &str = "settings-mcp-audit-export";
pub(crate) const AUDIT_EMPTY_ID: &str = "settings-mcp-audit-empty";
pub(crate) const AUDIT_ROW_PREFIX: &str = "settings-mcp-audit-row-";
pub(crate) const AUDIT_LOAD_MORE_ID: &str = "settings-mcp-audit-load-more";
pub(crate) const AUDIT_REMOTE_BADGE_PREFIX: &str = "settings-mcp-audit-remote-badge-";
pub(crate) const AUDIT_TOTAL_ID: &str = "settings-mcp-audit-total";
pub(crate) const AUDIT_LOAD_ERROR_ID: &str = "settings-mcp-audit-load-error";
pub(crate) const AUDIT_CLEAR_ERROR_ID: &str = "settings-mcp-audit-clear-error";
pub(crate) const AUDIT_EXPORT_ERROR_ID: &str = "settings-mcp-audit-export-error";

pub(crate) const REMOTE_SECTION_ID: &str = "settings-mcp-remote";
pub(crate) const REMOTE_ENABLE_ID: &str = "settings-mcp-remote-enable";
pub(crate) const REMOTE_STATUS_ID: &str = "settings-mcp-remote-status";
pub(crate) const REMOTE_PORT_INPUT_ID: &str = "settings-mcp-remote-port";
pub(crate) const REMOTE_PORT_APPLY_ID: &str = "settings-mcp-remote-port-apply";
pub(crate) const REMOTE_TOKEN_COPY_ID: &str = "settings-mcp-remote-token-copy";
pub(crate) const REMOTE_TOKEN_ROTATE_ID: &str = "settings-mcp-remote-token-rotate";
pub(crate) const REMOTE_SSH_COPY_ID: &str = "settings-mcp-remote-ssh-copy";
pub(crate) const REMOTE_RISK_DIALOG_ID: &str = "settings-mcp-remote-risk-dialog";
pub(crate) const REMOTE_RISK_CONFIRM_ID: &str = "settings-mcp-remote-risk-confirm";
pub(crate) const REMOTE_RISK_CANCEL_ID: &str = "settings-mcp-remote-risk-cancel";
pub(crate) const REMOTE_CLIENT_BADGE_PREFIX: &str = "settings-mcp-remote-client-badge-";
pub(crate) const REMOTE_MODE_SSH_ID: &str = "settings-mcp-remote-mode-ssh";
pub(crate) const REMOTE_MODE_LAN_ID: &str = "settings-mcp-remote-mode-lan";
pub(crate) const REMOTE_BIND_INPUT_ID: &str = "settings-mcp-remote-bind";
pub(crate) const REMOTE_CIDRS_INPUT_ID: &str = "settings-mcp-remote-cidrs";
pub(crate) const REMOTE_LAN_APPLY_ID: &str = "settings-mcp-remote-lan-apply";
pub(crate) const REMOTE_CERT_FINGERPRINT_ID: &str = "settings-mcp-remote-cert-fingerprint";
pub(crate) const REMOTE_CERT_GENERATE_ID: &str = "settings-mcp-remote-cert-generate";
pub(crate) const REMOTE_CERT_EXPORT_CA_ID: &str = "settings-mcp-remote-cert-export-ca";
pub(crate) const REMOTE_CERT_IMPORT_ID: &str = "settings-mcp-remote-cert-import";
