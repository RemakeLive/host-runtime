#![cfg(target_os = "linux")]
//! Real D-Bus protocol test on a disposable, explicitly supplied bus.
use gio::prelude::*;
use glib::{Variant, VariantTy};
use remakelive_native::tray::{MenuItem, Tray, TrayConfig, TrayEvent};
use std::{
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex,
    },
    time::{Duration, Instant},
};
const WATCHER: &str = "org.kde.StatusNotifierWatcher";
const WATCH_XML: &str = r#"<node><interface name="org.kde.StatusNotifierWatcher"><method name="RegisterStatusNotifierItem"><arg type="s" direction="in"/></method><property name="IsStatusNotifierHostRegistered" type="b" access="read"/></interface></node>"#;
fn connect(address: &str) -> gio::DBusConnection {
    gio::DBusConnection::for_address_sync(
        address,
        gio::DBusConnectionFlags::AUTHENTICATION_CLIENT
            | gio::DBusConnectionFlags::MESSAGE_BUS_CONNECTION,
        None,
        gio::Cancellable::NONE,
    )
    .unwrap()
}
fn pump_until(check: impl Fn() -> bool) {
    let ctx = glib::MainContext::ref_thread_default();
    let end = Instant::now() + Duration::from_secs(5);
    while !check() {
        while ctx.pending() {
            ctx.iteration(false);
        }
        assert!(Instant::now() < end, "D-Bus exchange timed out");
        std::thread::sleep(Duration::from_millis(2));
    }
}
fn config() -> TrayConfig {
    TrayConfig {
        id: "fixture".into(),
        title: "Fixture".into(),
        width: 1,
        height: 1,
        rgba: vec![1, 2, 3, 4],
        menu: vec![MenuItem {
            id: 1,
            label: "Show".into(),
            enabled: true,
        }],
    }
}
#[test]
fn absent_restarted_watcher_and_real_menu_calls() {
    let address = std::env::var("REMAKELIVE_TEST_BUS_ADDRESS")
        .expect("set explicit isolated bus; never use the user session bus");
    let context = glib::MainContext::new();
    context.with_thread_default(|| exercise(&address)).unwrap();
}
fn exercise(address: &str) {
    let client = connect(address);
    let events = Arc::new(Mutex::new(vec![]));
    let sink = events.clone();
    let tray = Tray::on_address(address, config(), move |e| sink.lock().unwrap().push(e)).unwrap();
    assert!(!tray.is_available());
    let registrations = Arc::new(Mutex::new(vec![]));
    let host = Arc::new(AtomicBool::new(false));
    let fail_first = Arc::new(AtomicBool::new(true));
    let make_watcher = || {
        let fail_first = fail_first.clone();
        let host = host.clone();
        let watcher = connect(address);
        let record = registrations.clone();
        let node = gio::DBusNodeInfo::for_xml(WATCH_XML).unwrap();
        let reg = watcher
            .register_object(
                "/StatusNotifierWatcher",
                &node.lookup_interface(WATCHER).unwrap(),
                move |_, sender, _, _, method, args, reply| {
                    assert_eq!(method, "RegisterStatusNotifierItem");
                    assert_eq!(
                        args.get::<(String,)>(),
                        Some(("/StatusNotifierItem".into(),))
                    );
                    record.lock().unwrap().push(sender.to_owned());
                    if fail_first.swap(false, Ordering::AcqRel) {
                        reply
                            .return_dbus_error("org.freedesktop.DBus.Error.Failed", "initializing");
                    } else {
                        reply.return_value(None);
                    }
                },
                move |_, _, _, _, _| host.load(Ordering::Acquire).to_variant(),
                |_, _, _, _, _, _| false,
            )
            .unwrap();
        let reply = watcher
            .call_sync(
                Some("org.freedesktop.DBus"),
                "/org/freedesktop/DBus",
                "org.freedesktop.DBus",
                "RequestName",
                Some(&(WATCHER, 0u32).to_variant()),
                Some(VariantTy::new("(u)").unwrap()),
                gio::DBusCallFlags::NONE,
                2000,
                gio::Cancellable::NONE,
            )
            .unwrap();
        assert_eq!(reply.get::<(u32,)>(), Some((1,)));
        (watcher, reg)
    };
    let (watcher, reg) = make_watcher();
    pump_until(|| registrations.lock().unwrap().len() == 1);
    assert!(!tray.is_available());
    host.store(true, Ordering::Release);
    pump_until(|| tray.is_available());
    assert_eq!(registrations.lock().unwrap().len(), 2);
    host.store(false, Ordering::Release);
    pump_until(|| !tray.is_available());
    host.store(true, Ordering::Release);
    pump_until(|| tray.is_available());
    let dest = registrations.lock().unwrap().last().unwrap().clone();
    assert_ne!(dest, client.unique_name().unwrap().as_str());
    let delivered = Arc::new(AtomicReply::default());
    let response = delivered.clone();
    watcher.call(
        Some(&dest),
        "/StatusNotifierItem",
        "org.kde.StatusNotifierItem",
        "Activate",
        Some(&(1i32, 2i32).to_variant()),
        None,
        gio::DBusCallFlags::NONE,
        2000,
        gio::Cancellable::NONE,
        move |result| response.set(result),
    );
    pump_until(|| delivered.done());
    assert_eq!(*events.lock().unwrap(), vec![TrayEvent::Activate]);
    let layout = Arc::new(AtomicReply::default());
    let response = layout.clone();
    watcher.call(
        Some(&dest),
        "/MenuBar",
        "com.canonical.dbusmenu",
        "GetLayout",
        Some(&(0i32, -1i32, Vec::<String>::new()).to_variant()),
        None,
        gio::DBusCallFlags::NONE,
        2000,
        gio::Cancellable::NONE,
        move |r| response.set(r),
    );
    pump_until(|| layout.done());
    assert_eq!(layout.take().type_().as_str(), "(u(ia{sv}av))");
    watcher.unregister_object(reg).unwrap();
    watcher.close_sync(gio::Cancellable::NONE).unwrap();
    pump_until(|| !tray.is_available());
    let (watcher, reg) = make_watcher();
    pump_until(|| tray.is_available());
    assert_eq!(registrations.lock().unwrap().len(), 3);
    let dest = registrations.lock().unwrap().last().unwrap().clone();
    drop(tray);
    let owner = client
        .call_sync(
            Some("org.freedesktop.DBus"),
            "/org/freedesktop/DBus",
            "org.freedesktop.DBus",
            "NameHasOwner",
            Some(&(dest.as_str(),).to_variant()),
            Some(VariantTy::new("(b)").unwrap()),
            gio::DBusCallFlags::NONE,
            2000,
            gio::Cancellable::NONE,
        )
        .unwrap();
    assert_eq!(owner.get::<(bool,)>(), Some((false,)));
    assert!(!client.is_closed());
    watcher.unregister_object(reg).unwrap();
    watcher.close_sync(gio::Cancellable::NONE).unwrap();
    client.close_sync(gio::Cancellable::NONE).unwrap();
}
#[derive(Default)]
struct AtomicReply(Mutex<Option<Result<Variant, glib::Error>>>);
impl AtomicReply {
    fn set(&self, r: Result<Variant, glib::Error>) {
        *self.0.lock().unwrap() = Some(r);
    }
    fn done(&self) -> bool {
        self.0.lock().unwrap().is_some()
    }
    fn take(&self) -> Variant {
        self.0.lock().unwrap().take().unwrap().unwrap()
    }
}
