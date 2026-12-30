//! xdg-open inside an AppImage cannot see the user's default browser.
//! Wait for the portal response so a short-lived launcher stays connected.
use anyhow::{Context, Result, ensure};
use gio::glib::{self, variant::ToVariant};
use std::{cell::Cell, collections::HashMap, rc::Rc, time::Duration};

pub(super) fn run() -> Result<()> {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    let Some(url) = args
        .first()
        .and_then(|s| s.to_str())
        .filter(|u| args.len() == 1 && aurora_appd::sni_gate::web_url(u))
    else {
        // Local files and other handlers retain the sandbox's normal behavior.
        use std::os::unix::process::CommandExt;
        return Err(std::process::Command::new("/usr/bin/xdg-open")
            .args(args)
            .exec()
            .into());
    };
    const SERVICE: &str = "org.freedesktop.portal.Desktop";
    const PATH: &str = "/org/freedesktop/portal/desktop";
    let bus = gio::bus_get_sync(gio::BusType::Session, gio::Cancellable::NONE)?;
    let sender = bus.unique_name().context("missing D-Bus name")?;
    let sender = sender.trim_start_matches(':').replace('.', "_");
    let token = "aurora_web";
    let request = format!("{PATH}/request/{sender}/{token}");
    let main = glib::MainLoop::new(None, false);
    let success = Rc::new(Cell::new(false));
    let _subscription = bus.subscribe_to_signal(
        Some(SERVICE),
        Some("org.freedesktop.portal.Request"),
        Some("Response"),
        Some(&request),
        None,
        gio::DBusSignalFlags::NONE,
        {
            let main = main.clone();
            let success = success.clone();
            move |signal| {
                success.set(signal.parameters.child_value(0).get::<u32>() == Some(0));
                main.quit();
            }
        },
    );
    let mut options = HashMap::from([("handle_token", token.to_variant())]);
    // The request handle only correlates the reply. An existing browser
    // needs a separate Wayland token to activate its minimized surface.
    if let Some(value) = activation::token() {
        options.insert("activation_token", value.to_variant());
    }
    let reply = bus.call_sync(
        Some(SERVICE),
        PATH,
        "org.freedesktop.portal.OpenURI",
        "OpenURI",
        Some(&("", url, options).to_variant()),
        Some(glib::VariantTy::new("(o)")?),
        gio::DBusCallFlags::NONE,
        10000,
        gio::Cancellable::NONE,
    )?;
    ensure!(
        reply.child_value(0).str() == Some(request.as_str()),
        "unexpected portal response path"
    );
    glib::timeout_add_local_once(Duration::from_secs(60), {
        let main = main.clone();
        move || main.quit()
    });
    main.run();
    ensure!(success.get(), "web link was not opened");
    Ok(())
}

mod activation {
    use wayland_client::{
        Connection, Dispatch, QueueHandle, delegate_noop,
        globals::{GlobalListContents, registry_queue_init},
        protocol::wl_registry,
    };
    use wayland_protocols::xdg::activation::v1::client::{
        xdg_activation_token_v1::{Event, XdgActivationTokenV1},
        xdg_activation_v1::XdgActivationV1,
    };

    struct Token(Option<String>);
    delegate_noop!(Token: ignore XdgActivationV1);
    impl Dispatch<wl_registry::WlRegistry, GlobalListContents> for Token {
        fn event(
            _: &mut Self,
            _: &wl_registry::WlRegistry,
            _: wl_registry::Event,
            _: &GlobalListContents,
            _: &Connection,
            _: &QueueHandle<Self>,
        ) {
        }
    }
    impl Dispatch<XdgActivationTokenV1, ()> for Token {
        fn event(
            state: &mut Self,
            proxy: &XdgActivationTokenV1,
            event: Event,
            _: &(),
            _: &Connection,
            _: &QueueHandle<Self>,
        ) {
            if let Event::Done { token } = event {
                state.0 = Some(token);
                proxy.destroy();
            }
        }
    }
    pub(super) fn token() -> Option<String> {
        if let Ok(token) = std::env::var("XDG_ACTIVATION_TOKEN")
            && !token.is_empty()
        {
            return Some(token);
        }
        let conn = Connection::connect_to_env().ok()?;
        let (globals, mut queue) = registry_queue_init::<Token>(&conn).ok()?;
        let qh = queue.handle();
        let activation: XdgActivationV1 = globals.bind(&qh, 1..=1, ()).ok()?;
        let request = activation.get_activation_token(&qh, ());
        request.commit();
        let mut state = Token(None);
        queue.roundtrip(&mut state).ok()?;
        state.0
    }
}
