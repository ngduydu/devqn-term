//! Every key goes to the server while its screen has the focus, also the ones that Windows keeps for itself, such as
//! the Windows key, Alt+Tab and Ctrl+Esc. A web page never sees those, so a keyboard hook takes them first.
//! Ctrl+Alt+Del and Win+L cannot be taken by any program.
use crate::rdp::Input;
use std::collections::HashMap;

/// A key event as Windows reports it.
#[derive(Clone, Copy, Default)]
pub struct Key {
    pub vk: u16,
    pub scan: u32,
    pub extended: bool,
    pub up: bool,
}

/// What to do with a key event.
#[derive(Debug, Default, PartialEq)]
pub struct Plan {
    pub send: Option<Input>,
    /// Keep it away from this computer.
    pub take: bool,
    /// Ctrl+Alt+Enter: change to full screen or back.
    pub full: bool,
}

const LEFT_CTRL: u16 = 0x1D;
const RIGHT_CTRL: u16 = 0xE01D;
const LEFT_ALT: u16 = 0x38;
const RIGHT_ALT: u16 = 0xE038;
const ENTER: u16 = 0x1C;
const END: u16 = 0xE04F;
const DELETE: u16 = 0xE053;

/// Remembers which keys the server believes to be down.
#[derive(Default)]
pub struct Keys {
    /// The key that was pressed and the one that was sent for it. None: used by the app itself.
    held: HashMap<u16, Option<u16>>,
    /// First half of a character outside the basic plane.
    high: Option<u16>,
}

impl Keys {
    pub fn plan(&mut self, k: Key) -> Plan {
        // Programs that type characters, such as Vietnamese keyboards, send the character itself
        if k.vk == 0xE7 {
            if k.up {
                return Plan { take: true, ..Default::default() };
            }
            let unit = k.scan as u16;
            if (0xD800..0xDC00).contains(&unit) {
                self.high = Some(unit);
                return Plan { take: true, ..Default::default() };
            }
            let pair = if (0xDC00..0xE000).contains(&unit) { self.high } else { None };
            let c = char::decode_utf16(pair.into_iter().chain([unit])).next().and_then(Result::ok);
            return Plan { send: c.map(|c| Input::Text { c }), take: true, full: false };
        }
        // Volume and media keys stay here. Windows adds a false Ctrl (0x21D) before AltGr; the server adds its own
        if matches!(k.vk, 0 | 0x13 | 0x5F | 0xA6..=0xB7) || k.scan == 0 || k.scan > 0xFF {
            return Plan::default();
        }
        let code = match k.vk {
            // Windows calls these two extended, but keyboards and servers do not
            0x90 => 0x45,
            0xA1 => 0x36,
            // Programs that press this key often leave out that it is extended
            0x5B | 0x5C => 0xE000 | k.vk,
            _ => k.scan as u16 | if k.extended { 0xE000 } else { 0 },
        };
        // Shift, Ctrl, Alt and the lock keys also go on to this computer: its own state must stay right, because
        // Vietnamese keyboards ask for it
        let take = !matches!(k.vk, 0x10..=0x12 | 0x14 | 0x90 | 0x91 | 0xA0..=0xA5);
        if k.up {
            return match self.held.remove(&code) {
                Some(Some(sent)) => Plan { send: Some(Input::Key { code: sent, down: false }), take, full: false },
                Some(None) => Plan { take: true, ..Default::default() },
                // It went down before the screen had the focus
                None => Plan::default(),
            };
        }
        let down = |a, b| self.held.contains_key(&a) || self.held.contains_key(&b);
        let both = down(LEFT_CTRL, RIGHT_CTRL) && down(LEFT_ALT, RIGHT_ALT);
        if both && code == ENTER {
            let first = self.held.insert(code, None).is_none();
            return Plan { send: None, take: true, full: first };
        }
        let sent = if both && code == END { DELETE } else { code };
        self.held.insert(code, Some(sent));
        Plan { send: Some(Input::Key { code: sent, down: true }), take, full: false }
    }
    /// Forgets all keys. True if some were down.
    pub fn clear(&mut self) -> bool {
        self.high = None;
        !std::mem::take(&mut self.held).is_empty()
    }
}

