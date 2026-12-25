//! RDP through the control built into Windows (mstscax.dll), the same engine as mstsc.
//! The control is a child window on top of the web view, so the interface reports its position and when to hide it.
use crate::{
    axhost::{Control, Dispatch, bstr, int, put_extended, registered, string},
    rdp::Event,
    store::Opt,
};
use std::{cell::RefCell, collections::HashMap, rc::Rc};
use tauri::{AppHandle, Manager};
use windows::{
    Win32::Foundation::HWND,
    core::{GUID, Result},
};

// MsRdpClient NotSafeForScripting, newest first
const CLASSES: [u128; 4] = [
    0x8B918B82_7985_4C24_89DF_C33AD2BBFBCD,
    0xA3BC03A0_041D_42E3_AD22_882B7865C9C5,
    0x54D38BF7_B1EF_4479_9674_1BD6EA465258,
    0x7CACBD7B_0D99_468F_AC33_22E495C0AFE5,
];
const EVENTS: GUID = GUID::from_u128(0x336D5562_EFA8_482E_8CB3_C5C0FC7A7DB6);

#[derive(Clone, Copy, Default, serde::Deserialize)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
    pub scale: u32,
}

pub struct Options {
    pub host: String,
    pub port: u16,
    pub user: String,
    pub password: String,
    pub opt: Opt,
}

// Rc: events can arrive while we are calling into the control, so no RefCell borrow is held during calls
thread_local! { static LIVE: RefCell<HashMap<String, Rc<Control>>> = RefCell::default(); }
fn live(tab: &str) -> Option<Rc<Control>> {
    LIVE.with_borrow(|m| m.get(tab).cloned())
}

fn class() -> Option<GUID> {
    CLASSES.iter().map(|c| GUID::from_u128(*c)).find(registered)
}
pub fn available() -> bool {
    class().is_some()
}

pub fn open(
    app: &AppHandle,
    tab: &str,
    o: Options,
    r: Rect,
    events: impl Fn(Event) + 'static,
) -> std::result::Result<(), String> {
    let id = class().ok_or(t!("This Windows has no Remote Desktop control."))?;
    let parent =
        app.get_webview_window("main").and_then(|w| w.hwnd().ok()).ok_or(t!("The main window was not found."))?;
    let run = || -> Result<()> {
        let mut c = Control::new(HWND(parent.0 as _), &id, r.width.max(200), r.height.max(200))?;
        let t = tab.to_string();
        c.listen(EVENTS, move |id, args| match id {
            2 => events(Event::Connected),
            3 => {
                if let Some(c) = live(&t) {
                    fit(&c, r)
                }
                events(Event::Connected)
            }
            4 => events(Event::Closed(reason(&t, args.first().map_or(0, int)))),
            8 | 9 => events(Event::FullScreen), // Ctrl+Alt+Break
            10 => events(Event::Closed(t!("Remote Desktop error: {0}", args.first().map_or(0, int)))),
            _ => {}
        })?;
        setup(&c, &o, r)?;
        c.place(r.x, r.y, r.width, r.height, true);
        c.call("Connect", vec![])?;
        c.focus();
        LIVE.with_borrow_mut(|m| m.insert(tab.into(), Rc::new(c)));
        Ok(())
    };
    run().map_err(|e| t!("Could not start Remote Desktop: {0}", e))
}

