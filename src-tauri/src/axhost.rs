//! A small ActiveX container for a control built into Windows. Everything here must be called from the UI thread.
//!
//! The site deliberately offers no `IOleInPlaceSiteWindowless` or `IOleInPlaceSiteEx`. The container of atl.dll does,
//! and a control that runs without its own window inside the tab can draw somewhere else and leave the tab black.
use std::{ffi::c_void, mem::ManuallyDrop, sync::Once};
use windows::{
    Win32::{
        Foundation::*,
        Graphics::Gdi::*,
        System::{Com::*, LibraryLoader::*, Ole::*, Threading::GetCurrentThreadId, Variant::*},
        UI::{Input::KeyboardAndMouse::SetFocus, WindowsAndMessaging::*},
    },
    core::*,
};

pub struct Control {
    host: HWND,
    /// The control's own window, a child of `host`.
    inner: HWND,
    object: IOleObject,
    disp: IDispatch,
    events: Option<(IConnectionPoint, u32)>,
}
type Handler = Box<dyn Fn(i32, &[VARIANT])>;

/// A child object read from a property, such as AdvancedSettings9.
pub struct Object(IDispatch);

pub fn bstr(s: &str) -> VARIANT {
    VARIANT::from(BSTR::from(s))
}
pub fn int(v: &VARIANT) -> i32 {
    unsafe {
        let a = &v.Anonymous.Anonymous.Anonymous;
        match v.vt() {
            VT_I4 | VT_INT | VT_UI4 | VT_UINT | VT_ERROR => a.lVal,
            VT_I2 => a.iVal.into(),
            VT_BOOL => a.boolVal.as_bool().into(),
            _ => 0,
        }
    }
}
fn object(v: &VARIANT) -> Option<IDispatch> {
    unsafe {
        let a = &v.Anonymous.Anonymous.Anonymous;
        match v.vt() {
            VT_DISPATCH => (*a.pdispVal).clone(),
            VT_UNKNOWN => (*a.punkVal).as_ref()?.cast().ok(),
            _ => None,
        }
    }
}
pub fn string(v: &VARIANT) -> String {
    unsafe { if v.vt() == VT_BSTR { (*v.Anonymous.Anonymous).Anonymous.bstrVal.to_string() } else { String::new() } }
}

fn invoke(d: &IDispatch, name: &str, flags: DISPATCH_FLAGS, mut args: Vec<VARIANT>) -> Result<VARIANT> {
    let (wide, mut id) = (HSTRING::from(name), 0);
    unsafe { d.GetIDsOfNames(&GUID::zeroed(), &PCWSTR(wide.as_ptr()), 1, 0x400, &mut id)? };
    args.reverse(); // COM expects arguments in reverse order
    let mut put = DISPID_PROPERTYPUT;
    let is_put = flags == DISPATCH_PROPERTYPUT;
    let p = DISPPARAMS {
        rgvarg: args.as_mut_ptr(),
        rgdispidNamedArgs: if is_put { &mut put } else { std::ptr::null_mut() },
        cArgs: args.len() as u32,
        cNamedArgs: is_put as u32,
    };
    let (mut out, mut ex) = (VARIANT::default(), EXCEPINFO::default());
    unsafe { d.Invoke(id, &GUID::zeroed(), 0x400, flags, &p, Some(&mut out), Some(&mut ex), None) }
        .map_err(|e| Error::new(e.code(), format!("{name}: {}", e.message())))?;
    Ok(out)
}

pub trait Dispatch {
    fn dispatch(&self) -> &IDispatch;
    fn get(&self, name: &str) -> Result<VARIANT> {
        invoke(self.dispatch(), name, DISPATCH_PROPERTYGET, vec![])
    }
    fn put(&self, name: &str, v: impl Into<VARIANT>) -> Result<()> {
        invoke(self.dispatch(), name, DISPATCH_PROPERTYPUT, vec![v.into()]).map(|_| ())
    }
    fn call(&self, name: &str, args: Vec<VARIANT>) -> Result<VARIANT> {
        invoke(self.dispatch(), name, DISPATCH_METHOD | DISPATCH_PROPERTYGET, args)
    }
    fn child(&self, name: &str) -> Result<Object> {
        Ok(Object(object(&self.get(name)?).ok_or(E_NOINTERFACE)?))
    }
    fn int(&self, name: &str) -> Result<i32> {
        Ok(int(&self.get(name)?))
    }
}
impl Dispatch for Control {
    fn dispatch(&self) -> &IDispatch {
        &self.disp
    }
}
impl Dispatch for Object {
    fn dispatch(&self) -> &IDispatch {
        &self.0
    }
}

