//! Catalogue keys for the command library panel: the list, the saved command
//! form, the tag manager and the variables a command asks for.
//!
//! These keys sit in their own module because the registry in [`super`] is at
//! its size limit; the catalogue test checks both lists.

use super::super::translate::TranslationKey;
use crate::command_library::variables::VariableValueError;

translation_keys! {
    // The panel itself.
    TITLE => "commandLibrary.title",
    DESCRIPTION => "commandLibrary.description",
    NEW_COMMAND => "commandLibrary.newCommand",
    NEW_TITLE => "commandLibrary.newTitle",
    EDIT_TITLE => "commandLibrary.editTitle",
    EDIT => "commandLibrary.edit",
    DELETE_TITLE => "commandLibrary.deleteTitle",
    DELETE_DESCRIPTION => "commandLibrary.deleteDescription",
    DELETE_ACTION => "commandLibrary.deleteAction",
    SEARCH_PLACEHOLDER => "commandLibrary.searchPlaceholder",
    FILTER_LABEL => "commandLibrary.filterLabel",
    // The filter row above the list. The recent and favorite filters count
    // their entries, so their labels stay plain words.
    FILTER_ALL => "commandLibrary.filters.all",
    FILTER_FAVORITES => "commandLibrary.filters.favorites",
    FILTER_RECENT => "commandLibrary.filters.recent",
    // The states the list can be in.
    LOADING => "commandLibrary.loading",
    LOAD_FAILED => "commandLibrary.loadFailed",
    RETRY => "commandLibrary.retry",
    EMPTY => "commandLibrary.empty",
    EMPTY_HINT => "commandLibrary.emptyHint",
    NO_RESULTS => "commandLibrary.noResults",
    NO_RESULTS_HINT => "commandLibrary.noResultsHint",
    RECENT_EMPTY => "commandLibrary.recentEmpty",
    RECENT_EMPTY_HINT => "commandLibrary.recentEmptyHint",
    RECENT_LIST_LABEL => "commandLibrary.recentListLabel",
    RECENT_COMMAND => "commandLibrary.recentCommand",
    // A plural key: the run count.
    RECENT_USE_COUNT => "commandLibrary.recentUseCount",
    LAST_USED_LABEL => "commandLibrary.lastUsedLabel",
    LIST_LABEL => "commandLibrary.listLabel",
    FAVORITE => "commandLibrary.favorite",
    UNFAVORITE => "commandLibrary.unfavorite",
    // The detail pane.
    COMMAND_PREVIEW => "commandLibrary.commandPreview",
    TAGS_LABEL => "commandLibrary.tagsLabel",
    EDIT_TAGS => "commandLibrary.editTags",
    NO_TAGS => "commandLibrary.noTags",
    SCOPE_LABEL => "commandLibrary.scopeLabel",
    USED_LABEL => "commandLibrary.usedLabel",
    // A plural key: how often the command was inserted.
    USED_COUNT => "commandLibrary.usedCount",
    INSERT => "commandLibrary.insert",
    INSERT_INTO_COMPOSER => "commandLibrary.insertIntoComposer",
    INSERTING => "commandLibrary.inserting",
    SELECT_TERMINAL_HINT => "commandLibrary.selectTerminalHint",
    CONFIRM_INSERT_TITLE => "commandLibrary.confirmInsertTitle",
    CONFIRM_INSERT_DESCRIPTION => "commandLibrary.confirmInsertDescription",
    CONFIRM_ENABLED => "commandLibrary.confirmEnabled",
    SELECT_HINT => "commandLibrary.selectHint",
    BACK_TO_LIST => "commandLibrary.backToList",
    // The tag manager.
    TAGS_TITLE => "commandLibrary.tags.title",
    TAGS_DESCRIPTION => "commandLibrary.tags.description",
    TAGS_MANAGE => "commandLibrary.tags.manage",
    TAGS_NAME => "commandLibrary.tags.name",
    TAGS_ADD => "commandLibrary.tags.add",
    TAGS_ADD_PLACEHOLDER => "commandLibrary.tags.addPlaceholder",
    TAGS_RENAME_PLACEHOLDER => "commandLibrary.tags.renamePlaceholder",
    TAGS_RENAME => "commandLibrary.tags.rename",
    TAGS_DELETE => "commandLibrary.tags.delete",
    TAGS_EMPTY => "commandLibrary.tags.empty",
    TAGS_SAVE_FAILED => "commandLibrary.tags.saveFailed",
    TAGS_DELETE_FAILED => "commandLibrary.tags.deleteFailed",
    // The scope a saved command is limited to.
    SCOPE_GLOBAL => "commandLibrary.scope.global",
    SCOPE_CONNECTION => "commandLibrary.scope.connection",
    SCOPE_PROFILE_BADGE => "commandLibrary.scope.profileBadge",
    // The saved command form.
    FORM_DESCRIPTION => "commandLibrary.form.description",
    FORM_NAME => "commandLibrary.form.name",
    FORM_NAME_REQUIRED => "commandLibrary.form.nameRequired",
    FORM_COMMAND => "commandLibrary.form.command",
    FORM_COMMAND_REQUIRED => "commandLibrary.form.commandRequired",
    FORM_COMMAND_HINT => "commandLibrary.form.commandHint",
    FORM_DESCRIPTION_LABEL => "commandLibrary.form.descriptionLabel",
    FORM_TAGS => "commandLibrary.form.tags",
    FORM_TAGS_PLACEHOLDER => "commandLibrary.form.tagsPlaceholder",
    FORM_TAGS_HINT => "commandLibrary.form.tagsHint",
    FORM_SELECTED_TAGS => "commandLibrary.form.selectedTags",
    FORM_AVAILABLE_TAGS => "commandLibrary.form.availableTags",
    FORM_ADD_TAG => "commandLibrary.form.addTag",
    FORM_REMOVE_TAG => "commandLibrary.form.removeTag",
    FORM_SCOPE => "commandLibrary.form.scope",
    FORM_SAVED_CONNECTION => "commandLibrary.form.savedConnection",
    FORM_FAVORITE => "commandLibrary.form.favorite",
    FORM_FAVORITE_HINT => "commandLibrary.form.favoriteHint",
    FORM_CONFIRM_BEFORE_RUN => "commandLibrary.form.confirmBeforeRun",
    FORM_CONFIRM_BEFORE_RUN_HINT => "commandLibrary.form.confirmBeforeRunHint",
    FORM_MCP_ENABLED => "commandLibrary.form.mcpEnabled",
    FORM_MCP_ENABLED_HINT => "commandLibrary.form.mcpEnabledHint",
    // What the panel reports after an action.
    MESSAGE_CREATED => "commandLibrary.messages.created",
    MESSAGE_UPDATED => "commandLibrary.messages.updated",
    MESSAGE_DELETED => "commandLibrary.messages.deleted",
    MESSAGE_INSERTED => "commandLibrary.messages.inserted",
    MESSAGE_SAVE_FAILED => "commandLibrary.messages.saveFailed",
    MESSAGE_DELETE_FAILED => "commandLibrary.messages.deleteFailed",
    MESSAGE_FAVORITE_FAILED => "commandLibrary.messages.favoriteFailed",
    MESSAGE_FAVORITE_ADDED => "commandLibrary.messages.favoriteAdded",
    MESSAGE_FAVORITE_REMOVED => "commandLibrary.messages.favoriteRemoved",
    MESSAGE_INSERT_FAILED => "commandLibrary.messages.insertFailed",
    MESSAGE_TERMINAL_UNAVAILABLE => "commandLibrary.messages.terminalUnavailable",
    // The variables a command asks for on insert.
    VARIABLES_TITLE => "commandLibrary.variables.title",
    VARIABLES_HINT => "commandLibrary.variables.hint",
    VARIABLES_ASK_FOR => "commandLibrary.variables.askFor",
    VARIABLES_ASK_ON_INSERT => "commandLibrary.variables.askOnInsert",
    VARIABLES_KEEP_LITERAL => "commandLibrary.variables.keepLiteral",
    VARIABLES_LABEL => "commandLibrary.variables.label",
    VARIABLES_TYPE => "commandLibrary.variables.type",
    VARIABLE_TYPE_TEXT => "commandLibrary.variables.types.text",
    VARIABLE_TYPE_NUMBER => "commandLibrary.variables.types.number",
    VARIABLE_TYPE_CHOICE => "commandLibrary.variables.types.choice",
    VARIABLE_TYPE_SECRET => "commandLibrary.variables.types.secret",
    VARIABLES_OPTIONS => "commandLibrary.variables.options",
    VARIABLES_OPTIONS_PLACEHOLDER => "commandLibrary.variables.optionsPlaceholder",
    VARIABLES_DEFAULT_VALUE => "commandLibrary.variables.defaultValue",
    VARIABLES_NO_DEFAULT => "commandLibrary.variables.noDefault",
    VARIABLES_SECRET_HINT => "commandLibrary.variables.secretHint",
    VARIABLES_REQUIRED => "commandLibrary.variables.required",
    VARIABLES_OPTIONAL => "commandLibrary.variables.optional",
    VARIABLES_NO_VALUE => "commandLibrary.variables.noValue",
    VARIABLES_FILL_DESCRIPTION => "commandLibrary.variables.fillDescription",
    VARIABLE_ERROR_OPTIONS => "commandLibrary.variables.errors.options",
    VARIABLE_ERROR_NUMBER => "commandLibrary.variables.errors.number",
    VARIABLE_VALUE_ERROR_REQUIRED => "commandLibrary.variables.valueErrors.required",
    VARIABLE_VALUE_ERROR_NUMBER => "commandLibrary.variables.valueErrors.number",
}

/// The message for a value the variables dialog rejects.
pub fn variable_value_error_key(error: VariableValueError) -> TranslationKey {
    match error {
        VariableValueError::Required => VARIABLE_VALUE_ERROR_REQUIRED,
        VariableValueError::Number => VARIABLE_VALUE_ERROR_NUMBER,
    }
}
