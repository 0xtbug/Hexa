//! The operating system a host runs, as Termius shows it: a logo on the
//! host's tile, found out after the first connection.

use gpui_kit::assets::IconName;
use gpui_kit::component::{ActiveTheme as _, Icon};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

/// What Hexa can tell apart. `id()` is what the store keeps.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Os {
    Ubuntu,
    Debian,
    Fedora,
    CentOs,
    RedHat,
    Rocky,
    Alma,
    Oracle,
    Arch,
    Alpine,
    OpenSuse,
    Kali,
    Mint,
    Raspbian,
    Amazon,
    FreeBsd,
    MacOs,
    Windows,
    /// Linux, but none of the above.
    Linux,
}

impl Os {
    pub const ALL: [Os; 19] = [
        Os::Ubuntu,
        Os::Debian,
        Os::Fedora,
        Os::CentOs,
        Os::RedHat,
        Os::Rocky,
        Os::Alma,
        Os::Oracle,
        Os::Arch,
        Os::Alpine,
        Os::OpenSuse,
        Os::Kali,
        Os::Mint,
        Os::Raspbian,
        Os::Amazon,
        Os::FreeBsd,
        Os::MacOs,
        Os::Windows,
        Os::Linux,
    ];

    pub fn id(self) -> &'static str {
        match self {
            Os::Ubuntu => "ubuntu",
            Os::Debian => "debian",
            Os::Fedora => "fedora",
            Os::CentOs => "centos",
            Os::RedHat => "redhat",
            Os::Rocky => "rocky",
            Os::Alma => "alma",
            Os::Oracle => "oracle",
            Os::Arch => "arch",
            Os::Alpine => "alpine",
            Os::OpenSuse => "opensuse",
            Os::Kali => "kali",
            Os::Mint => "mint",
            Os::Raspbian => "raspbian",
            Os::Amazon => "amazon",
            Os::FreeBsd => "freebsd",
            Os::MacOs => "macos",
            Os::Windows => "windows",
            Os::Linux => "linux",
        }
    }

    /// The one the store named, if any.
    pub fn from_id(id: &str) -> Option<Os> {
        Os::ALL.into_iter().find(|os| os.id() == id)
    }

    pub fn name(self) -> &'static str {
        match self {
            Os::Ubuntu => "Ubuntu",
            Os::Debian => "Debian",
            Os::Fedora => "Fedora",
            Os::CentOs => "CentOS",
            Os::RedHat => "Red Hat",
            Os::Rocky => "Rocky Linux",
            Os::Alma => "AlmaLinux",
            Os::Oracle => "Oracle Linux",
            Os::Arch => "Arch Linux",
            Os::Alpine => "Alpine",
            Os::OpenSuse => "openSUSE",
            Os::Kali => "Kali",
            Os::Mint => "Linux Mint",
            Os::Raspbian => "Raspberry Pi OS",
            Os::Amazon => "Amazon Linux",
            Os::FreeBsd => "FreeBSD",
            Os::MacOs => "macOS",
            Os::Windows => "Windows",
            Os::Linux => "Linux",
        }
    }

    /// The logo's asset path.
    pub fn logo(self) -> &'static str {
        LOGOS
            .iter()
            .find(|(os, _, _)| *os == self)
            .map_or("os/linux.svg", |(_, path, _)| path)
    }

    /// The distribution's own color, behind its logo.
    pub fn color(self) -> Hsla {
        let hex = match self {
            Os::Ubuntu => 0xE95420,
            Os::Debian => 0xA81D33,
            Os::Fedora => 0x3C6EB4,
            Os::CentOs => 0x932279,
            Os::RedHat => 0xCC0000,
            Os::Rocky => 0x10B981,
            Os::Alma => 0x0F4266,
            Os::Oracle => 0xC74634,
            Os::Arch => 0x1793D1,
            Os::Alpine => 0x0D597F,
            Os::OpenSuse => 0x73BA25,
            Os::Kali => 0x367BF0,
            Os::Mint => 0x69B53F,
            Os::Raspbian => 0xC51A4A,
            Os::Amazon => 0xFF9900,
            Os::FreeBsd => 0xAB2B28,
            Os::MacOs => 0x555555,
            Os::Windows => 0x0078D4,
            Os::Linux => 0x333333,
        };
        rgb(hex).into()
    }

    /// Reads what a server printed for `cat /etc/os-release; uname -s`
    /// (or `ver` on Windows).
    pub fn detect(output: &str) -> Option<Os> {
        let field = |name: &str| {
            output.lines().find_map(|line| {
                let value = line.trim().strip_prefix(name)?.strip_prefix('=')?;
                Some(value.trim_matches('"').to_lowercase())
            })
        };
        let by_id = |id: &str| -> Option<Os> {
            Some(match id {
                "ubuntu" | "pop" | "elementary" | "zorin" => Os::Ubuntu,
                "debian" => Os::Debian,
                "fedora" => Os::Fedora,
                "centos" => Os::CentOs,
                "rhel" | "redhat" => Os::RedHat,
                "rocky" => Os::Rocky,
                "almalinux" => Os::Alma,
                "ol" => Os::Oracle,
                "arch" | "manjaro" | "endeavouros" | "archarm" => Os::Arch,
                "alpine" => Os::Alpine,
                "kali" => Os::Kali,
                "linuxmint" => Os::Mint,
                "raspbian" => Os::Raspbian,
                "amzn" => Os::Amazon,
                id if id.starts_with("opensuse") || id == "sles" || id == "suse" => Os::OpenSuse,
                _ => return None,
            })
        };
        if let Some(os) = field("ID").as_deref().and_then(by_id) {
            return Some(os);
        }
        if let Some(like) = field("ID_LIKE")
            && let Some(os) = like.split_whitespace().find_map(by_id)
        {
            return Some(os);
        }
        let lower = output.to_lowercase();
        if lower.contains("microsoft windows") {
            Some(Os::Windows)
        } else if lower.contains("darwin") {
            Some(Os::MacOs)
        } else if lower.contains("freebsd") || lower.contains("openbsd") || lower.contains("netbsd")
        {
            Some(Os::FreeBsd)
        } else if lower.contains("linux") || field("ID").is_some() {
            Some(Os::Linux)
        } else {
            None
        }
    }
}