/// Event receiver. The COM table is written by hand because the control asks for the event dispinterface itself, not only IDispatch.
#[repr(C)]
struct Sink {
    vtbl: *const IDispatch_Vtbl,
    refs: std::sync::atomic::AtomicU32,
    iid: GUID,
    run: Handler,
}
impl Sink {
    unsafe extern "system" fn qi(this: *mut c_void, iid: *const GUID, out: *mut *mut c_void) -> HRESULT {
        unsafe {
            let s = &*(this as *const Sink);
            if *iid == s.iid || *iid == IUnknown::IID || *iid == IDispatch::IID {
                Self::add(this);
                *out = this;
                S_OK
            } else {
                *out = std::ptr::null_mut();
                E_NOINTERFACE
            }
        }
    }
    unsafe extern "system" fn add(this: *mut c_void) -> u32 {
        unsafe { (*(this as *const Sink)).refs.fetch_add(1, std::sync::atomic::Ordering::Relaxed) + 1 }
    }
    unsafe extern "system" fn release(this: *mut c_void) -> u32 {
        unsafe {
            let n = (*(this as *const Sink)).refs.fetch_sub(1, std::sync::atomic::Ordering::AcqRel) - 1;
            if n == 0 {
                drop(Box::from_raw(this as *mut Sink))
            }
            n
        }
    }
    unsafe extern "system" fn count(_: *mut c_void, n: *mut u32) -> HRESULT {
        unsafe { *n = 0 };
        S_OK
    }
    unsafe extern "system" fn info(_: *mut c_void, _: u32, _: u32, _: *mut *mut c_void) -> HRESULT {
        E_NOTIMPL
    }
    unsafe extern "system" fn ids(
        _: *mut c_void,
        _: *const GUID,
        _: *const PCWSTR,
        _: u32,
        _: u32,
        _: *mut i32,
    ) -> HRESULT {
        E_NOTIMPL
    }
    #[allow(clippy::too_many_arguments)]
    unsafe extern "system" fn invoke(
        this: *mut c_void,
        id: i32,
        _: *const GUID,
        _: u32,
        _: DISPATCH_FLAGS,
        p: *const DISPPARAMS,
        _: *mut VARIANT,
        _: *mut EXCEPINFO,
        _: *mut u32,
    ) -> HRESULT {
        unsafe {
            let args = p
                .as_ref()
                .filter(|p| !p.rgvarg.is_null())
                .map_or(&[][..], |p| std::slice::from_raw_parts(p.rgvarg, p.cArgs as usize));
            // A panic must not unwind into Windows code
            let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| ((*(this as *const Sink)).run)(id, args)));
            S_OK
        }
    }
    const VTBL: IDispatch_Vtbl = IDispatch_Vtbl {
        base__: IUnknown_Vtbl { QueryInterface: Self::qi, AddRef: Self::add, Release: Self::release },
        GetTypeInfoCount: Self::count,
        GetTypeInfo: Self::info,
        GetIDsOfNames: Self::ids,
        Invoke: Self::invoke,
    };
    fn create(iid: GUID, run: Handler) -> IUnknown {
        let b = Box::new(Sink { vtbl: &Self::VTBL, refs: 1.into(), iid, run });
        unsafe { IUnknown::from_raw(Box::into_raw(b) as *mut c_void) }
    }
}

/// The frame window as the control sees it. It has no menus, toolbars or status bar to share.
#[implement(IOleInPlaceFrame)]
struct Frame(HWND);
impl IOleWindow_Impl for Frame_Impl {
    fn GetWindow(&self) -> Result<HWND> {
        Ok(self.0)
    }
    fn ContextSensitiveHelp(&self, _: BOOL) -> Result<()> {
        Ok(())
    }
}
impl IOleInPlaceUIWindow_Impl for Frame_Impl {
    fn GetBorder(&self) -> Result<RECT> {
        Err(INPLACE_E_NOTOOLSPACE.into())
    }
    fn RequestBorderSpace(&self, _: *const RECT) -> Result<()> {
        Err(INPLACE_E_NOTOOLSPACE.into())
    }
    fn SetBorderSpace(&self, _: *const RECT) -> Result<()> {
        Ok(())
    }
    fn SetActiveObject(&self, _: Ref<IOleInPlaceActiveObject>, _: &PCWSTR) -> Result<()> {
        Ok(())
    }
}
impl IOleInPlaceFrame_Impl for Frame_Impl {
    fn InsertMenus(&self, _: HMENU, _: *mut OLEMENUGROUPWIDTHS) -> Result<()> {
        Ok(())
    }
    fn SetMenu(&self, _: HMENU, _: isize, _: HWND) -> Result<()> {
        Ok(())
    }
    fn RemoveMenus(&self, _: HMENU) -> Result<()> {
        Ok(())
    }
    fn SetStatusText(&self, _: &PCWSTR) -> Result<()> {
        Ok(())
    }
    fn EnableModeless(&self, _: BOOL) -> Result<()> {
        Ok(())
    }
    fn TranslateAccelerator(&self, _: *const MSG, _: u16) -> Result<()> {
        Err(S_FALSE.into())
    }
}

