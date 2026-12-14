//! The localized wording of the SFTP drawer's status notices.
//!
//! Deletions report through structured kinds so their toast titles and
//! descriptions match the WebView's catalogue in every language, while the
//! remaining notices keep their ready-made message as the toast title.

use tterm_core::i18n::keys;
use tterm_core::i18n::translate::TranslationRequest;
use tterm_ui::components::toast::ToastVariant;

use super::state::{SftpNoticeKind, SftpStatusNotice};
use crate::locale::Locale;

/// Turns one status notice into the variant, title and description of a toast.
pub(crate) fn format_notice_toast(
    locale: &Locale,
    notice: SftpStatusNotice,
) -> (ToastVariant, String, Option<String>) {
    match notice.kind {
        Some(SftpNoticeKind::DeleteSuccess {
            count,
            used_command,
        }) => {
            let title = translate(
                locale,
                TranslationRequest::new(keys::sftp::DELETE_SUCCESS).count(count as f64),
            );
            let description = used_command.then(|| {
                translate(
                    locale,
                    TranslationRequest::new(keys::sftp::DELETE_USED_COMMAND),
                )
            });
            (ToastVariant::Default, title, description)
        }
        Some(SftpNoticeKind::DeleteFailure {
            detail,
            failed_count,
        }) => {
            let title = translate(locale, TranslationRequest::new(keys::sftp::DELETE_FAILURE));
            let description = detail.or_else(|| {
                failed_count.map(|count| {
                    let request = TranslationRequest::new(keys::sftp::DELETE_FAILED_COUNT)
                        .count(count as f64);
                    translate(locale, request)
                })
            });
            (ToastVariant::Destructive, title, description)
        }
        None => (
            if notice.is_error {
                ToastVariant::Destructive
            } else {
                ToastVariant::Default
            },
            notice.message,
            None,
        ),
    }
}

fn translate(locale: &Locale, request: TranslationRequest<'_>) -> String {
    let key = request.key;
    locale.translate(request).unwrap_or_else(|error| {
        eprintln!("tterm-gpui: failed to translate an SFTP toast: {error}");
        key.as_str().to_string()
    })
}

#[cfg(test)]
mod tests {
    use tterm_core::i18n::language::Language;

    use super::*;

    fn success(
        language: Language,
        count: usize,
        used_command: bool,
    ) -> (ToastVariant, String, Option<String>) {
        format_notice_toast(
            &Locale::new(language),
            SftpStatusNotice::info("fallback".to_owned()).with_kind(
                SftpNoticeKind::DeleteSuccess {
                    count,
                    used_command,
                },
            ),
        )
    }

    fn failure(
        language: Language,
        detail: Option<&str>,
        failed_count: Option<usize>,
    ) -> (ToastVariant, String, Option<String>) {
        format_notice_toast(
            &Locale::new(language),
            SftpStatusNotice::error("fallback".to_owned()).with_kind(
                SftpNoticeKind::DeleteFailure {
                    detail: detail.map(str::to_owned),
                    failed_count,
                },
            ),
        )
    }

    #[test]
    fn delete_success_toasts_are_localized() {
        let (variant, title, description) = success(Language::En, 2, false);
        assert_eq!(variant, ToastVariant::Default);
        assert_eq!(title, "Deleted 2 items.");
        assert_eq!(description, None);

        let (variant, title, description) = success(Language::En, 1, true);
        assert_eq!(variant, ToastVariant::Default);
        assert_eq!(title, "Deleted 1 item.");
        assert_eq!(
            description.as_deref(),
            Some("Used remote command delete for a large folder.")
        );

        let (variant, title, description) = success(Language::Zh, 1, false);
        assert_eq!(variant, ToastVariant::Default);
        assert_eq!(title, "已删除 1 个项目。");
        assert_eq!(description, None);

        let (variant, title, description) = success(Language::Zh, 2, true);
        assert_eq!(variant, ToastVariant::Default);
        assert_eq!(title, "已删除 2 个项目。");
        assert_eq!(
            description.as_deref(),
            Some("已对大文件夹使用远程命令删除。")
        );
    }

    #[test]
    fn delete_failure_toasts_are_localized() {
        let (variant, title, description) =
            failure(Language::En, Some("Permission denied"), Some(2));
        assert_eq!(variant, ToastVariant::Destructive);
        assert_eq!(title, "Failed to delete selected items.");
        assert_eq!(description.as_deref(), Some("Permission denied"));

        let (variant, title, description) = failure(Language::En, None, Some(3));
        assert_eq!(variant, ToastVariant::Destructive);
        assert_eq!(title, "Failed to delete selected items.");
        assert_eq!(description.as_deref(), Some("Failed to delete 3 items."));

        let (variant, title, description) = failure(Language::Zh, None, Some(3));
        assert_eq!(variant, ToastVariant::Destructive);
        assert_eq!(title, "删除所选项目失败。");
        assert_eq!(description.as_deref(), Some("未能删除 3 个项目。"));

        let (variant, title, description) = failure(Language::Zh, Some("权限不足"), None);
        assert_eq!(variant, ToastVariant::Destructive);
        assert_eq!(title, "删除所选项目失败。");
        assert_eq!(description.as_deref(), Some("权限不足"));
    }

    #[test]
    fn plain_notices_keep_their_own_message() {
        let locale = Locale::new(Language::En);
        let (variant, title, description) = format_notice_toast(
            &locale,
            SftpStatusNotice::info("Full path copied.".to_owned()),
        );
        assert_eq!(variant, ToastVariant::Default);
        assert_eq!(title, "Full path copied.");
        assert_eq!(description, None);

        let (variant, title, description) = format_notice_toast(
            &locale,
            SftpStatusNotice::error("Permission denied".to_owned()),
        );
        assert_eq!(variant, ToastVariant::Destructive);
        assert_eq!(title, "Permission denied");
        assert_eq!(description, None);
    }
}
