//! RC-06 `GET …/activity-archive[/{checkpoint}/{class}]`.
use super::super::owner::activity::ArchiveRead;
use super::*;
use crate::controller_keys::activity::Class;
use rolvya_domain::ids::ProjectId;

/// `None` for another resource; `Some(Err)` for a malformed archive path.
pub(super) fn parse(kind: &str) -> Option<Result<Option<(u64, Class)>, AuthError>> {
    let tail = kind.strip_prefix("activity-archive")?;
    if tail.is_empty() {
        return Some(Ok(None));
    }
    let segment = tail.strip_prefix('/').and_then(|t| {
        let (number, class) = t.split_once('/')?;
        let canonical = number.len() <= 10
            && !number.starts_with('0')
            && number.bytes().all(|b| b.is_ascii_digit());
        Some((
            number.parse().ok().filter(|_| canonical)?,
            Class::parse(class)?,
        ))
    });
    Some(segment.map(Some).ok_or(AuthError::InvalidInput))
}
impl HumanBrowserServer {
    pub(super) async fn activity_archive(
        &self,
        h: &SessionHandle,
        p: &ProjectId,
        segment: Option<(u64, Class)>,
        c: &BrowserContext,
    ) -> Result<Response<Body>, AuthError> {
        let answer =
            |status, error| Ok(json(status, &serde_json::json!({"schema":1,"error":error})));
        match self.auth.activity_archive(h, p, segment, c).await? {
            ArchiveRead::Found(v) => Ok(json(StatusCode::OK, &v)),
            ArchiveRead::Missing => answer(StatusCode::NOT_FOUND, "not_archived"),
            ArchiveRead::Denied => answer(StatusCode::FORBIDDEN, "project_access_denied"),
            ArchiveRead::Unverified => answer(StatusCode::CONFLICT, "archive_unverified"),
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_canonical_archive_paths_parse() {
        assert!(parse("activity/scheduler").is_none());
        assert!(matches!(parse("activity-archive"), Some(Ok(None))));
        assert!(matches!(
            parse("activity-archive/3/critical"),
            Some(Ok(Some((3, Class::Critical))))
        ));
        for bad in [
            "activity-archive/",
            "activity-archive/3",
            "activity-archive/0/routine",
            "activity-archive/03/routine",
            "activity-archive/+3/routine",
            "activity-archive/3/secret",
            "activity-archive/3/routine/x",
            "activity-archive/99999999999/routine",
            "activity-archivex",
        ] {
            assert!(matches!(parse(bad), Some(Err(_))), "{bad}");
        }
    }
}
