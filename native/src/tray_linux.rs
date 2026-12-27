//! Minimal Linux StatusNotifierItem and flat DBusMenu on the existing GIO ABI.
//! The caller pumps the owning GLib main context and handles activation events.
use super::{MenuItem, TrayConfig, TrayEvent};
use gio::prelude::*;
use glib::variant::ObjectPath;
use glib::{Variant, VariantTy};
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

const WATCHER: &str = "org.kde.StatusNotifierWatcher";
const ITEM: &str = "org.kde.StatusNotifierItem";
const MENU: &str = "com.canonical.dbusmenu";
const ITEM_PATH: &str = "/StatusNotifierItem";
const MENU_PATH: &str = "/MenuBar";
const XML: &str = r#"<node>
<interface name="org.kde.StatusNotifierItem">
<method name="Activate"><arg type="i" direction="in"/><arg type="i" direction="in"/></method>
<method name="SecondaryActivate"><arg type="i" direction="in"/><arg type="i" direction="in"/></method>
<method name="ContextMenu"><arg type="i" direction="in"/><arg type="i" direction="in"/></method>
<method name="Scroll"><arg type="i" direction="in"/><arg type="s" direction="in"/></method>
<property name="Category" type="s" access="read"/><property name="Id" type="s" access="read"/>
<property name="Title" type="s" access="read"/><property name="Status" type="s" access="read"/>
<property name="WindowId" type="i" access="read"/><property name="IconName" type="s" access="read"/>
<property name="IconPixmap" type="a(iiay)" access="read"/><property name="OverlayIconName" type="s" access="read"/>
<property name="OverlayIconPixmap" type="a(iiay)" access="read"/><property name="AttentionIconName" type="s" access="read"/>
<property name="AttentionIconPixmap" type="a(iiay)" access="read"/><property name="AttentionMovieName" type="s" access="read"/>
<property name="ToolTip" type="(sa(iiay)ss)" access="read"/><property name="ItemIsMenu" type="b" access="read"/>
<property name="Menu" type="o" access="read"/><property name="IconThemePath" type="s" access="read"/>
</interface>
<interface name="com.canonical.dbusmenu">
<property name="Version" type="u" access="read"/><property name="TextDirection" type="s" access="read"/>
<property name="Status" type="s" access="read"/><property name="IconThemePath" type="as" access="read"/>
<method name="GetLayout"><arg type="i" direction="in"/><arg type="i" direction="in"/><arg type="as" direction="in"/><arg type="u" direction="out"/><arg type="(ia{sv}av)" direction="out"/></method>
<method name="GetGroupProperties"><arg type="ai" direction="in"/><arg type="as" direction="in"/><arg type="a(ia{sv})" direction="out"/></method>
<method name="GetProperty"><arg type="i" direction="in"/><arg type="s" direction="in"/><arg type="v" direction="out"/></method>
<method name="Event"><arg type="i" direction="in"/><arg type="s" direction="in"/><arg type="v" direction="in"/><arg type="u" direction="in"/></method>
<method name="EventGroup"><arg type="a(isvu)" direction="in"/><arg type="ai" direction="out"/></method>
<method name="AboutToShow"><arg type="i" direction="in"/><arg type="b" direction="out"/></method>
<method name="AboutToShowGroup"><arg type="ai" direction="in"/><arg type="ai" direction="out"/><arg type="ai" direction="out"/></method>
</interface></node>"#;

