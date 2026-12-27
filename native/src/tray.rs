//! Shared system-tray model and platform adapters.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MenuItem {
    pub id: i32,
    pub label: String,
    pub enabled: bool,
}
#[derive(Clone, Debug)]
pub struct TrayConfig {
    pub id: String,
    pub title: String,
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
    pub menu: Vec<MenuItem>,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TrayEvent {
    Activate,
    Menu(i32),
}
fn validate(config: &TrayConfig) -> Result<(), &'static str> {
    let pixels = (config.width as usize)
        .checked_mul(config.height as usize)
        .and_then(|n| n.checked_mul(4));
    if config.width == 0
        || config.height == 0
        || config.width > 512
        || config.height > 512
        || pixels != Some(config.rgba.len())
    {
        return Err("invalid tray image");
    }
    if config.id.is_empty()
        || config.id.len() > 128
        || config.title.len() > 256
        || config.menu.len() > 32
        || config.id.contains('\0')
        || config.title.contains('\0')
    {
        return Err("invalid tray metadata");
    }
    let mut ids = std::collections::BTreeSet::new();
    if config
        .menu
        .iter()
        .any(|m| m.id <= 0 || !ids.insert(m.id) || m.label.len() > 256 || m.label.contains('\0'))
    {
        return Err("invalid tray menu");
    }
    Ok(())
}

#[cfg(target_os = "linux")]
#[path = "tray_linux.rs"]
mod platform;
#[cfg(target_os = "windows")]
#[path = "tray_windows.rs"]
mod platform;
#[cfg(target_os = "macos")]
#[path = "tray_macos.rs"]
mod platform;

pub use platform::Tray;

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn shared_validation_rejects_duplicate_ids_and_bad_pixels() {
        let mut config = TrayConfig {
            id: "test".into(),
            title: "Test".into(),
            width: 1,
            height: 1,
            rgba: vec![1, 2, 3, 4],
            menu: vec![MenuItem {
                id: 5,
                label: "Show".into(),
                enabled: true,
            }],
        };
        assert!(validate(&config).is_ok());
        config.menu.push(config.menu[0].clone());
        assert!(validate(&config).is_err());
        config.menu.pop();
        config.rgba.pop();
        assert!(validate(&config).is_err());
    }
}
