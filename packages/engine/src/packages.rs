//! Finding, opening, downloading, and popping packages.

use std::path::{Path, PathBuf};

use sendsafely::models::{PackageId, PackageSummary};
use sendsafely::{
    DownloadOptions, FileSink, PackageHandle, PackageListKind, ProgressFn, SecureLink,
};

use crate::{EngineError, Result, Session};

/// Per-file progress: `(file index, event)`.
pub type FileProgress = std::sync::Arc<dyn Fn(usize, &sendsafely::TransferEvent) + Send + Sync>;

/// A user-supplied package reference.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PackageRef {
    /// A secure link (includes the keycode).
    Link(SecureLink),
    /// `@N`: the Nth most recent package (1-based).
    Recent(usize),
    /// A package ID or unique ID prefix.
    Id(String),
}

impl PackageRef {
    /// Parse a reference: a link, `@N`, or an ID/prefix.
    #[must_use]
    pub fn parse(text: &str) -> Self {
        let text = text.trim();
        if let Ok(link) = SecureLink::parse(text) {
            return Self::Link(link);
        }
        if let Some(n) = text.strip_prefix('@').and_then(|n| n.parse::<usize>().ok()) {
            return Self::Recent(n.max(1));
        }
        Self::Id(text.to_owned())
    }
}

/// Resolve `@N` or an ID prefix against a package list.
///
/// Matching is exact first, then case-insensitive prefix; ambiguity is an
/// error listing the candidates (never a guess).
///
/// # Errors
///
/// * [`EngineError::NotFound`] / [`EngineError::Ambiguous`]
pub fn resolve_package<'a>(
    packages: &'a [PackageSummary],
    query: &PackageRef,
) -> Result<&'a PackageSummary> {
    match query {
        PackageRef::Recent(n) => packages
            .get(n - 1)
            .ok_or_else(|| EngineError::NotFound(format!("@{n}"))),
        PackageRef::Id(id) => {
            if let Some(exact) = packages
                .iter()
                .find(|p| p.package_id.as_str().eq_ignore_ascii_case(id))
            {
                return Ok(exact);
            }
            let lower = id.to_ascii_lowercase();
            let matches: Vec<&PackageSummary> = packages
                .iter()
                .filter(|p| {
                    p.package_id
                        .as_str()
                        .to_ascii_lowercase()
                        .starts_with(&lower)
                })
                .collect();
            match matches.as_slice() {
                [one] => Ok(one),
                [] => Err(EngineError::NotFound(id.clone())),
                many => Err(EngineError::Ambiguous {
                    query: id.clone(),
                    matches: many.iter().map(|p| p.package_id.to_string()).collect(),
                }),
            }
        }
        PackageRef::Link(link) => packages
            .iter()
            .find(|p| p.package_code == *link.package_code())
            .ok_or_else(|| EngineError::NotFound(link.package_code().to_string())),
    }
}

/// Open a package with its keycode: from a link, or recovered through this
/// machine's trusted-device key.
///
/// # Errors
///
/// * [`EngineError::NoDevice`] if no link is given and no device is registered
/// * [`EngineError::Sdk`] if the keycode was never shared with this device
pub async fn open_package(
    session: &Session,
    package_id: &PackageId,
    link: Option<&SecureLink>,
) -> Result<PackageHandle> {
    if let Some(link) = link {
        return Ok(session.client.open_link(link).await?);
    }
    let device = session.device()?;
    Ok(session
        .device_client()
        .open_with_device(package_id, device)
        .await?)
}

/// Download every file of a package into `directory` (and the message into
/// `secure-message-<id>.txt` when `save_message` is set).
///
/// `progress` receives `(file index, event)`.
///
/// # Errors
///
/// * [`EngineError::Sdk`] / [`EngineError::Io`] on failure
pub async fn download_package(
    session: &Session,
    handle: &PackageHandle,
    directory: &Path,
    save_message: bool,
    progress: Option<FileProgress>,
) -> Result<Vec<PathBuf>> {
    std::fs::create_dir_all(directory)?;
    let mut written = Vec::new();
    for (index, file) in handle.package().files.iter().enumerate() {
        let mut sink = FileSink::in_directory(directory, &file.file_name)?;
        let file_progress: Option<ProgressFn> = progress.clone().map(|p| {
            std::sync::Arc::new(move |e: &sendsafely::TransferEvent| p(index, e)) as ProgressFn
        });
        let options = DownloadOptions {
            progress: file_progress,
            ..DownloadOptions::default()
        };
        session
            .client
            .download_file(handle, &file.file_id, &mut sink, &options)
            .await?;
        written.push(sink.destination().to_path_buf());
    }
    if save_message
        && handle.package().package_contains_message
        && let Some(message) = session.client.read_message(handle).await?
    {
        let path = directory.join(format!("secure-message-{}.txt", handle.id()));
        std::fs::write(&path, message)?;
        written.push(path);
    }
    Ok(written)
}

/// The newest active package in a list.
#[must_use]
pub fn newest_active(packages: &[PackageSummary]) -> Option<&PackageSummary> {
    packages.iter().find(|p| p.effective_state().is_active())
}

/// Self-drop: download the newest active package sent from this account
/// (via the trusted-device key) into `directory`, then archive it.
///
/// # Errors
///
/// * [`EngineError::NotFound`] if there is nothing to pop
/// * [`EngineError::NoDevice`] if this machine is not registered
pub async fn pop(
    session: &Session,
    directory: &Path,
    progress: Option<FileProgress>,
) -> Result<(PackageId, Vec<PathBuf>)> {
    let packages = session.client.all_packages(PackageListKind::Sent).await?;
    let newest = newest_active(&packages)
        .ok_or_else(|| EngineError::NotFound("an active package".into()))?;
    let handle = open_package(session, &newest.package_id, None).await?;
    let written = download_package(session, &handle, directory, true, progress).await?;
    session.client.delete_package(handle.id()).await?;
    Ok((handle.id().clone(), written))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn summary(id: &str) -> PackageSummary {
        PackageSummary {
            package_id: PackageId::new(id),
            ..PackageSummary::default()
        }
    }

    #[test]
    fn references_resolve_strictly() {
        let list = vec![
            summary("ABCD-1111"),
            summary("ABCE-2222"),
            summary("ZZZZ-9999"),
        ];
        assert_eq!(
            resolve_package(&list, &PackageRef::parse("@2"))
                .unwrap()
                .package_id
                .as_str(),
            "ABCE-2222"
        );
        assert_eq!(
            resolve_package(&list, &PackageRef::parse("zz"))
                .unwrap()
                .package_id
                .as_str(),
            "ZZZZ-9999"
        );
        assert!(matches!(
            resolve_package(&list, &PackageRef::parse("ABC")),
            Err(EngineError::Ambiguous { .. })
        ));
        assert!(matches!(
            resolve_package(&list, &PackageRef::parse("@9")),
            Err(EngineError::NotFound(_))
        ));
        assert!(matches!(
            resolve_package(&list, &PackageRef::parse("abcd-1111")),
            Ok(p) if p.package_id.as_str() == "ABCD-1111"
        ));
    }

    #[test]
    fn link_references_parse() {
        let r = PackageRef::parse("https://x.sendsafely.com/receive/?packageCode=abc#keyCode=def");
        assert!(matches!(r, PackageRef::Link(_)));
    }
}