#[derive(Clone)]
struct Model {
    id: String,
    title: String,
    pixmap: Vec<(i32, i32, Vec<u8>)>,
    menu: Vec<MenuItem>,
}
type Props = BTreeMap<String, Variant>;
impl Model {
    fn new(config: TrayConfig) -> Result<Self, &'static str> {
        super::validate(&config)?;
        let argb = config
            .rgba
            .as_chunks::<4>()
            .0
            .iter()
            .flat_map(|p| [p[3], p[0], p[1], p[2]])
            .collect();
        Ok(Self {
            id: config.id,
            title: config.title,
            pixmap: vec![(config.width as i32, config.height as i32, argb)],
            menu: config.menu,
        })
    }
    fn item_property(&self, name: &str) -> Variant {
        match name {
            "Category" => "ApplicationStatus".to_variant(),
            "Id" => self.id.to_variant(),
            "Title" => self.title.to_variant(),
            "Status" => "Active".to_variant(),
            "WindowId" => 0i32.to_variant(),
            "IconPixmap" => self.pixmap.to_variant(),
            "OverlayIconPixmap" | "AttentionIconPixmap" => {
                Vec::<(i32, i32, Vec<u8>)>::new().to_variant()
            }
            "ToolTip" => (
                String::new(),
                self.pixmap.clone(),
                self.title.clone(),
                String::new(),
            )
                .to_variant(),
            "ItemIsMenu" => false.to_variant(),
            "Menu" => ObjectPath::try_from(MENU_PATH)
                .expect("static object path")
                .to_variant(),
            _ => "".to_variant(),
        }
    }
    fn props(&self, id: i32, requested: &[String]) -> Option<Props> {
        let mut p = Props::new();
        if id == 0 {
            p.insert("children-display".into(), "submenu".to_variant());
        } else {
            let m = self.menu.iter().find(|m| m.id == id)?;
            p.insert("label".into(), m.label.to_variant());
            p.insert("enabled".into(), m.enabled.to_variant());
            p.insert("visible".into(), true.to_variant());
        }
        if !requested.is_empty() {
            p.retain(|k, _| requested.contains(k));
        }
        Some(p)
    }
    fn layout(&self, id: i32, depth: i32, requested: &[String]) -> Option<Variant> {
        let props = self.props(id, requested)?;
        let children: Vec<Variant> = if id == 0 && depth != 0 {
            self.menu
                .iter()
                .filter_map(|m| self.layout(m.id, 0, requested))
                .collect()
        } else {
            vec![]
        };
        Some((id, props, children).to_variant())
    }
    fn click(&self, id: i32, event: &str) -> Option<TrayEvent> {
        self.menu
            .iter()
            .any(|m| m.id == id && m.enabled)
            .then_some(TrayEvent::Menu(id))
            .filter(|_| event == "clicked")
    }
}
fn bounded_args(args: &Variant) -> bool {
    // Bound application-level decoding even if the underlying bus permits larger messages.
    args.size() <= 16 * 1024
}
fn menu_method(
    model: &Model,
    method: &str,
    args: &Variant,
    emit: &(impl Fn(TrayEvent) + ?Sized),
) -> Option<Variant> {
    if !bounded_args(args) {
        return None;
    }
    match method {
        "GetLayout" => {
            let (id, depth, props) = args.get::<(i32, i32, Vec<String>)>()?;
            let layout = model.layout(id, depth, &props)?;
            Some(Variant::tuple_from_iter([1u32.to_variant(), layout]))
        }
        "GetGroupProperties" => {
            let (ids, props) = args.get::<(Vec<i32>, Vec<String>)>()?;
            let ids = if ids.is_empty() {
                std::iter::once(0)
                    .chain(model.menu.iter().map(|m| m.id))
                    .collect()
            } else {
                ids
            };
            Some(
                (ids.into_iter()
                    .take(33)
                    .filter_map(|id| Some((id, model.props(id, &props)?)))
                    .collect::<Vec<_>>(),)
                    .to_variant(),
            )
        }
        "GetProperty" => {
            let (id, name) = args.get::<(i32, String)>()?;
            Some((model.props(id, &[])?.remove(&name)?,).to_variant())
        }
        "Event" => {
            let (id, event, _, _) = args.get::<(i32, String, Variant, u32)>()?;
            if let Some(event) = model.click(id, &event) {
                emit(event);
            }
            Some(().to_variant())
        }
        "EventGroup" => {
            if args.n_children() != 1 || args.child_value(0).n_children() > 32 {
                return None;
            }
            let events = args.get::<(Vec<(i32, String, Variant, u32)>,)>()?.0;
            if events.len() > 32 {
                return None;
            }
            let mut unknown = vec![];
            for (id, event, _, _) in events {
                if let Some(event) = model.click(id, &event) {
                    emit(event);
                } else if model.props(id, &[]).is_none() {
                    unknown.push(id);
                }
            }
            Some((unknown,).to_variant())
        }
        "AboutToShow" => {
            model.props(args.get::<(i32,)>()?.0, &[])?;
            Some((false,).to_variant())
        }
        "AboutToShowGroup" => {
            let ids = args.get::<(Vec<i32>,)>()?.0;
            Some(
                (
                    Vec::<i32>::new(),
                    ids.into_iter()
                        .take(33)
                        .filter(|id| model.props(*id, &[]).is_none())
                        .collect::<Vec<_>>(),
                )
                    .to_variant(),
            )
        }
        _ => None,
    }
}

