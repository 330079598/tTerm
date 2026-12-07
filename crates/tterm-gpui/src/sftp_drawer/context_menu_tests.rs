//! The row menu's icons.

use tterm_ui::components::context_menu::MenuIcon;

use crate::sftp_drawer::context_menu::{
    CD_ACTION, COMPRESS_ACTION, COPY_PATH_ACTION, DELETE_ACTION, DOWNLOAD_ACTION, EDIT_ACTION,
    EXTRACT_ACTION, OPEN_DEFAULT_ACTION, OPEN_EDITOR_ACTION, OPEN_WITH_ACTION, PERMISSIONS_ACTION,
    RENAME_ACTION, REVEAL_ACTION, menu_icon,
};

#[test]
fn every_row_menu_action_draws_an_icon() {
    let actions = [
        COPY_PATH_ACTION,
        REVEAL_ACTION,
        CD_ACTION,
        DOWNLOAD_ACTION,
        COMPRESS_ACTION,
        EXTRACT_ACTION,
        EDIT_ACTION,
        OPEN_EDITOR_ACTION,
        OPEN_DEFAULT_ACTION,
        OPEN_WITH_ACTION,
        RENAME_ACTION,
        PERMISSIONS_ACTION,
        DELETE_ACTION,
    ];
    for action in actions {
        assert!(
            menu_icon(action).is_some(),
            "the {action} row would otherwise draw no icon"
        );
    }
}

#[test]
fn a_copy_row_uses_the_copy_icon_and_delete_closes() {
    assert_eq!(menu_icon(COPY_PATH_ACTION), Some(MenuIcon::Copy));
    assert_eq!(menu_icon(DELETE_ACTION), Some(MenuIcon::Close));
    assert_eq!(menu_icon(DOWNLOAD_ACTION), Some(MenuIcon::FileDown));
    assert_eq!(menu_icon("not-an-sftp-action"), None);
}