#[cfg(windows)]
pub use hook::Hook;
#[cfg(windows)]
mod hook {
    use super::{Key, Keys};
    use crate::rdp::{Input, Session};
    use std::{cell::RefCell, sync::mpsc};
    use windows::Win32::{
        Foundation::{LPARAM, LRESULT, WPARAM},
        System::Threading::GetCurrentThreadId,
        UI::{
            Input::KeyboardAndMouse::{
                GetKeyState, MAPVK_VK_TO_VSC_EX, MapVirtualKeyW, VK_CAPITAL, VK_NUMLOCK, VK_SCROLL,
            },
            WindowsAndMessaging::{
                CallNextHookEx, GetForegroundWindow, GetMessageW, KBDLLHOOKSTRUCT, LLKHF_EXTENDED, LLKHF_UP, MSG,
                PostThreadMessageW, SetWindowsHookExW, UnhookWindowsHookEx, WH_KEYBOARD_LL, WM_KEYUP, WM_QUIT,
                WM_SYSKEYUP,
            },
        },
    };

    struct Target {
        window: isize,
        session: Session,
        keys: Keys,
        full: Box<dyn Fn()>,
    }
    thread_local! { static TARGET: RefCell<Option<Target>> = const { RefCell::new(None) }; }

    /// Sends the keyboard to a session while `window` is in front, until dropped.
    pub struct Hook(u32);
    impl Hook {
        /// `full` is called for Ctrl+Alt+Enter.
        pub fn start(window: isize, session: Session, full: impl Fn() + Send + 'static) -> Option<Self> {
            // SAFETY: no preconditions
            let on = |k: i32| unsafe { GetKeyState(k) } & 1 != 0;
            session.input(vec![Input::Locks {
                scroll: on(VK_SCROLL.0.into()),
                num: on(VK_NUMLOCK.0.into()),
                caps: on(VK_CAPITAL.0.into()),
            }]);
            let (tx, rx) = mpsc::channel();
            // Windows calls the hook on the thread that made it. A thread of its own always answers in time, also
            // while the window is busy; Windows removes slow hooks
            std::thread::Builder::new()
                .name("keyboard".into())
                .spawn(move || {
                    TARGET.set(Some(Target { window, session, keys: Keys::default(), full: Box::new(full) }));
                    // SAFETY: `each` matches the type of hook, and the hook is removed before the thread ends
                    unsafe {
                        let hook = SetWindowsHookExW(WH_KEYBOARD_LL, Some(each), None, 0);
                        let mut m = MSG::default();
                        let _ = tx.send(hook.is_ok().then(|| GetCurrentThreadId()));
                        if let Ok(hook) = hook {
                            while GetMessageW(&mut m, None, 0, 0).0 > 0 {}
                            let _ = UnhookWindowsHookEx(hook);
                        }
                    }
                    TARGET.with_borrow_mut(|t| t.as_mut().map(release));
                })
                .ok()?;
            rx.recv().ok()?.map(Self)
        }
    }
    impl Drop for Hook {
        fn drop(&mut self) {
            // SAFETY: at worst the thread is gone already
            let _ = unsafe { PostThreadMessageW(self.0, WM_QUIT, WPARAM(0), LPARAM(0)) };
        }
    }
    fn release(t: &mut Target) {
        if t.keys.clear() {
            t.session.input(vec![Input::Release]);
        }
    }