/// The place inside `host` that the control is given.
#[implement(IOleClientSite, IOleInPlaceSite, IOleControlSite, IDispatch)]
struct Site {
    host: HWND,
    frame: IOleInPlaceFrame,
}
impl IOleClientSite_Impl for Site_Impl {
    fn SaveObject(&self) -> Result<()> {
        Err(E_NOTIMPL.into())
    }
    fn GetMoniker(&self, _: &OLEGETMONIKER, _: &OLEWHICHMK) -> Result<IMoniker> {
        Err(E_NOTIMPL.into())
    }
    fn GetContainer(&self) -> Result<IOleContainer> {
        Err(E_NOINTERFACE.into())
    }
    fn ShowObject(&self) -> Result<()> {
        Ok(())
    }
    fn OnShowWindow(&self, _: BOOL) -> Result<()> {
        Ok(())
    }
    fn RequestNewObjectLayout(&self) -> Result<()> {
        Err(E_NOTIMPL.into())
    }
}
impl IOleWindow_Impl for Site_Impl {
    fn GetWindow(&self) -> Result<HWND> {
        Ok(self.host)
    }
    fn ContextSensitiveHelp(&self, _: BOOL) -> Result<()> {
        Err(E_NOTIMPL.into())
    }
}
impl IOleInPlaceSite_Impl for Site_Impl {
    fn CanInPlaceActivate(&self) -> Result<()> {
        Ok(())
    }
    fn OnInPlaceActivate(&self) -> Result<()> {
        Ok(())
    }
    fn OnUIActivate(&self) -> Result<()> {
        Ok(())
    }
    fn GetWindowContext(
        &self,
        frame: OutRef<IOleInPlaceFrame>,
        doc: OutRef<IOleInPlaceUIWindow>,
        pos: *mut RECT,
        clip: *mut RECT,
        info: *mut OLEINPLACEFRAMEINFO,
    ) -> Result<()> {
        frame.write(Some(self.frame.clone()))?;
        doc.write(None)?;
        let r = client(self.host);
        unsafe {
            if !pos.is_null() {
                *pos = r
            }
            if !clip.is_null() {
                *clip = r
            }
            if let Some(i) = info.as_mut() {
                i.fMDIApp = false.into();
                i.hwndFrame = GetAncestor(self.host, GA_ROOT);
                i.haccel = HACCEL::default();
                i.cAccelEntries = 0;
            }
        }
        Ok(())
    }
    fn Scroll(&self, _: &SIZE) -> Result<()> {
        Err(S_FALSE.into())
    }
    fn OnUIDeactivate(&self, _: BOOL) -> Result<()> {
        Ok(())
    }
    fn OnInPlaceDeactivate(&self) -> Result<()> {
        Ok(())
    }
    fn DiscardUndoState(&self) -> Result<()> {
        Ok(())
    }
    fn DeactivateAndUndo(&self) -> Result<()> {
        Ok(())
    }
    // The size always comes from the host window, never from the control
    fn OnPosRectChange(&self, _: *const RECT) -> Result<()> {
        Ok(())
    }
}
impl IOleControlSite_Impl for Site_Impl {
    fn OnControlInfoChanged(&self) -> Result<()> {
        Ok(())
    }
    fn LockInPlaceActive(&self, _: BOOL) -> Result<()> {
        Ok(())
    }
    fn GetExtendedControl(&self) -> Result<IDispatch> {
        Err(E_NOTIMPL.into())
    }
    fn TransformCoords(&self, _: *mut POINTL, _: *mut POINTF, _: &XFORMCOORDS) -> Result<()> {
        Err(E_NOTIMPL.into())
    }
    fn TranslateAccelerator(&self, _: *const MSG, _: KEYMODIFIERS) -> Result<()> {
        Err(S_FALSE.into())
    }
    fn OnFocus(&self, _: BOOL) -> Result<()> {
        Ok(())
    }
    fn ShowPropertyFrame(&self) -> Result<()> {
        Err(E_NOTIMPL.into())
    }
}
/// Ambient properties: only "this is a running program, not a form designer".
impl IDispatch_Impl for Site_Impl {
    fn GetTypeInfoCount(&self) -> Result<u32> {
        Ok(0)
    }
    fn GetTypeInfo(&self, _: u32, _: u32) -> Result<ITypeInfo> {
        Err(E_NOTIMPL.into())
    }
    fn GetIDsOfNames(&self, _: *const GUID, _: *const PCWSTR, _: u32, _: u32, _: *mut i32) -> Result<()> {
        Err(DISP_E_UNKNOWNNAME.into())
    }
    fn Invoke(
        &self,
        id: i32,
        _: *const GUID,
        _: u32,
        _: DISPATCH_FLAGS,
        _: *const DISPPARAMS,
        out: *mut VARIANT,
        _: *mut EXCEPINFO,
        _: *mut u32,
    ) -> Result<()> {
        let v = match id {
            -709 => true,         // user mode
            -710 | -711 => false, // UI dead, show grab handles
            _ => return Err(DISP_E_MEMBERNOTFOUND.into()),
        };
        if out.is_null() {
            return Err(E_POINTER.into());
        }
        unsafe { out.write(VARIANT::from(v)) };
        Ok(())
    }
}

