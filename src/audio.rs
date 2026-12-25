//! Per-process mute through the Windows volume mixer (WASAPI sessions).
use std::{ffi::c_void, ptr::null_mut};
use windows_sys::{core::GUID, Win32::System::Com::*};

type P = *mut c_void;

const ENUMERATOR: GUID = GUID::from_u128(0xBCDE0395_E52F_467C_8E3D_C4579291692E);
const I_ENUMERATOR: GUID = GUID::from_u128(0xA95664D2_9614_4F35_A746_DE8DB63617E6);
const I_MANAGER2: GUID = GUID::from_u128(0x77AA99A0_1BD6_484F_8BC7_2C654C9A9B6F);
const I_CONTROL2: GUID = GUID::from_u128(0xBFB7FF88_7239_4FC9_8FA2_07C950BE9C6D);
const I_VOLUME: GUID = GUID::from_u128(0x87CE5498_68D6_44E5_9215_6DA47EF883D8);

/// Owned COM pointer; released on drop.
struct Com(P);
impl Drop for Com {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe { std::mem::transmute::<P, extern "system" fn(P) -> u32>(slot(self.0, 2))(self.0) };
        }
    }
}
unsafe fn slot(p: P, i: usize) -> P {
    *(*(p as *const *const P)).add(i)
}
/// Calls vtable entry `$i`, passing `$a` arguments.
macro_rules! vcall {
    ($o:expr, $i:expr, ($($t:ty),*), $($a:expr),*) => {
        std::mem::transmute::<P, unsafe extern "system" fn(P $(, $t)*) -> i32>(slot($o.0, $i))($o.0 $(, $a)*)
    };
}
unsafe fn query(o: &Com, iid: &GUID) -> Option<Com> {
    let mut p = null_mut();
    (vcall!(o, 0, (*const GUID, *mut P), iid, &mut p) >= 0).then_some(Com(p))
}

/// Returns true once the process had an audio session and its mute state was set.
pub fn set_mute(pid: u32, mute: bool) -> bool {
    unsafe { try_mute(pid, mute).unwrap_or(false) }
}

unsafe fn try_mute(pid: u32, mute: bool) -> Option<bool> {
    let mut p = null_mut();
    if CoCreateInstance(&ENUMERATOR, null_mut(), CLSCTX_ALL, &I_ENUMERATOR, &mut p) < 0 {
        return None;
    }
    let en = Com(p);
    let mut p = null_mut();
    if vcall!(en, 4, (i32, i32, *mut P), 0, 0, &mut p) < 0 {
        return None;
    }
    let dev = Com(p);
    let mut p = null_mut();
    if vcall!(dev, 3, (*const GUID, u32, P, *mut P), &I_MANAGER2, CLSCTX_ALL, null_mut(), &mut p) < 0 {
        return None;
    }
    let mgr = Com(p);
    let mut p = null_mut();
    if vcall!(mgr, 5, (*mut P), &mut p) < 0 {
        return None;
    }
    let list = Com(p);
    let mut n = 0i32;
    vcall!(list, 3, (*mut i32), &mut n);
    let mut hit = false;
    for i in 0..n {
        let mut p = null_mut();
        if vcall!(list, 4, (i32, *mut P), i, &mut p) < 0 {
            continue;
        }
        let s = Com(p);
        let Some(c2) = query(&s, &I_CONTROL2) else { continue };
        let mut owner = 0u32;
        vcall!(c2, 14, (*mut u32), &mut owner);
        if owner == pid {
            if let Some(v) = query(&s, &I_VOLUME) {
                hit |= vcall!(v, 5, (i32, *const GUID), mute as i32, std::ptr::null()) >= 0;
            }
        }
    }
    Some(hit)
}

/// The notification sound, played without waiting for it. `wait` is for the test.
pub fn chime(wait: bool) -> bool {
    use windows_sys::Win32::Media::Audio::*;
    static SOUND: &[u8] = include_bytes!("../assets/notify.wav");
    unsafe { PlaySoundW(SOUND.as_ptr() as _, std::ptr::null_mut(), SND_MEMORY | SND_NODEFAULT | if wait { SND_SYNC } else { SND_ASYNC }) != 0 }
}

#[cfg(test)]
mod tests {
    /// Makes a noise.
    #[test]
    #[ignore]
    fn plays() {
        let t = std::time::Instant::now();
        assert!(super::chime(true));
        assert!(t.elapsed().as_secs_f32() > 1.0);
    }
}
