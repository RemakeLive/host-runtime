//! Native AppKit menu-bar status item. AppKit owns menu tracking and dispatch.
#![allow(unsafe_code)]
use super::{validate, TrayConfig, TrayEvent};
use objc2::rc::Retained;
use objc2::{
    define_class, msg_send, sel, AllocAnyThread, DeclaredClass, MainThreadMarker, MainThreadOnly,
};
use objc2_app_kit::{
    NSBitmapFormat, NSBitmapImageRep, NSDeviceRGBColorSpace, NSImage, NSMenu, NSMenuItem,
    NSStatusBar, NSStatusItem, NSVariableStatusItemLength,
};
use objc2_foundation::{NSObject, NSSize, NSString};
use std::{ptr, sync::Arc};

struct Actions {
    emit: Arc<dyn Fn(TrayEvent) + Send + Sync>,
}
define_class!(
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[ivars = Actions]
    struct MenuTarget;
    impl MenuTarget {
        #[unsafe(method(remakeTraySelect:))]
        fn select(&self, sender: &NSMenuItem) {
            if sender.isEnabled() {
                let emit = self.ivars().emit.clone();
                let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| emit(TrayEvent::Menu(sender.tag() as i32))));
            }
        }
    }
);

pub struct Tray {
    item: Retained<NSStatusItem>,
    _target: Retained<MenuTarget>,
    _menu: Retained<NSMenu>,
}
fn image(config: &TrayConfig) -> Result<Retained<NSImage>, &'static str> {
    // Null planes instruct AppKit to allocate and own its pixel buffer. The
    // validated width, height and exact row stride bound the copy.
    let bitmap = unsafe {
        NSBitmapImageRep::initWithBitmapDataPlanes_pixelsWide_pixelsHigh_bitsPerSample_samplesPerPixel_hasAlpha_isPlanar_colorSpaceName_bitmapFormat_bytesPerRow_bitsPerPixel(
            NSBitmapImageRep::alloc(), ptr::null_mut(), config.width as isize, config.height as isize,
            8, 4, true, false, NSDeviceRGBColorSpace, NSBitmapFormat::AlphaNonpremultiplied,
            (config.width * 4) as isize, 32,
        )
    }.ok_or("could not allocate tray bitmap")?;
    let dest = bitmap.bitmapData();
    if dest.is_null() {
        return Err("missing tray bitmap storage");
    }
    unsafe {
        ptr::copy_nonoverlapping(config.rgba.as_ptr(), dest, config.rgba.len());
    }
    let size = NSSize::new(
        18.0 * f64::from(config.width) / f64::from(config.height),
        18.0,
    );
    let icon = NSImage::initWithSize(NSImage::alloc(), size);
    icon.addRepresentation(&bitmap);
    Ok(icon)
}
impl Tray {
    pub fn new(
        config: TrayConfig,
        emit: impl Fn(TrayEvent) + Send + Sync + 'static,
    ) -> Result<Self, Box<dyn std::error::Error>> {
        validate(&config)?;
        let mtm = MainThreadMarker::new().ok_or("tray requires the AppKit main thread")?;
        let icon = image(&config)?;
        let target = mtm.alloc().set_ivars(Actions {
            emit: Arc::new(emit),
        });
        let target: Retained<MenuTarget> = unsafe { msg_send![super(target), init] };
        let menu = NSMenu::initWithTitle(NSMenu::alloc(mtm), &NSString::from_str(&config.title));
        menu.setAutoenablesItems(false);
        for entry in &config.menu {
            let item = unsafe {
                NSMenuItem::initWithTitle_action_keyEquivalent(
                    NSMenuItem::alloc(mtm),
                    &NSString::from_str(&entry.label),
                    Some(sel!(remakeTraySelect:)),
                    &NSString::from_str(""),
                )
            };
            item.setTag(entry.id as isize);
            // The target is retained by Tray until the menu is detached.
            unsafe {
                item.setTarget(Some(&target));
            }
            item.setEnabled(entry.enabled);
            menu.addItem(&item);
        }
        let bar = NSStatusBar::systemStatusBar();
        let item = bar.statusItemWithLength(NSVariableStatusItemLength);
        item.setAutosaveName(Some(&NSString::from_str(&config.id)));
        let Some(button) = item.button(mtm) else {
            bar.removeStatusItem(&item);
            return Err("missing AppKit status button".into());
        };
        button.setImage(Some(&icon));
        button.setToolTip(Some(&NSString::from_str(&config.title)));
        item.setMenu(Some(&menu));
        Ok(Self {
            item,
            _target: target,
            _menu: menu,
        })
    }
    pub fn is_available(&self) -> bool {
        self.item.isVisible()
    }
}
impl Drop for Tray {
    fn drop(&mut self) {
        self.item.setMenu(None);
        NSStatusBar::systemStatusBar().removeStatusItem(&self.item);
    }
}
