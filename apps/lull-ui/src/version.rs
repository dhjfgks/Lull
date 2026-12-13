//! Build version and release channel.
use semver::Version;
use std::sync::OnceLock;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Channel {
    Dev,
    Preview,
    Stable,
}

impl Channel {
    pub fn label(self) -> &'static str {
        match self {
            Self::Dev => "开发版",
            Self::Preview => "预览版",
            Self::Stable => "正式版",
        }
    }

    pub fn slug(self) -> &'static str {
        match self {
            Self::Dev => "dev",
            Self::Preview => "preview",
            Self::Stable => "stable",
        }
    }

    pub(crate) fn from_slug(value: &str) -> Option<Self> {
        match value.trim().to_ascii_lowercase().as_str() {
            "dev" | "development" => Some(Self::Dev),
            "preview" | "beta" | "rc" => Some(Self::Preview),
            "stable" | "release" => Some(Self::Stable),
            _ => None,
        }
    }

    pub(crate) fn infer(version: &Version) -> Option<Self> {
        let pre = version.pre.as_str().to_ascii_lowercase();
        if pre.split(['.', '-']).any(|part| part == "dev") {
            Some(Self::Dev)
        } else if ["preview", "beta", "rc"]
            .iter()
            .any(|marker| pre.contains(marker))
        {
            Some(Self::Preview)
        } else {
            None
        }
    }
}

#[derive(Clone, Debug)]
pub struct Current {
    pub version: Version,
    pub channel: Channel,
}

impl Current {
    pub fn display(&self) -> String {
        format!("v{} · {}", self.version, self.channel.label())
    }

    pub fn short(&self) -> String {
        format!("v{}", self.version)
    }
}

pub fn current() -> &'static Current {
    static CURRENT: OnceLock<Current> = OnceLock::new();
    CURRENT.get_or_init(|| {
        let raw = option_env!("LULL_VERSION").unwrap_or(env!("CARGO_PKG_VERSION"));
        let version =
            Version::parse(raw.trim_start_matches('v')).unwrap_or_else(|_| Version::new(0, 0, 0));
        let channel = option_env!("LULL_CHANNEL")
            .and_then(Channel::from_slug)
            .or_else(|| Channel::infer(&version))
            .unwrap_or(if cfg!(debug_assertions) {
                Channel::Dev
            } else {
                Channel::Stable
            });
        Current { version, channel }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn version(text: &str) -> Version {
        Version::parse(text).unwrap()
    }

    #[test]
    fn infers_channels_from_prerelease() {
        assert_eq!(Channel::infer(&version("0.2.0-dev.3")), Some(Channel::Dev));
        assert_eq!(
            Channel::infer(&version("0.2.0-preview.1")),
            Some(Channel::Preview)
        );
        assert_eq!(
            Channel::infer(&version("0.2.0-beta.2")),
            Some(Channel::Preview)
        );
        assert_eq!(Channel::infer(&version("0.2.0")), None);
    }

    #[test]
    fn parses_channel_slugs() {
        assert_eq!(Channel::from_slug("DEV"), Some(Channel::Dev));
        assert_eq!(Channel::from_slug("beta"), Some(Channel::Preview));
        assert_eq!(Channel::from_slug("release"), Some(Channel::Stable));
        assert_eq!(Channel::from_slug("nightly"), None);
    }
}