fn setup(c: &Control, o: &Options, r: Rect) -> Result<()> {
    c.put("Server", bstr(&o.host))?;
    let (domain, user) = o.user.split_once('\\').unwrap_or(("", &o.user));
    if !domain.is_empty() {
        c.put("Domain", bstr(domain))?
    }
    if !user.is_empty() {
        c.put("UserName", bstr(user))?
    }
    c.put("DesktopWidth", (r.width.clamp(200, 8192)) & !1)?;
    c.put("DesktopHeight", (r.height.clamp(200, 8192)) & !1)?;
    let a = ["AdvancedSettings9", "AdvancedSettings8", "AdvancedSettings7"]
        .iter()
        .find_map(|n| c.child(n).ok())
        .map_or_else(|| c.child("AdvancedSettings2"), Ok)?;
    a.put("RDPPort", i32::from(o.port))?;
    if !o.password.is_empty() {
        a.put("ClearTextPassword", bstr(&o.password))?
    }
    // Everything below is optional: older Windows versions may lack some of it
    let _ = c.put("ColorDepth", 32);
    let _ = a.put("EnableCredSspSupport", true);
    let _ = a.put("AuthenticationLevel", 2); // ask when the server cannot be verified
    let _ = a.put("NegotiateSecurityLayer", true);
    let _ = a.put("SmartSizing", true);
    let _ = a.put("RedirectClipboard", true);
    let _ = a.put("RedirectDrives", o.opt.drives);
    let _ = a.put("RedirectPrinters", o.opt.printers);
    let _ = a.put("ConnectToAdministerServer", o.opt.admin);
    let _ = a.put("EnableAutoReconnect", true);
    let _ = a.put("MaxReconnectAttempts", 20);
    let _ = a.put("GrabFocusOnConnect", false);
    // The control's own full screen is a separate window that leaves an empty tab behind, so the app does it instead
    let _ = a.put("ContainerHandledFullScreen", 1);
    let _ = c.put("FullScreen", false);
    let _ = a.put("NetworkConnectionType", 7); // detect the network speed
    let _ = a.put("keepAliveInterval", 60_000);
    if let Ok(s) = c.child("SecuredSettings3").or_else(|_| c.child("SecuredSettings2")) {
        let _ = s.put("KeyboardHookMode", 1); // Alt+Tab and the Windows key go to the remote computer while it has focus
        let _ = s.put("AudioRedirectionMode", if o.opt.mute { 2 } else { 0 });
    }
    let _ = put_extended(c.unknown(), "DesktopScaleFactor", r.scale.clamp(100, 500).into());
    let _ = put_extended(c.unknown(), "DeviceScaleFactor", 100u32.into());
    Ok(())
}

fn fit(c: &Control, r: Rect) {
    let (w, h) = ((r.width.clamp(200, 8192) & !1) as u32, (r.height.clamp(200, 8192) & !1) as u32);
    // Old servers cannot change resolution; SmartSizing still scales the picture
    let _ = c.call(
        "UpdateSessionDisplaySettings",
        vec![w.into(), h.into(), w.into(), h.into(), 0u32.into(), r.scale.clamp(100, 500).into(), 100u32.into()],
    );
}

fn reason(tab: &str, code: i32) -> String {
    match code {
        1 | 2 => return t!("The session has ended."),
        2055 | 2567 | 2823 | 3335 => return t!("Sign-in refused: check the user name, password and domain."),
        516 | 260 | 2308 => return t!("Could not connect. Check the address, port, VPN and Remote Desktop."),
        _ => {}
    }
    let text = live(tab)
        .and_then(|c| {
            let ext = c.int("ExtendedDisconnectReason").unwrap_or(0);
            c.call("GetErrorDescription", vec![code.into(), ext.into()]).ok()
        })
        .map(|v| string(&v))
        .unwrap_or_default();
    t!("{0} (code {1})", if text.trim().is_empty() { t!("Disconnected.") } else { text.trim().into() }, code)
}

pub fn place(tab: &str, r: Rect, show: bool, resize: bool) {
    if let Some(c) = live(tab) {
        c.place(r.x, r.y, r.width, r.height, show);
        if show && resize {
            fit(&c, r)
        }
    }
}
pub fn focus(tab: &str) {
    if let Some(c) = live(tab) {
        c.focus()
    }
}
pub fn close(tab: &str) {
    let c = LIVE.with_borrow_mut(|m| m.remove(tab));
    if let Some(c) = c {
        if c.int("Connected").unwrap_or(0) != 0 {
            let _ = c.call("Disconnect", vec![]);
        }
    }
}
