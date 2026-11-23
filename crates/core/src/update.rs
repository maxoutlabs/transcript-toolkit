//! Whether a newer version has been published. The asking is done by the Windows app, which is the only
//! part of Transcript Toolkit that ever uses the network, and only when the user asks it to (a button, or a
//! weekly check that is off until turned on). `ttk` never does; `ttk --version` says which version it is.
//!
//! The question is one request to GitHub's public API for the repository's latest release. It sends no
//! information about the machine or its transcripts beyond what any web request carries.

/// The repository this build was published from, as `owner/name`. The release workflow says which, in
/// `TTK_REPOSITORY`; other builds use `repository` in Cargo.toml, and have no update check without it.
pub fn repository() -> Option<String> {
    repo_path(option_env!("TTK_REPOSITORY").unwrap_or(env!("CARGO_PKG_REPOSITORY")))
}

fn repo_path(url: &str) -> Option<String> {
    let rest = url.trim().trim_end_matches('/').trim_end_matches(".git").strip_prefix("https://github.com/")?;
    let mut parts = rest.split('/');
    let (owner, name) = (parts.next()?, parts.next()?);
    let ok = |s: &str| !s.is_empty() && s.chars().all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c));
    (ok(owner) && ok(name) && parts.next().is_none()).then(|| format!("{owner}/{name}"))
}

/// The path of the API request that answers the question, for `api.github.com`.
pub fn request_path(repo: &str) -> String {
    format!("/repos/{repo}/releases/latest")
}

/// A version such as `0.4.0`, `v0.4.0` or `1.2.3-rc.1`, as numbers that compare the right way. A
/// pre-release sorts before the release it leads up to.
fn parse(v: &str) -> Option<(u64, u64, u64, bool)> {
    let v = v.trim().trim_start_matches('v');
    let v = v.split_once('+').map_or(v, |x| x.0);
    let (core, pre) = match v.split_once('-') {
        Some((c, _)) => (c, true),
        None => (v, false),
    };
    let mut n = core.split('.').map(|x| x.parse::<u64>());
    let (a, b, c) = (n.next()?.ok()?, n.next().unwrap_or(Ok(0)).ok()?, n.next().unwrap_or(Ok(0)).ok()?);
    Some((a, b, c, !pre))
}

/// True if `latest` is a newer version than `current`.
pub fn is_newer(latest: &str, current: &str) -> bool {
    match (parse(latest), parse(current)) {
        (Some(l), Some(c)) => l > c,
        _ => false,
    }
}

pub struct Release {
    pub version: String,
    pub page: String,
}

/// Reads GitHub's answer: the release's tag and the address of its page.
pub fn read_answer(body: &str) -> Option<Release> {
    let v: serde_json::Value = serde_json::from_str(body).ok()?;
    let version = v["tag_name"].as_str()?.trim_start_matches('v').to_string();
    let page = v["html_url"].as_str().filter(|u| u.starts_with("https://github.com/"))?.to_string();
    Some(Release { version, page })
}

/// Seven days, the gap between automatic checks.
pub const WEEK_MS: i64 = 7 * 24 * 3600 * 1000;

/// An automatic check that could not get an answer is tried again a day later, not at every rescan.
pub const RETRY_MS: i64 = 24 * 3600 * 1000;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions_compare_by_number_and_release_beats_pre_release() {
        assert!(is_newer("v0.4.0", "0.3.0"));
        assert!(is_newer("0.10.0", "0.9.9"));
        assert!(!is_newer("0.3.0", "0.3.0"));
        assert!(!is_newer("0.2.9", "0.3.0"));
        assert!(is_newer("1.0.0", "1.0.0-rc.2"));
        assert!(!is_newer("1.0.0-rc.2", "1.0.0"));
        assert!(!is_newer("nonsense", "0.3.0"));
        assert!(!is_newer("0.3.0+build.7", "0.3.0"));
        assert!(is_newer("0.3.1+build.7", "0.3.0"));
    }

    #[test]
    fn the_repository_comes_from_its_github_address() {
        assert_eq!(repo_path("https://github.com/someone/transcript-toolkit"), Some("someone/transcript-toolkit".into()));
        assert_eq!(repo_path("https://github.com/someone/transcript-toolkit.git/"), Some("someone/transcript-toolkit".into()));
        assert_eq!(repo_path(""), None);
        assert_eq!(repo_path("https://example.com/a/b"), None);
        assert_eq!(repo_path("https://github.com/a/b/c"), None);
        assert_eq!(request_path("a/b"), "/repos/a/b/releases/latest");
    }

    #[test]
    fn a_release_build_knows_its_repository() {
        // Only says something when built the way the release workflow builds.
        if let Some(r) = option_env!("TTK_REPOSITORY") {
            assert!(repository().is_some() && repository() == repo_path(r), "TTK_REPOSITORY is not a GitHub address: {r}");
        }
    }

    #[test]
    fn reads_only_what_it_needs_from_the_answer() {
        let r = read_answer(r#"{"tag_name":"v0.4.0","html_url":"https://github.com/a/b/releases/tag/v0.4.0","body":"..."}"#).unwrap();
        assert_eq!((r.version.as_str(), r.page.as_str()), ("0.4.0", "https://github.com/a/b/releases/tag/v0.4.0"));
        // A page that is not on GitHub is not opened.
        assert!(read_answer(r#"{"tag_name":"v1","html_url":"https://elsewhere.example/x"}"#).is_none());
        assert!(read_answer("not json").is_none());
    }
}
