//! Which game controllers are connected, and under which DirectInput ids an older game knows them.

/// A connected game controller.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Controller {
    /// Its buttons are those of an Xbox controller (Windows drives it through XInput).
    pub xinput: bool,
    /// DirectInput instance ids Windows gave this model, as text (`6f1d2b61-...`).
    pub guids: Vec<String>,
}

/// Empty where the system has no DirectInput.
#[cfg(not(windows))]
pub fn controllers() -> Vec<Controller> {
    Vec::new()
}

#[cfg(windows)]
pub fn controllers() -> Vec<Controller> {
    win::devices().into_iter().map(|(vendor, product, xinput)| Controller { xinput, guids: win::guids(vendor, product) }).collect()
}

/// Text of a GUID as it lies in memory.
#[cfg(any(windows, test))]
fn guid_text(b: &[u8; 16]) -> String {
    let hex = |order: &[usize]| order.iter().map(|i| format!("{:02x}", b[*i])).collect::<String>();
    [hex(&[3, 2, 1, 0]), hex(&[5, 4]), hex(&[7, 6]), hex(&[8, 9]), hex(&[10, 11, 12, 13, 14, 15])].join("-")
}

#[cfg(windows)]
mod win {
    use std::ffi::c_void;
    use std::ptr::null_mut;

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct RawDevice {
        handle: *mut c_void,
        kind: u32,
    }

    #[link(name = "user32")]
    unsafe extern "system" {
        fn GetRawInputDeviceList(list: *mut RawDevice, count: *mut u32, size: u32) -> u32;
        fn GetRawInputDeviceInfoW(device: *mut c_void, what: u32, data: *mut c_void, size: *mut u32) -> u32;
    }
    #[link(name = "advapi32")]
    unsafe extern "system" {
        fn RegGetValueW(root: isize, key: *const u16, value: *const u16, flags: u32, kind: *mut u32, data: *mut c_void, bytes: *mut u32) -> i32;
    }

    const HID: u32 = 2;
    const DEVICE_NAME: u32 = 0x2000_0007;
    const DEVICE_INFO: u32 = 0x2000_000b;

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain([0]).collect()
    }

    /// Vendor, product and "driven through XInput" of every connected joystick and gamepad.
    pub fn devices() -> Vec<(u32, u32, bool)> {
        let size = size_of::<RawDevice>() as u32;
        let mut count = 0;
        // SAFETY: without a list the call only writes the count.
        unsafe { GetRawInputDeviceList(null_mut(), &mut count, size) };
        let mut list = vec![RawDevice { handle: null_mut(), kind: 0 }; count as usize];
        // SAFETY: `count` is the length of `list`.
        let n = unsafe { GetRawInputDeviceList(list.as_mut_ptr(), &mut count, size) };
        if n == u32::MAX {
            return Vec::new();
        }
        list.iter().take(n as usize).filter(|d| d.kind == HID).filter_map(|d| device(d.handle)).collect()
    }

    fn device(handle: *mut c_void) -> Option<(u32, u32, bool)> {
        // RID_DEVICE_INFO: size, kind, vendor, product, version, usage page and usage as u16, the rest of the union.
        let mut info = [32u32, 0, 0, 0, 0, 0, 0, 0];
        let mut bytes = 32;
        // SAFETY: `info` has the 32 bytes named in `bytes` and in its first field.
        let got = unsafe { GetRawInputDeviceInfoW(handle, DEVICE_INFO, info.as_mut_ptr().cast(), &mut bytes) };
        let (page, usage) = (info[5] & 0xffff, info[5] >> 16);
        if got == u32::MAX || got == 0 || page != 1 || !matches!(usage, 4 | 5) {
            return None;
        }
        let mut name = [0u16; 512];
        let mut chars = name.len() as u32;
        // SAFETY: for the name the size counts characters; it is the length of `name`.
        let got = unsafe { GetRawInputDeviceInfoW(handle, DEVICE_NAME, name.as_mut_ptr().cast(), &mut chars) };
        let name = String::from_utf16_lossy(&name[..if got == u32::MAX { 0 } else { (got as usize).min(name.len()) }]);
        // Windows marks the HID side of an XInput device this way ("XInput and DirectInput" in its documentation).
        Some((info[2], info[3], name.to_ascii_uppercase().contains("IG_")))
    }

    pub fn guids(vendor: u32, product: u32) -> Vec<String> {
        const CURRENT_USER: isize = 0x8000_0001_u32 as i32 as isize;
        const RRF_RT_REG_BINARY: u32 = 8;
        let value = wide("GUID");
        (0..16)
            .filter_map(|n| {
                let key = wide(&format!(
                    r"System\CurrentControlSet\Control\MediaProperties\PrivateProperties\DirectInput\VID_{vendor:04X}&PID_{product:04X}\Calibration\{n}"
                ));
                let mut guid = [0u8; 16];
                let mut bytes = 16;
                // SAFETY: NUL-terminated names; `bytes` is the size of `guid`.
                let rc = unsafe { RegGetValueW(CURRENT_USER, key.as_ptr(), value.as_ptr(), RRF_RT_REG_BINARY, null_mut(), guid.as_mut_ptr().cast(), &mut bytes) };
                (rc == 0 && bytes == 16).then(|| super::guid_text(&guid))
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_guid_reads_as_the_game_writes_it() {
        let system_keyboard = [0x61, 0x2b, 0x1d, 0x6f, 0xa0, 0xd5, 0xcf, 0x11, 0xbf, 0xc7, 0x44, 0x45, 0x53, 0x54, 0, 0];
        assert_eq!(super::guid_text(&system_keyboard), "6f1d2b61-d5a0-11cf-bfc7-444553540000");
        // Nothing to compare with on a build machine; it must only come back.
        super::controllers();
    }
}
