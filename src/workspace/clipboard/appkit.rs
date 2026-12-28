//! Load AppKit only for an explicit image request. Keep the framework loaded:
//! Objective-C classes remain registered for the lifetime of the process.
use nix::libc::{c_char, c_void, dlopen, dlsym, RTLD_LOCAL, RTLD_NOW};
use std::{ffi::CStr, ptr::NonNull, sync::OnceLock};

type Id = *mut c_void;
type Lookup = unsafe extern "C" fn(*const c_char) -> Id;
type Send = unsafe extern "C" fn(Id, Id) -> Id;
type SendArg = unsafe extern "C" fn(Id, Id, Id) -> Id;
type Length = unsafe extern "C" fn(Id, Id) -> usize;
type Push = unsafe extern "C" fn() -> Id;
type Pop = unsafe extern "C" fn(Id);
const UNAVAILABLE: &str = "image: AppKit を利用できません。PNG ファイルを指定してください";

struct Api {
    class: Lookup,
    selector: Lookup,
    send: Send,
    send_arg: SendArg,
    length: Length,
    push: Push,
    pop: Pop,
}

fn load() -> Result<Api, &'static str> {
    // SAFETY: fixed system path. dlsym on this handle also searches its
    // dependencies (libobjc). Never call a missing symbol or unload the handle.
    unsafe {
        let handle = dlopen(
            c"/System/Library/Frameworks/AppKit.framework/AppKit".as_ptr(),
            RTLD_LOCAL | RTLD_NOW,
        );
        if handle.is_null() {
            return Err(UNAVAILABLE);
        }
        let symbol = |name: &CStr| NonNull::new(dlsym(handle, name.as_ptr())).ok_or(UNAVAILABLE);
        macro_rules! bind {
            ($name:expr, $ty:ty) => {
                std::mem::transmute::<Id, $ty>(symbol($name)?.as_ptr())
            };
        }
        Ok(Api {
            class: bind!(c"objc_getClass", Lookup),
            selector: bind!(c"sel_registerName", Lookup),
            send: bind!(c"objc_msgSend", Send),
            send_arg: bind!(c"objc_msgSend", SendArg),
            length: bind!(c"objc_msgSend", Length),
            push: bind!(c"objc_autoreleasePoolPush", Push),
            pop: bind!(c"objc_autoreleasePoolPop", Pop),
        })
    }
}

struct Pool(Id, Pop);
impl Drop for Pool {
    fn drop(&mut self) {
        // SAFETY: one pop on the same thread for the corresponding push.
        unsafe { (self.1)(self.0) }
    }
}

/// SAFETY: a supplied object must be a live NSPasteboard until we return.
pub(super) unsafe fn capture(board: Option<Id>) -> Result<Vec<u8>, String> {
    static API: OnceLock<Result<Api, &'static str>> = OnceLock::new();
    let api = API.get_or_init(load).as_ref().map_err(|s| s.to_string())?;
    // SAFETY: use the exact Objective-C method ABI for each selector. Only
    // object/pointer and NSUInteger returns are used. Copy NSData before pop.
    unsafe {
        let _pool = Pool((api.push)(), api.pop);
        let sel = |name: &CStr| (api.selector)(name.as_ptr());
        let board = board.unwrap_or_else(|| {
            (api.send)(
                (api.class)(c"NSPasteboard".as_ptr()),
                sel(c"generalPasteboard"),
            )
        });
        let png = (api.send_arg)(
            (api.class)(c"NSString".as_ptr()),
            sel(c"stringWithUTF8String:"),
            c"public.png".as_ptr().cast_mut().cast(),
        );
        if board.is_null() || png.is_null() {
            return Err(UNAVAILABLE.into());
        }
        let data = (api.send_arg)(board, sel(c"dataForType:"), png);
        if data.is_null() {
            return Err(
                "image: クリップボードに PNG がありません。PNG ファイルを指定してください".into(),
            );
        }
        let n = (api.length)(data, sel(c"length"));
        if n > super::super::MAX_BYTES {
            return Err(super::super::TOO_LARGE.into());
        }
        let bytes = (api.send)(data, sel(c"bytes"));
        if bytes.is_null() || n == 0 {
            return Err("image: PNG が空です".into());
        }
        Ok(std::slice::from_raw_parts(bytes.cast::<u8>(), n).to_vec())
    }
}
