//! Hosts a built-in Windows ActiveX control through the AtlAxWin window class of atl.dll.
//! Everything here must be called from the UI thread.
use std::{cell::RefCell, ffi::c_void, mem::ManuallyDrop};
use windows::{
    Win32::{
        Foundation::*,
        Graphics::Gdi::*,
        System::{Com::*, LibraryLoader::*, Ole::DISPID_PROPERTYPUT, Variant::*},
        UI::{Input::KeyboardAndMouse::SetFocus, WindowsAndMessaging::*},
    },
    core::*,
};

pub struct Control {
    host: HWND,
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

type AxInit = unsafe extern "system" fn() -> BOOL;
type AxGet = unsafe extern "system" fn(HWND, *mut *mut c_void) -> HRESULT;
thread_local! { static ATL: RefCell<Option<AxGet>> = const { RefCell::new(None) }; }

fn atl() -> Result<AxGet> {
    if let Some(f) = ATL.with_borrow(|a| *a) {
        return Ok(f);
    }
    unsafe {
        let m = LoadLibraryExW(w!("atl.dll"), None, LOAD_LIBRARY_SEARCH_SYSTEM32)?;
        let (Some(i), Some(g)) = (GetProcAddress(m, s!("AtlAxWinInit")), GetProcAddress(m, s!("AtlAxGetControl")))
        else {
            return Err(Error::from_thread());
        };
        if !std::mem::transmute::<_, AxInit>(i)().as_bool() {
            return Err(Error::from_thread());
        }
        let g: AxGet = std::mem::transmute(g);
        ATL.with_borrow_mut(|a| *a = Some(g));
        Ok(g)
    }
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
    pub fn new(parent: HWND, clsid: &GUID, w: i32, h: i32) -> Result<Self> {
        let get = atl()?;
        unsafe {
            let name = HSTRING::from(format!("{{{clsid:?}}}"));
            let host = CreateWindowExW(
                WINDOW_EX_STYLE(0),
                w!("AtlAxWin"),
                &name,
                WS_CHILD | WS_CLIPCHILDREN | WS_CLIPSIBLINGS,
                0,
                0,
                w,
                h,
                Some(parent),
                None,
                Some(GetModuleHandleW(None)?.into()),
                None,
            )?;
            let mut raw = std::ptr::null_mut();
            let r = get(host, &mut raw);
            if r.is_err() || raw.is_null() {
                let _ = DestroyWindow(host);
                return Err(Error::new(if r.is_err() { r } else { E_FAIL }, "could not create the control"));
            }
            match IUnknown::from_raw(raw).cast::<IDispatch>() {
                Ok(disp) => Ok(Self { host, disp, events: None }),
                Err(e) => {
                    let _ = DestroyWindow(host);
                    Err(e)
                }
            }
        }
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
            let _ = InvalidateRect(Some(self.host), None, false);
        }
    }
    pub fn focus(&self) {
        unsafe {
            let _ = SetFocus(Some(self.host));
        }
    }
}
impl Drop for Control {
    fn drop(&mut self) {
        unsafe {
            if let Some((p, id)) = self.events.take() {
                let _ = p.Unadvise(id);
            }
            let _ = DestroyWindow(self.host);
        }
    }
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