const LOGOS: &[(Os, &str, &[u8])] = &[
    (
        Os::Ubuntu,
        "os/ubuntu.svg",
        include_bytes!("../assets/os/ubuntu.svg"),
    ),
    (
        Os::Debian,
        "os/debian.svg",
        include_bytes!("../assets/os/debian.svg"),
    ),
    (
        Os::Fedora,
        "os/fedora.svg",
        include_bytes!("../assets/os/fedora.svg"),
    ),
    (
        Os::CentOs,
        "os/centos.svg",
        include_bytes!("../assets/os/centos.svg"),
    ),
    (
        Os::RedHat,
        "os/redhat.svg",
        include_bytes!("../assets/os/redhat.svg"),
    ),
    (
        Os::Rocky,
        "os/rocky.svg",
        include_bytes!("../assets/os/rocky.svg"),
    ),
    (
        Os::Alma,
        "os/alma.svg",
        include_bytes!("../assets/os/alma.svg"),
    ),
    (
        Os::Oracle,
        "os/oracle.svg",
        include_bytes!("../assets/os/oracle.svg"),
    ),
    (
        Os::Arch,
        "os/arch.svg",
        include_bytes!("../assets/os/arch.svg"),
    ),
    (
        Os::Alpine,
        "os/alpine.svg",
        include_bytes!("../assets/os/alpine.svg"),
    ),
    (
        Os::OpenSuse,
        "os/opensuse.svg",
        include_bytes!("../assets/os/opensuse.svg"),
    ),
    (
        Os::Kali,
        "os/kali.svg",
        include_bytes!("../assets/os/kali.svg"),
    ),
    (
        Os::Mint,
        "os/mint.svg",
        include_bytes!("../assets/os/mint.svg"),
    ),
    (
        Os::Raspbian,
        "os/raspbian.svg",
        include_bytes!("../assets/os/raspbian.svg"),
    ),
    (
        Os::Amazon,
        "os/amazon.svg",
        include_bytes!("../assets/os/amazon.svg"),
    ),
    (
        Os::FreeBsd,
        "os/freebsd.svg",
        include_bytes!("../assets/os/freebsd.svg"),
    ),
    (
        Os::MacOs,
        "os/macos.svg",
        include_bytes!("../assets/os/macos.svg"),
    ),
    (
        Os::Windows,
        "os/windows.svg",
        include_bytes!("../assets/os/windows.svg"),
    ),
    (
        Os::Linux,
        "os/linux.svg",
        include_bytes!("../assets/os/linux.svg"),
    ),
];