    unsafe extern "system" fn each(code: i32, w: WPARAM, l: LPARAM) -> LRESULT {
        // Vietnamese keyboards are hooks too. Ask them first: a key that they replace must not go to the server
        // SAFETY: passes on what Windows gave
        let next = unsafe { CallNextHookEx(None, code, w, l) };
        if code != 0 || next.0 != 0 {
            return next;
        }
        // SAFETY: for code 0, Windows passes a valid structure
        let k = unsafe { *(l.0 as *const KBDLLHOOKSTRUCT) };
        let taken = TARGET.with_borrow_mut(|t| {
            let Some(t) = t else { return false };
            // SAFETY: no preconditions
            if unsafe { GetForegroundWindow() }.0 as isize != t.window {
                release(t);
                return false;
            }
            let up = k.flags.contains(LLKHF_UP) || matches!(w.0 as u32, WM_KEYUP | WM_SYSKEYUP);
            let (mut scan, mut extended) = (k.scanCode, k.flags.contains(LLKHF_EXTENDED));
            if scan == 0 {
                // Typed by a program that only gave the meaning of the key
                // SAFETY: no preconditions
                let v = unsafe { MapVirtualKeyW(k.vkCode, MAPVK_VK_TO_VSC_EX) };
                (scan, extended) = (v & 0xFF, extended || v & 0xFF00 == 0xE000);
            }
            let p = t.keys.plan(Key { vk: k.vkCode as u16, scan, extended, up });
            if p.full {
                (t.full)()
            }
            match p.send {
                // If it cannot be sent, the page gets it and tries again
                Some(i) => t.session.input(vec![i]) && p.take,
                None => p.take,
            }
        });
        if taken { LRESULT(1) } else { next }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(keys: &mut Keys, vk: u16, scan: u32, extended: bool, up: bool) -> Plan {
        keys.plan(Key { vk, scan, extended, up })
    }
    fn sent(code: u16, down: bool, take: bool) -> Plan {
        Plan { send: Some(Input::Key { code, down }), take, full: false }
    }

    #[test]
    fn system_keys_go_to_the_server_only() {
        let mut k = Keys::default();
        // Win+E
        assert_eq!(key(&mut k, 0x5B, 0x5B, true, false), sent(0xE05B, true, true));
        assert_eq!(key(&mut k, 0x45, 0x12, false, false), sent(0x12, true, true));
        assert_eq!(key(&mut k, 0x45, 0x12, false, true), sent(0x12, false, true));
        assert_eq!(key(&mut k, 0x5B, 0x5B, true, true), sent(0xE05B, false, true));
        // Alt+Tab: Alt may stay visible here, Tab must not
        assert_eq!(key(&mut k, 0xA4, 0x38, false, false), sent(0x38, true, false));
        assert_eq!(key(&mut k, 0x09, 0x0F, false, false), sent(0x0F, true, true));
        assert!(k.clear() && !k.clear());
        // The false Ctrl of AltGr, a media key, and a key that went down elsewhere
        for p in [
            key(&mut k, 0xA2, 0x21D, false, false),
            key(&mut k, 0xAF, 0x30, true, false),
            key(&mut k, 0x41, 0x1E, false, true),
        ] {
            assert_eq!(p, Plan::default())
        }
        // Num Lock and the right Shift, which Windows calls extended
        assert_eq!(key(&mut k, 0x90, 0x45, true, false), sent(0x45, true, false));
        assert_eq!(key(&mut k, 0xA1, 0x36, true, false), sent(0x36, true, false));
    }
    #[test]
    fn shortcuts_of_the_app() {
        let mut k = Keys::default();
        key(&mut k, 0xA2, 0x1D, false, false);
        key(&mut k, 0xA4, 0x38, false, false);
        assert_eq!(key(&mut k, 0x23, 0x4F, true, false), sent(DELETE, true, true));
        assert_eq!(key(&mut k, 0x23, 0x4F, true, true), sent(DELETE, false, true));
        assert_eq!(key(&mut k, 0x0D, 0x1C, false, false), Plan { send: None, take: true, full: true });
        assert_eq!(key(&mut k, 0x0D, 0x1C, false, false), Plan { send: None, take: true, full: false });
        assert_eq!(key(&mut k, 0x0D, 0x1C, false, true), Plan { send: None, take: true, full: false });
    }
    #[test]
    fn typed_characters() {
        let mut k = Keys::default();
        let text = |c| Plan { send: Some(Input::Text { c }), take: true, full: false };
        assert_eq!(key(&mut k, 0xE7, 'ế' as u32, false, false), text('ế'));
        assert_eq!(key(&mut k, 0xE7, 'ế' as u32, false, true), Plan { send: None, take: true, full: false });
        assert_eq!(key(&mut k, 0xE7, 0xD83D, false, false).send, None);
        assert_eq!(key(&mut k, 0xE7, 0xDE00, false, false), text('😀'));
    }
}
