//! Connected gamepads (`InputDevice.getDeviceIds`), polled about once a second: plugging and unplugging need no
//! Java listener.

use jni::JavaVM;
use jni::objects::{JIntArray, JString, JValue};
use winit::platform::android::activity::AndroidApp;

use super::gamepad::is_gamepad_device;

/// Ids and names of the connected gamepads and joysticks (virtual devices left out).
pub fn list(app: &AndroidApp) -> Result<Vec<(i32, String)>, String> {
    // SAFETY: as in intent.rs, the VM pointer stays valid while `app` lives.
    let vm = unsafe { JavaVM::from_raw(app.vm_as_ptr().cast()) }.map_err(|e| e.to_string())?;
    let mut env = vm.attach_current_thread_permanently().map_err(|e| e.to_string())?;
    let r = env.with_local_frame(64, |env| -> Result<Vec<(i32, String)>, jni::errors::Error> {
        const DEV: &str = "android/view/InputDevice";
        let ids = JIntArray::from(env.call_static_method(DEV, "getDeviceIds", "()[I", &[])?.l()?);
        let mut buf = vec![0i32; env.get_array_length(&ids)? as usize];
        env.get_int_array_region(&ids, 0, &mut buf)?;
        let mut out = Vec::new();
        for id in buf {
            let dev = env.call_static_method(DEV, "getDevice", "(I)Landroid/view/InputDevice;", &[JValue::Int(id)])?.l()?;
            if dev.is_null() {
                continue;
            }
            let sources = env.call_method(&dev, "getSources", "()I", &[])?.i()? as u32;
            if env.call_method(&dev, "isVirtual", "()Z", &[])?.z()? || !is_gamepad_device(sources) {
                continue;
            }
            let name = env.call_method(&dev, "getName", "()Ljava/lang/String;", &[])?.l()?;
            let name = if name.is_null() { String::new() } else { env.get_string(&JString::from(name))?.into() };
            out.push((id, name));
        }
        Ok(out)
    });
    r.map_err(|e| {
        let _ = env.exception_clear();
        e.to_string()
    })
}