fn client(h: HWND) -> RECT {
    let mut r = RECT::default();
    let _ = unsafe { GetClientRect(h, &mut r) };
    r
}
fn class_name(h: HWND) -> String {
    let mut b = [0u16; 80];
    let n = unsafe { GetClassNameW(h, &mut b) };
    String::from_utf16_lossy(&b[..n.max(0) as usize])
}

const CLASS: PCWSTR = w!("DevQNControlHost");
unsafe extern "system" fn host_proc(h: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    unsafe {
        match msg {
            WM_SETFOCUS => {
                if let Ok(c) = GetWindow(h, GW_CHILD) {
                    let _ = SetFocus(Some(c));
                }
                LRESULT(0)
            }
            _ => DefWindowProcW(h, msg, w, l),
        }
    }
}
fn host_window(parent: HWND, x: i32, y: i32, w: i32, h: i32) -> Result<HWND> {
    static ONCE: Once = Once::new();
    unsafe {
        let module = GetModuleHandleW(None)?.into();
        ONCE.call_once(|| {
            RegisterClassW(&WNDCLASSW {
                lpfnWndProc: Some(host_proc),
                hInstance: module,
                lpszClassName: CLASS,
                hbrBackground: HBRUSH(GetStockObject(BLACK_BRUSH).0),
                ..Default::default()
            });
        });
        CreateWindowExW(
            WINDOW_EX_STYLE(0),
            CLASS,
            w!(""),
            WS_CHILD | WS_VISIBLE | WS_CLIPCHILDREN | WS_CLIPSIBLINGS,
            x,
            y,
            w,
            h,
            Some(parent),
            None,
            Some(module),
            None,
        )
    }
}

/// Whether this thread shows a large window besides `root`. Message boxes do not count.
fn stray(root: HWND) -> bool {
    unsafe extern "system" fn look(h: HWND, p: LPARAM) -> BOOL {
        let mut r = RECT::default();
        unsafe {
            let (root, found) = &mut *(p.0 as *mut (HWND, bool));
            if h != *root
                && IsWindowVisible(h).as_bool()
                && GetWindowRect(h, &mut r).is_ok()
                && r.right - r.left > 300
                && r.bottom - r.top > 200
                && class_name(h) != "#32770"
            {
                *found = true
            }
        }
        true.into()
    }
    let mut state = (root, false);
    let _ = unsafe { EnumThreadWindows(GetCurrentThreadId(), Some(look), LPARAM(&raw mut state as isize)) };
    state.1
}

/// Why the control cannot be looked at.
#[derive(Debug, PartialEq)]
pub enum View {
    /// The control opened a window of its own outside the tab.
    Outside,
    /// Hidden, minimized or covered, so nothing can be said.
    Unknown,
}

