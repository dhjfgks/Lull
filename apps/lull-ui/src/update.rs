//! User-initiated update check through GitHub Releases, without api.github.com.
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::time::Duration;

const LATEST: &str = "https://github.com/dhjfgks/Lull/releases/latest";
pub const RELEASES: &str = "https://github.com/dhjfgks/Lull/releases";
pub const NO_RELEASE: &str = "尚未发布可用版本";

#[derive(Clone)]
pub struct UpdateInfo {
    pub version: String,
    pub page: String,
}

#[derive(Clone, Default)]
pub enum UpdateStatus {
    #[default]
    Idle,
    Checking,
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

    pub fn check(&mut self, waker: cpui::Waker) {
        if matches!(self.status, UpdateStatus::Checking) {
            return;
        }
        self.status = UpdateStatus::Checking;
        let (tx, rx) = mpsc::channel();
        self.rx = Some(rx);
        std::thread::spawn(move || {
            let _ = tx.send(check());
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

/// GitHub redirects `releases/latest` to `/releases/tag/<tag>`; that final
/// URL is the version, so no REST API or JSON parsing is involved.
fn check() -> Result<Option<UpdateInfo>, String> {
    let agent = ureq::AgentBuilder::new()
        .timeout(Duration::from_secs(10))
        .user_agent(concat!("Lull/", env!("CARGO_PKG_VERSION")))
        .build();
    let response = agent.get(LATEST).call().map_err(|error| {
        eprintln!("Lull update: {error}");
        "无法连接更新服务".to_string()
    })?;
    let page = response.get_url().to_string();
    let tag = page
        .rsplit('/')
        .next()
        .filter(|tag| !tag.is_empty())
        .ok_or_else(|| "更新信息暂不可用".to_string())?;
    if tag == "releases" {
        return Err(NO_RELEASE.to_string());
    }
    let version = tag.trim_start_matches('v').to_string();
    if newer(&version, env!("CARGO_PKG_VERSION")) {
        Ok(Some(UpdateInfo { version, page }))
    } else {
        Ok(None)
    }
}

fn newer(latest: &str, current: &str) -> bool {
    parts(latest) > parts(current)
}

fn parts(version: &str) -> Vec<u64> {
    version
        .trim_start_matches('v')
        .split('-')
        .next()
        .unwrap_or(version)
        .split('.')
        .map(|part| {
            part.chars()
                .take_while(char::is_ascii_digit)
                .collect::<String>()
                .parse()
                .unwrap_or(0)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compares_versions() {
        assert!(newer("0.2.0", "0.1.0"));
        assert!(newer("1.0", "0.9.9"));
        assert!(!newer("0.1.0", "0.1.0"));
        assert!(!newer("v0.1.0-beta", "0.1.0"));
    }

    #[test]
    fn reads_tags() {
        assert_eq!(parts("v1.2.3"), vec![1, 2, 3]);
        assert_eq!(parts("0.1.0-beta.1"), vec![0, 1, 0]);
    }

    #[test]
    #[ignore = "network: checks github.com/dhjfgks/Lull/releases/latest"]
    fn live_release_redirect() {
        match check() {
            Ok(Some(info)) => println!("new version {} at {}", info.version, info.page),
            Ok(None) => println!("current version"),
            Err(error) => println!("no update result: {error}"),
        }
    }
}
