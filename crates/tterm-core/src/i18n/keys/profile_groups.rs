//! Catalogue keys for the profile groups settings page and the profiles it
//! organizes.
//!
//! These keys sit in their own module because the registry in [`super`] is at
//! its size limit; the catalogue test checks both lists.

use super::super::translate::TranslationKey;

translation_keys! {
    SIDEBAR => "settings.profileGroups",
    TITLE => "profileGroups.title",
    PAGE_DESCRIPTION => "profileGroups.pageDescription",
    NAME_PLACEHOLDER => "profileGroups.namePlaceholder",
    ADD_BUTTON => "profileGroups.addButton",
    SEARCH => "profileGroups.search",
    SELECT_MATCHES => "profileGroups.selectMatches",
    PROFILE_COUNT => "profileGroups.profileCount",
    ADD_SUBGROUP => "profileGroups.addSubgroup",
    SUBGROUP_PLACEHOLDER => "profileGroups.subgroupPlaceholder",
    RENAME => "profileGroups.rename",
    DELETE => "profileGroups.delete",
    DELETE_CONFIRM => "profileGroups.deleteConfirm",
    DELETE_CONFIRM_NESTED => "profileGroups.deleteConfirmNested",
    DRAG_GROUP => "profileGroups.dragGroup",
    DROP_TO_TOP => "profileGroups.dropToTop",
    DROP_EMPTY => "profileGroups.dropEmpty",
    DRAG_COUNT => "profileGroups.dragCount",
    NAME_HAS_SEPARATOR => "profileGroups.nameHasSeparator",
    DUPLICATE => "profileGroups.duplicate",
    MOVE_FAILED => "profileGroups.moveFailed",
    SAVE_FAILED => "profileGroups.saveFailed",
    LOAD_FAILED => "errors.profileGroupsLoadFailed",
    SELECT_CONNECTION => "profiles.selectConnection",
    SELECTED_COUNT => "profiles.selectedCount",
    CLEAR_SELECTION => "profiles.clearSelection",
    DELETE_SELECTED => "profiles.deleteSelected",
    DELETE_SELECTED_CONFIRM => "profiles.deleteSelectedConfirm",
    DELETE_SELECTED_FAILED => "profiles.deleteSelectedFailed",
    CONNECT => "profiles.connect",
    DELETE_PROFILE => "profiles.delete",
    DELETE_PROFILE_CONFIRM => "profiles.deleteConfirm",
    LOCAL_BADGE => "profiles.localBadge",
    SERIAL_BADGE => "profiles.serialBadge",
    LOCAL_TERMINAL => "profiles.localTerminal",
    CONNECTION_DETAILS_UNAVAILABLE => "profiles.connectionDetailsUnavailable",
    TUNNEL_PROFILE_IN_USE => "tunnels.profileInUse",
}