/// The bytes of an `os/…` logo, for the app's asset source.
pub fn logo_asset(path: &str) -> Option<&'static [u8]> {
    if path == FOLDER {
        return Some(FOLDER_SVG);
    }
    LOGOS
        .iter()
        .find(|(_, p, _)| *p == path)
        .map(|(_, _, bytes)| *bytes)
}

/// A filled folder, for file lists; Lucide's folders are outlines only.
pub const FOLDER: &str = "files/folder.svg";
const FOLDER_SVG: &[u8] = include_bytes!("../assets/folder.svg");

/// The filled folder, drawn in the text color.
pub fn folder(size: Rems) -> Svg {
    svg().path(FOLDER).size(size).flex_shrink_0()
}

/// Every logo path, for listing assets.
pub fn logo_paths() -> impl Iterator<Item = &'static str> {
    LOGOS.iter().map(|(_, path, _)| *path).chain([FOLDER])
}

/// The OS logo alone, no tile, drawn in the text color; `None` while the
/// OS is not known.
pub fn host_logo(os: &str, size: Rems) -> Option<Svg> {
    Os::from_id(os).map(|os| svg().path(os.logo()).size(size).flex_shrink_0())
}

/// A host's tile: its OS logo in white on the OS color, or a server icon
/// on the accent while the OS is not known yet.
pub fn host_tile(os: &str, size: Rems, cx: &App) -> Div {
    let theme = cx.theme();
    let os = Os::from_id(os);
    div()
        .size(size)
        .flex_shrink_0()
        .flex()
        .items_center()
        .justify_center()
        .rounded(theme.radius_lg)
        .bg(os.map_or(theme.primary, Os::color))
        .text_color(white())
        .map(|this| match os {
            Some(os) => this.child(svg().path(os.logo()).size(size * 0.6).text_color(white())),
            None => this.child(Icon::new(IconName::Server)),
        })
}

#[cfg(test)]
mod tests {
    use super::Os;

    #[test]
    fn reads_os_release_and_uname() {
        let ubuntu = "PRETTY_NAME=\"Ubuntu 24.04 LTS\"\nID=ubuntu\nID_LIKE=debian\nLinux\n";
        assert_eq!(Os::detect(ubuntu), Some(Os::Ubuntu));
        assert_eq!(Os::detect("ID=\"pop\"\n"), Some(Os::Ubuntu));
        assert_eq!(
            Os::detect("ID=\"weird\"\nID_LIKE=\"rhel centos fedora\"\n"),
            Some(Os::RedHat)
        );
        assert_eq!(Os::detect("ID=opensuse-leap\n"), Some(Os::OpenSuse));
        assert_eq!(Os::detect("FreeBSD\n"), Some(Os::FreeBsd));
        assert_eq!(Os::detect("Darwin\n"), Some(Os::MacOs));
        assert_eq!(
            Os::detect("\r\nMicrosoft Windows [Version 10.0.20348]\r\n"),
            Some(Os::Windows)
        );
        assert_eq!(Os::detect("Linux\n"), Some(Os::Linux));
        assert_eq!(Os::detect(""), None);
        for os in Os::ALL {
            assert_eq!(Os::from_id(os.id()), Some(os));
            assert!(super::logo_asset(os.logo()).is_some());
        }
    }
}
