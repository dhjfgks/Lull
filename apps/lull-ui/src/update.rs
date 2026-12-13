//! User-initiated update check through GitHub Releases, without api.github.com.
//!
//! Stable builds read the `/releases/latest` redirect. Preview builds read the
//! public releases Atom feed, which includes prereleases and does not use the
//! REST API. Development builds do not check for updates.
use crate::version::{self, Channel, Current};
use quick_xml::events::Event;
use semver::Version;
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::time::Duration;

const LATEST: &str = "https://github.com/dhjfgks/Lull/releases/latest";
const ATOM: &str = "https://github.com/dhjfgks/Lull/releases.atom";
pub const RELEASES: &str = "https://github.com/dhjfgks/Lull/releases";
pub const NO_RELEASE: &str = "尚未发布可用版本";

#[derive(Clone)]
pub struct UpdateInfo {
    pub version: Version,
    pub channel: Channel,
    pub page: String,
}

#[derive(Clone, Default)]
pub enum UpdateStatus {
    #[default]
    Idle,
    Checking,
    Dev,
    NoRelease,
    Current,
    Available(UpdateInfo),
    Failed(String),
}

#[derive(Default)]
pub struct UpdateState {
    status: UpdateStatus,
    rx: Option<Receiver<Result<Option<UpdateInfo>, String>>>,
}

impl UpdateState {
    pub fn status(&self) -> &UpdateStatus {
        &self.status
    }

    pub fn poll(&mut self) {
        let Some(rx) = &self.rx else { return };
        match rx.try_recv() {
            Ok(Ok(None)) => {
                self.status = UpdateStatus::Current;
                self.rx = None;
            }
            Ok(Ok(Some(info))) => {
                self.status = UpdateStatus::Available(info);
                self.rx = None;
            }
            Ok(Err(error)) => {
                self.status = if error == NO_RELEASE {
                    UpdateStatus::NoRelease
                } else {
                    UpdateStatus::Failed(error)
                };
                self.rx = None;
            }
            Err(TryRecvError::Empty) => {}
            Err(TryRecvError::Disconnected) => {
                self.status = UpdateStatus::Failed("检查未完成".into());
                self.rx = None;
            }
        }
    }

    pub fn reset(&mut self) {
        self.status = UpdateStatus::Idle;
        self.rx = None;
    }

    pub fn check(&mut self, channel: Channel, waker: cpui::Waker) {
        if matches!(self.status, UpdateStatus::Checking) {
            return;
        }
        if channel == Channel::Dev {
            self.status = UpdateStatus::Dev;
            self.rx = None;
            return;
        }
        let current = Current {
            version: version::current().version.clone(),
            channel,
        };
        self.status = UpdateStatus::Checking;
        let (tx, rx) = mpsc::channel();
        self.rx = Some(rx);
        std::thread::spawn(move || {
            let _ = tx.send(check(&current));
            waker.wake();
        });
    }
}

/// Opens a URL in the default browser without shelling out.
pub fn open(url: &str) {
    use objc2_app_kit::NSWorkspace;
    use objc2_foundation::{NSString, NSURL};
    let text = NSString::from_str(url);
    if let Some(url) = NSURL::URLWithString(&text) {
        let _ = NSWorkspace::sharedWorkspace().openURL(&url);
    }
}

fn agent() -> ureq::Agent {
    ureq::AgentBuilder::new()
        .timeout(Duration::from_secs(10))
        .user_agent(&format!("Lull/{}", version::current().version))
        .build()
}

fn check(current: &Current) -> Result<Option<UpdateInfo>, String> {
    match current.channel {
        Channel::Dev => Ok(None),
        Channel::Stable => check_stable(current),
        Channel::Preview => check_preview(current),
    }
}

/// `/releases/latest` redirects to `/releases/tag/<tag>` for the latest stable
/// release. The final URL is the version, so no REST API is involved.
fn check_stable(current: &Current) -> Result<Option<UpdateInfo>, String> {
    let response = agent().get(LATEST).call().map_err(|error| {
        eprintln!("Lull update: {error}");
        "无法连接更新服务".to_string()
    })?;
    let page = response.get_url().to_string();
    let tag = tag_from_page(&page)?;
    if tag == "releases" {
        return Err(NO_RELEASE.to_string());
    }
    let version = parse_version(tag)?;
    if version.pre.is_empty() && version > current.version {
        Ok(Some(UpdateInfo {
            version,
            channel: Channel::Stable,
            page,
        }))
    } else {
        Ok(None)
    }
}

/// The Atom feed lists both stable and prerelease tags. Preview builds accept
/// the highest semantic version, including a newer stable release.
fn check_preview(current: &Current) -> Result<Option<UpdateInfo>, String> {
    let body = agent()
        .get(ATOM)
        .call()
        .map_err(|error| {
            eprintln!("Lull update: {error}");
            "无法连接更新服务".to_string()
        })?
        .into_string()
        .map_err(|error| {
            eprintln!("Lull update: {error}");
            "更新信息暂不可用".to_string()
        })?;
    let releases = atom_releases(&body)?;
    let mut best: Option<(Version, String)> = None;
    for (tag, page) in releases {
        let Ok(version) = parse_version(&tag) else {
            continue;
        };
        if version <= current.version {
            continue;
        }
        if best
            .as_ref()
            .is_none_or(|(existing, _)| version > *existing)
        {
            best = Some((version, page));
        }
    }
    Ok(best.map(|(version, page)| UpdateInfo {
        channel: Channel::infer(&version).unwrap_or(Channel::Stable),
        version,
        page,
    }))
}