#[derive(Default)]
struct WatchState {
    owner: Option<String>,
    epoch: u64,
    registered: bool,
    host: bool,
    probing: bool,
    registering: bool,
}
impl WatchState {
    fn reset(&mut self, owner: Option<String>) {
        self.epoch = self.epoch.wrapping_add(1);
        self.owner = owner;
        self.registered = false;
        self.host = false;
        self.probing = false;
        self.registering = false;
    }
}
fn probe_host(
    conn: &gio::DBusConnection,
    state: &Arc<Mutex<WatchState>>,
    cancel: &gio::Cancellable,
) {
    let (owner, epoch) = {
        let mut s = state.lock().expect("watcher state");
        if s.probing || !s.registered {
            return;
        }
        let Some(owner) = s.owner.clone() else { return };
        s.probing = true;
        (owner, s.epoch)
    };
    let state = state.clone();
    conn.call(
        Some(&owner),
        "/StatusNotifierWatcher",
        "org.freedesktop.DBus.Properties",
        "Get",
        Some(&(WATCHER, "IsStatusNotifierHostRegistered").to_variant()),
        Some(VariantTy::new("(v)").expect("static reply type")),
        gio::DBusCallFlags::NONE,
        2000,
        Some(cancel),
        move |result| {
            let mut s = state.lock().expect("watcher state");
            if s.epoch != epoch {
                return;
            }
            s.probing = false;
            s.host = result
                .ok()
                .and_then(|v| v.get::<(Variant,)>())
                .and_then(|v| v.0.get::<bool>())
                .unwrap_or(false);
        },
    );
}

fn register_or_probe(
    conn: &gio::DBusConnection,
    state: &Arc<Mutex<WatchState>>,
    cancel: &gio::Cancellable,
) {
    let (owner, epoch) = {
        let mut s = state.lock().expect("watcher state");
        if s.registered {
            drop(s);
            probe_host(conn, state, cancel);
            return;
        }
        if s.registering || cancel.is_cancelled() {
            return;
        }
        let Some(owner) = s.owner.clone() else { return };
        s.registering = true;
        (owner, s.epoch)
    };
    let state = state.clone();
    let reply_conn = conn.clone();
    let reply_cancel = cancel.clone();
    conn.call(
        Some(&owner),
        "/StatusNotifierWatcher",
        WATCHER,
        "RegisterStatusNotifierItem",
        Some(&(ITEM_PATH,).to_variant()),
        Some(VariantTy::UNIT),
        gio::DBusCallFlags::NONE,
        2000,
        Some(cancel),
        move |result| {
            {
                let mut s = state.lock().expect("watcher state");
                if s.epoch != epoch {
                    return;
                }
                s.registering = false;
                s.registered = result.is_ok();
            }
            probe_host(&reply_conn, &state, &reply_cancel);
        },
    );
}

