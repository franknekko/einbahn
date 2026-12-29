//! Finds installed VPN apps, so that the button in the ring opens the right one.
use std::path::{Path, PathBuf};

/// Known VPN apps without "VPN" in their name. All others are recognised by name.
const OTHERS: &[&str] = &["surfshark", "private internet access", "windscribe", "tunnelbear", "hotspot shield", "wireguard", "tunnelblick", "viscosity"];

/// VPN pane of the system settings.
pub const SETTINGS: &str = "x-apple.systempreferences:com.apple.NetworkExtensionSettingsUI.NESettingsUIExtension";

/// Name and location of the installed VPN apps, sorted by name.
pub fn installed() -> Vec<(String, PathBuf)> {
    let home = dirs::home_dir().map(|h| h.join("Applications"));
    find([Some(PathBuf::from("/Applications")), home].into_iter().flatten())
}

fn find(dirs: impl Iterator<Item = PathBuf>) -> Vec<(String, PathBuf)> {
    let mut found = vec![];
    for dir in dirs {
        for p in list(&dir) {
            // Some apps live in a folder of their own, for example with Setapp.
            if is_app(&p) { found.push(p) } else { found.extend(list(&p).into_iter().filter(|p| is_app(p))) }
        }
    }
    let mut apps: Vec<_> = found.into_iter().filter_map(|p| Some((p.file_stem()?.to_str()?.to_owned(), p))).filter(|(n, _)| is_vpn(n)).collect();
    apps.sort_by_key(|(n, _)| n.to_lowercase());
    apps.dedup_by(|a, b| a.0 == b.0);
    apps
}

fn list(dir: &Path) -> Vec<PathBuf> {
    std::fs::read_dir(dir).map(|d| d.flatten().map(|e| e.path()).collect()).unwrap_or_default()
}

fn is_app(p: &Path) -> bool {
    p.extension().is_some_and(|e| e == "app")
}

fn is_vpn(name: &str) -> bool {
    let n = name.to_lowercase();
    !n.contains("uninstall") && (n.contains("vpn") || OTHERS.contains(&n.as_str()))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn finds_vpn_apps() {
        let d = std::env::temp_dir().join(format!("einbahn-apps-{}", std::process::id()));
        for a in ["NordVPN.app/Contents", "Safari.app", "Setapp/ClearVPN.app", "Uninstall NordVPN.app", "Surfshark.app", "Mail.app/MailVPN.app"] {
            std::fs::create_dir_all(d.join(a)).unwrap();
        }
        let names: Vec<_> = find([d.clone(), d.join("missing")].into_iter()).into_iter().map(|a| a.0).collect();
        std::fs::remove_dir_all(&d).unwrap();
        assert_eq!(names, ["ClearVPN", "NordVPN", "Surfshark"]);
    }
}