/// Whether this CLSID is registered on the computer.
pub fn registered(clsid: &GUID) -> bool {
    unsafe {
        let mut p = PWSTR::null();
        windows::Win32::System::Ole::OleRegGetUserType(clsid, windows::Win32::System::Ole::USERCLASSTYPE_FULL)
            .map(|s| p = s)
            .is_ok()
            && {
                CoTaskMemFree(Some(p.0 as _));
                true
            }
    }
}

impl Control {
    /// Creates the control inside `parent`. Fails if the control does not end up with a window of its own in there.
    pub fn new(parent: HWND, clsid: &GUID, x: i32, y: i32, w: i32, h: i32) -> Result<Self> {
        let host = host_window(parent, x, y, w, h)?;
        let start = || unsafe {
            let object: IOleObject = CoCreateInstance(clsid, None, CLSCTX_INPROC_SERVER)?;
            let frame = Frame(GetAncestor(parent, GA_ROOT)).into();
            let site: IOleClientSite = Site { host, frame }.into();
            object.SetClientSite(&site)?;
            if let Ok(p) = object.cast::<IPersistStreamInit>() {
                let _ = p.InitNew();
            }
            let r = client(host);
            let show = object.DoVerb(OLEIVERB_INPLACEACTIVATE.0, std::ptr::null(), &site, 0, host, &r);
            let inner = show.and_then(|_| object.cast::<IOleInPlaceObject>()?.GetWindow());
            match inner {
                Ok(i) if IsChild(host, i).as_bool() => {
                    Ok(Self { host, inner: i, disp: object.cast()?, object, events: None })
                }
                r => {
                    let _ = object.Close(OLECLOSE_NOSAVE);
                    let _ = object.SetClientSite(None);
                    Err(r.err().unwrap_or_else(|| Error::new(E_FAIL, "the control has no window inside the tab")))
                }
            }
        };
        start().inspect_err(|_| unsafe {
            let _ = DestroyWindow(host);
        })
    }
    pub fn listen(&mut self, iid: GUID, run: impl Fn(i32, &[VARIANT]) + 'static) -> Result<()> {
        unsafe {
            let p = self.disp.cast::<IConnectionPointContainer>()?.FindConnectionPoint(&iid)?;
            let id = p.Advise(&Sink::create(iid, Box::new(run)))?;
            self.events = Some((p, id));
        }
        Ok(())
    }
    pub fn unknown(&self) -> &IDispatch {
        &self.disp
    }
    pub fn place(&self, x: i32, y: i32, w: i32, h: i32, show: bool) {
        unsafe {
            if !show {
                let _ = ShowWindow(self.host, SW_HIDE);
                return;
            }
            let _ = SetWindowPos(self.host, Some(HWND_TOP), x, y, w, h, SWP_NOACTIVATE | SWP_SHOWWINDOW);
            let r = client(self.host);
            if let Ok(o) = self.object.cast::<IOleInPlaceObject>() {
                let _ = o.SetObjectRects(&r, &r);
            }
            // Some versions ignore SetObjectRects when only the size of the container changed
            let own = client(self.inner);
            if (own.right, own.bottom) != (r.right, r.bottom) {
                let _ = SetWindowPos(self.inner, None, 0, 0, r.right, r.bottom, SWP_NOACTIVATE | SWP_NOZORDER);
            }
            let _ = RedrawWindow(Some(self.host), None, None, RDW_INVALIDATE | RDW_ALLCHILDREN);
        }
    }
    pub fn focus(&self) {
        unsafe {
            let _ = SetFocus(Some(self.inner));
        }
    }

    /// Where the control is on the screen, if the user can see it now. `capture` then tells what is there.
    pub fn spot(&self) -> std::result::Result<RECT, View> {
        unsafe {
            let mut r = RECT::default();
            let root = GetAncestor(self.host, GA_ROOT);
            if stray(root) {
                return Err(View::Outside);
            }
            if !IsWindowVisible(self.host).as_bool()
                || IsIconic(root).as_bool()
                || GetWindowRect(self.host, &mut r).is_err()
            {
                return Err(View::Unknown);
            }
            for (x, y) in [(2, 2), (1, 1), (3, 1), (1, 3), (3, 3)] {
                let p = POINT { x: r.left + (r.right - r.left) * x / 4, y: r.top + (r.bottom - r.top) * y / 4 };
                let h = WindowFromPoint(p);
                if h == self.host || IsChild(self.host, h).as_bool() {
                    continue;
                }
                // Another child of the main window, such as the web view, may have come to the front
                if GetAncestor(h, GA_ROOT) == root {
                    let flags = SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE;
                    let _ = SetWindowPos(self.host, Some(HWND_TOP), 0, 0, 0, 0, flags);
                }
                return Err(View::Unknown);
            }
            Ok(r)
        }
    }