fn tag_from_page(page: &str) -> Result<&str, String> {
    page.rsplit('/')
        .next()
        .filter(|tag| !tag.is_empty())
        .ok_or_else(|| "更新信息暂不可用".to_string())
}

fn parse_version(tag: &str) -> Result<Version, String> {
    Version::parse(tag.trim().trim_start_matches('v')).map_err(|_| "更新信息暂不可用".to_string())
}

fn atom_releases(xml: &str) -> Result<Vec<(String, String)>, String> {
    let mut reader = quick_xml::Reader::from_str(xml);
    let mut in_entry = false;
    let mut releases = Vec::new();
    loop {
        match reader.read_event() {
            Ok(Event::Start(event)) => {
                if event.name().as_ref() == b"entry" {
                    in_entry = true;
                } else if in_entry && event.name().as_ref() == b"link" {
                    collect_link(&event, &mut releases);
                }
            }
            Ok(Event::Empty(event)) if in_entry && event.name().as_ref() == b"link" => {
                collect_link(&event, &mut releases);
            }
            Ok(Event::End(event)) if event.name().as_ref() == b"entry" => {
                in_entry = false;
            }
            Ok(Event::Eof) => break,
            Err(error) => {
                eprintln!("Lull update: atom parse: {error}");
                return Err("更新信息暂不可用".to_string());
            }
            _ => {}
        }
    }
    if releases.is_empty() {
        return Err(NO_RELEASE.to_string());
    }
    Ok(releases)
}

fn collect_link(event: &quick_xml::events::BytesStart<'_>, releases: &mut Vec<(String, String)>) {
    for attribute in event.attributes().flatten() {
        if attribute.key.as_ref() != b"href" {
            continue;
        }
        let Ok(href) = attribute.normalized_value(quick_xml::XmlVersion::Implicit1_0) else {
            continue;
        };
        let Some((_, tag)) = href.rsplit_once("/releases/tag/") else {
            continue;
        };
        let tag = tag.split(['?', '#']).next().unwrap_or(tag);
        if !tag.is_empty() {
            releases.push((tag.to_string(), href.to_string()));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ATOM_SAMPLE: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<feed xmlns="http://www.w3.org/2005/Atom">
  <entry>
    <title>v0.2.0</title>
    <link rel="alternate" type="text/html" href="https://github.com/dhjfgks/Lull/releases/tag/v0.2.0"/>
  </entry>
  <entry>
    <title>v0.3.0-preview.1</title>
    <link rel="alternate" type="text/html" href="https://github.com/dhjfgks/Lull/releases/tag/v0.3.0-preview.1"/>
  </entry>
  <entry>
    <title>not a version</title>
    <link rel="self" type="application/atom+xml" href="https://github.com/dhjfgks/Lull/releases/tag/nightly"/>
  </entry>
</feed>"#;

    #[test]
    fn reads_atom_release_tags() {
        let releases = atom_releases(ATOM_SAMPLE).unwrap();
        assert_eq!(releases.len(), 3);
        assert_eq!(releases[0].0, "v0.2.0");
        assert_eq!(releases[1].0, "v0.3.0-preview.1");
    }

    #[test]
    fn compares_semver() {
        let current = parse_version("v0.2.0-preview.1").unwrap();
        let stable = parse_version("0.2.0").unwrap();
        let next = parse_version("0.3.0-preview.1").unwrap();
        assert!(stable > current);
        assert!(next > current);
        assert!(next > stable);
        assert!(parse_version("v0.2.0-beta.1").is_ok());
    }

    #[test]
    fn extracts_tag_from_redirect() {
        assert_eq!(
            tag_from_page("https://github.com/dhjfgks/Lull/releases/tag/v0.2.0").unwrap(),
            "v0.2.0"
        );
    }

    fn stable_current() -> Current {
        Current {
            version: parse_version(env!("CARGO_PKG_VERSION")).unwrap(),
            channel: Channel::Stable,
        }
    }

    #[test]
    #[ignore = "network: checks github.com/dhjfgks/Lull/releases/latest"]
    fn live_stable_check() {
        match check(&stable_current()) {
            Ok(Some(info)) => println!("new stable {} at {}", info.version, info.page),
            Ok(None) => println!("stable is current"),
            Err(error) => println!("no stable release: {error}"),
        }
    }

    #[test]
    #[ignore = "network: checks github.com/dhjfgks/Lull/releases.atom"]
    fn live_preview_check() {
        let current = Current {
            version: parse_version(env!("CARGO_PKG_VERSION")).unwrap(),
            channel: Channel::Preview,
        };
        match check(&current) {
            Ok(Some(info)) => println!("new preview/stable {} at {}", info.version, info.page),
            Ok(None) => println!("preview is current"),
            Err(error) => println!("no preview release: {error}"),
        }
    }
}