/// Owns registered objects and watches the session's tray service. Must be created
/// and dropped on the GLib context that owns the host UI. No native tray is usable
/// until the watcher acknowledges registration; keep the normal window accessible.
pub struct Tray {
    connection: gio::DBusConnection,
    item: Option<gio::RegistrationId>,
    menu: Option<gio::RegistrationId>,
    watcher: Option<Box<dyn FnOnce()>>,
    state: Arc<Mutex<WatchState>>,
    probe: Option<glib::Source>,
    cancel: gio::Cancellable,
}
impl Tray {
    pub fn new(
        config: TrayConfig,
        emit: impl Fn(TrayEvent) + Send + Sync + 'static,
    ) -> Result<Self, Box<dyn std::error::Error>> {
        let address =
            gio::dbus_address_get_for_bus_sync(gio::BusType::Session, gio::Cancellable::NONE)?;
        Self::on_address(&address, config, emit)
    }
    /// A dedicated connection owns the registration until the tray drops.
    /// Explicit bus address injection permits isolated protocol tests.
    pub fn on_address(
        address: &str,
        config: TrayConfig,
        emit: impl Fn(TrayEvent) + Send + Sync + 'static,
    ) -> Result<Self, Box<dyn std::error::Error>> {
        let model = Arc::new(Model::new(config)?);
        let connection = gio::DBusConnection::for_address_sync(
            address,
            gio::DBusConnectionFlags::AUTHENTICATION_CLIENT
                | gio::DBusConnectionFlags::MESSAGE_BUS_CONNECTION,
            None,
            gio::Cancellable::NONE,
        )?;
        connection.set_exit_on_close(false);
        let emit = Arc::new(emit);
        let node = gio::DBusNodeInfo::for_xml(XML)?;
        let state = Arc::new(Mutex::new(WatchState::default()));
        let cancel = gio::Cancellable::new();
        let mut tray = Self {
            connection,
            item: None,
            menu: None,
            watcher: None,
            state,
            probe: None,
            cancel,
        };
        let item_model = model.clone();
        let item_emit = emit.clone();
        tray.item = Some(
            tray.connection.register_object(
                ITEM_PATH,
                &node
                    .lookup_interface(ITEM)
                    .ok_or("missing item interface")?,
                move |_, _, _, _, method, args, reply| match method {
                    "Activate" | "SecondaryActivate" if args.get::<(i32, i32)>().is_some() => {
                        item_emit(TrayEvent::Activate);
                        reply.return_value(None);
                    }
                    "ContextMenu" | "Scroll" => reply.return_value(None),
                    _ => reply.return_dbus_error(
                        "org.freedesktop.DBus.Error.InvalidArgs",
                        "Invalid tray method",
                    ),
                },
                move |_, _, _, _, property| item_model.item_property(property),
                |_, _, _, _, _, _| false,
            )?,
        );
        tray.menu = Some(
            tray.connection.register_object(
                MENU_PATH,
                &node
                    .lookup_interface(MENU)
                    .ok_or("missing menu interface")?,
                move |_, _, _, _, method, args, reply| match menu_method(
                    &model, method, &args, &*emit,
                ) {
                    Some(value) => reply.return_value(Some(&value)),
                    None => reply.return_dbus_error(
                        "org.freedesktop.DBus.Error.InvalidArgs",
                        "Invalid menu method",
                    ),
                },
                |_, _, _, _, property| match property {
                    "Version" => 3u32.to_variant(),
                    "TextDirection" => "ltr".to_variant(),
                    "Status" => "normal".to_variant(),
                    _ => Vec::<String>::new().to_variant(),
                },
                |_, _, _, _, _, _| false,
            )?,
        );
        let state = tray.state.clone();
        let cancel = tray.cancel.clone();
        let lost = state.clone();
        let watcher = gio::bus_watch_name_on_connection(
            &tray.connection,
            WATCHER,
            gio::BusNameWatcherFlags::NONE,
            move |conn, _, unique| {
                state
                    .lock()
                    .expect("watcher state")
                    .reset(Some(unique.into()));
                register_or_probe(&conn, &state, &cancel);
            },
            move |_, _| lost.lock().expect("watcher state").reset(None),
        );
        tray.watcher = Some(Box::new(move || gio::bus_unwatch_name(watcher)));
        // Some watchers do not emit a host-unregistered signal. Refresh the
        // property periodically so a disappearing panel cannot strand the window.
        let conn = tray.connection.clone();
        let state = tray.state.clone();
        let cancel = tray.cancel.clone();
        let context = glib::MainContext::ref_thread_default();
        let callback_context = context.clone();
        let source = glib::timeout_source_new(
            std::time::Duration::from_secs(1),
            Some("remakelive-tray-probe"),
            glib::Priority::DEFAULT,
            move || {
                // The async D-Bus call binds to the thread-default context.
                // During a dispatch GLib does not implicitly push it.
                let _ = callback_context
                    .with_thread_default(|| register_or_probe(&conn, &state, &cancel));
                glib::ControlFlow::Continue
            },
        );
        source.attach(Some(&context));
        tray.probe = Some(source);
        Ok(tray)
    }
    pub fn is_available(&self) -> bool {
        let state = self.state.lock().expect("watcher state");
        state.registered && state.host && !self.connection.is_closed()
    }
}
impl Drop for Tray {
    fn drop(&mut self) {
        self.cancel.cancel();
        self.state.lock().expect("watcher state").reset(None);
        if let Some(source) = self.probe.take() {
            source.destroy();
        }
        if let Some(w) = self.watcher.take() {
            w();
        }
        if let Some(id) = self.menu.take() {
            let _ = self.connection.unregister_object(id);
        }
        if let Some(id) = self.item.take() {
            let _ = self.connection.unregister_object(id);
        }
        // The watcher removes our unique sender when this dedicated connection leaves.
        let _ = self.connection.close_sync(gio::Cancellable::NONE);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn model() -> Model {
        Model::new(TrayConfig {
            id: "test".into(),
            title: "Test".into(),
            width: 1,
            height: 1,
            rgba: vec![1, 2, 3, 4],
            menu: vec![
                MenuItem {
                    id: 1,
                    label: "Show".into(),
                    enabled: true,
                },
                MenuItem {
                    id: 2,
                    label: "Quit".into(),
                    enabled: false,
                },
            ],
        })
        .unwrap()
    }
    #[test]
    fn menu_wire_signatures_and_disabled_actions() {
        let m = model();
        let events = Mutex::new(vec![]);
        let emit = |e| events.lock().unwrap().push(e);
        let args = (0i32, -1i32, Vec::<String>::new()).to_variant();
        let layout = menu_method(&m, "GetLayout", &args, &emit).unwrap();
        assert_eq!(layout.type_().as_str(), "(u(ia{sv}av))");
        assert_eq!(m.item_property("IconPixmap").type_().as_str(), "a(iiay)");
        assert_eq!(m.pixmap[0].2, [4, 1, 2, 3]);
        assert_eq!(m.item_property("Menu").type_().as_str(), "o");
        let args = (vec![
            (1i32, "clicked".to_owned(), 0i32.to_variant(), 0u32),
            (2, "clicked".into(), 0i32.to_variant(), 0),
            (5, "clicked".into(), 0i32.to_variant(), 0),
        ],)
            .to_variant();
        let reply = menu_method(&m, "EventGroup", &args, &emit).unwrap();
        assert_eq!(reply.get::<(Vec<i32>,)>(), Some((vec![5],)));
        assert_eq!(*events.lock().unwrap(), vec![TrayEvent::Menu(1)]);
    }
    #[test]
    fn layout_respects_depth_and_property_filter() {
        let m = model();
        let val = m.layout(0, 0, &["label".into()]).unwrap();
        let (id, props, children) = val.get::<(i32, Props, Vec<Variant>)>().unwrap();
        assert_eq!(id, 0);
        assert!(props.is_empty() && children.is_empty());
        assert!(m.layout(99, 0, &[]).is_none());
    }
}