    /// The windows around the control, for the log. Window titles are left out because they may name servers.
    pub fn windows(&self) -> String {
        unsafe extern "system" fn add(h: HWND, out: LPARAM) -> BOOL {
            let mut r = RECT::default();
            unsafe {
                let _ = GetWindowRect(h, &mut r);
                (*(out.0 as *mut Vec<String>)).push(format!(
                    "{} {}x{}{}",
                    class_name(h),
                    r.right - r.left,
                    r.bottom - r.top,
                    if IsWindowVisible(h).as_bool() { "" } else { " hidden" }
                ));
            }
            true.into()
        }
        let (mut inside, mut thread) = (Vec::<String>::new(), Vec::<String>::new());
        unsafe {
            let _ = EnumChildWindows(Some(self.host), Some(add), LPARAM(&raw mut inside as isize));
            let _ = EnumThreadWindows(GetCurrentThreadId(), Some(add), LPARAM(&raw mut thread as isize));
        }
        thread.retain(|t| !t.ends_with(" hidden"));
        format!("inside [{}], top level [{}]", inside.join(", "), thread.join(", "))
    }
}
impl Drop for Control {
    fn drop(&mut self) {
        unsafe {
            if let Some((p, id)) = self.events.take() {
                let _ = p.Unadvise(id);
            }
            if let Ok(o) = self.object.cast::<IOleInPlaceObject>() {
                let _ = o.InPlaceDeactivate();
            }
            let _ = self.object.Close(OLECLOSE_NOSAVE);
            let _ = self.object.SetClientSite(None);
            let _ = DestroyWindow(self.host);
        }
    }
}

/// Reads a part of the real screen back, which is what the user sees, and says how many percent are not black.
/// Copying from the screen waits for the next picture of the monitor, so this must not run on the UI thread.
pub fn capture(r: RECT) -> Option<u32> {
    let (w, h) = (r.right - r.left, r.bottom - r.top);
    if w <= 0 || h <= 0 {
        return None;
    }
    let mut px = vec![0u32; w as usize * h as usize];
    let mut info = BITMAPINFO::default();
    info.bmiHeader = BITMAPINFOHEADER {
        biSize: size_of::<BITMAPINFOHEADER>() as u32,
        biWidth: w,
        biHeight: -h,
        biPlanes: 1,
        biBitCount: 32,
        ..Default::default()
    };
    let lines = unsafe {
        let screen = GetDC(None);
        let (dc, bmp) = (CreateCompatibleDC(Some(screen)), CreateCompatibleBitmap(screen, w, h));
        let old = SelectObject(dc, bmp.into());
        let ok = BitBlt(dc, 0, 0, w, h, Some(screen), r.left, r.top, SRCCOPY).is_ok();
        SelectObject(dc, old);
        let n = if ok {
            GetDIBits(dc, bmp, 0, h as u32, Some(px.as_mut_ptr().cast()), &mut info, DIB_RGB_COLORS)
        } else {
            0
        };
        let _ = DeleteObject(bmp.into());
        let _ = DeleteDC(dc);
        ReleaseDC(None, screen);
        n
    };
    // Compression can turn black into nearly black
    let lit = px.iter().filter(|p| p.to_le_bytes()[..3].iter().any(|c| *c > 12)).count();
    (lines == h).then(|| (lit * 100 / px.len()) as u32)
}

/// Sets an extended property (IMsRdpExtendedSettings), which IDispatch does not expose.
pub fn put_extended(d: &IDispatch, name: &str, v: VARIANT) -> Result<()> {
    const IID: GUID = GUID::from_u128(0x302D8188_0052_4807_806A_362B628F9AC5);
    type Put = unsafe extern "system" fn(*mut c_void, ManuallyDrop<BSTR>, *const VARIANT) -> HRESULT;
    unsafe {
        let mut p = std::ptr::null_mut();
        d.query(&IID, &mut p).ok()?;
        let u = IUnknown::from_raw(p);
        let vt = *(p as *const *const *const c_void);
        let put: Put = std::mem::transmute(*vt.add(3)); // after the 3 IUnknown functions
        let mut n = ManuallyDrop::new(BSTR::from(name));
        let r = put(u.as_raw(), std::ptr::read(&n), &v);
        ManuallyDrop::drop(&mut n);
        r.ok()
    }
}
