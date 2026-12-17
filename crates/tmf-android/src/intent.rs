//! The file or link of the activity's intent: "Open with" (`ACTION_VIEW`, data URI) and "Share" (`ACTION_SEND`,
//! `EXTRA_STREAM`); a web address (`https://tmnf.exchange/...`, `tmtp://`) in the data URI of a VIEW, or shared as
//! text (`EXTRA_TEXT`, what a browser's "Share" sends), is handed on as a link. Bytes come through `ContentResolver.openInputStream`, so a `content://` URI needs no storage
//! permission (the sender grants read access with the intent). A running app gets new intents through
//! `OpenActivity.setIntent` (java/), since NativeActivity itself ignores `onNewIntent`.

use std::sync::Mutex;

use jni::objects::{GlobalRef, JByteArray, JObject, JString, JValue};
use jni::{JNIEnv, JavaVM};
use winit::platform::android::activity::AndroidApp;

use super::open_file::MAX_BYTES;

const FLAG_ACTIVITY_LAUNCHED_FROM_HISTORY: i32 = 0x0010_0000;

/// The intent last looked at: each intent is handled once, the polling runs every half second.
static SEEN: Mutex<Option<GlobalRef>> = Mutex::new(None);

pub struct Incoming {
    pub uri: String,
    pub name: Option<String>,
    pub bytes: Result<Vec<u8>, String>,
}

pub enum Intent {
    File(Incoming),
    /// Address or shared text with an address (`tmxlink.rs` decides what it is).
    Link(String),
}

struct Fail(String);

impl From<jni::errors::Error> for Fail {
    fn from(e: jni::errors::Error) -> Fail {
        Fail(e.to_string())
    }
}

/// The file or link of the current intent, once per intent (`None`: no new intent or none with a file or link).
pub fn take(app: &AndroidApp) -> Result<Option<Intent>, String> {
    // SAFETY: the VM pointer and the activity's global reference stay valid while `app` lives; the reference is
    // not owned here (a plain JObject never deletes it).
    let vm = unsafe { JavaVM::from_raw(app.vm_as_ptr().cast()) }.map_err(|e| e.to_string())?;
    let mut env = vm.attach_current_thread_permanently().map_err(|e| e.to_string())?;
    let activity = unsafe { JObject::from_raw(app.activity_as_ptr().cast()) };
    env.with_local_frame(32, |env| read(env, &activity)).map_err(|f| f.0)
}

/// After a failed call: the pending Java exception as text (and cleared), else the JNI error.
fn fail(env: &mut JNIEnv, e: jni::errors::Error) -> Fail {
    if !env.exception_check().unwrap_or(false) {
        return Fail(e.to_string());
    }
    let thrown = env.exception_occurred();
    let _ = env.exception_clear();
    let text = thrown.ok().and_then(|t| {
        let s = env.call_method(&t, "toString", "()Ljava/lang/String;", &[]).and_then(|v| v.l()).ok()?;
        env.get_string(&JString::from(s)).ok().map(String::from)
    });
    Fail(text.unwrap_or_else(|| e.to_string()))
}

fn obj<'l>(env: &mut JNIEnv<'l>, o: &JObject, name: &str, sig: &str, args: &[JValue]) -> Result<JObject<'l>, Fail> {
    env.call_method(o, name, sig, args).and_then(|v| v.l()).map_err(|e| fail(env, e))
}

fn int(env: &mut JNIEnv, o: &JObject, name: &str, sig: &str, args: &[JValue]) -> Result<i32, Fail> {
    env.call_method(o, name, sig, args).and_then(|v| v.i()).map_err(|e| fail(env, e))
}

fn boolean(env: &mut JNIEnv, o: &JObject, name: &str) -> Result<bool, Fail> {
    env.call_method(o, name, "()Z", &[]).and_then(|v| v.z()).map_err(|e| fail(env, e))
}

fn void(env: &mut JNIEnv, o: &JObject, name: &str) -> Result<(), Fail> {
    env.call_method(o, name, "()V", &[]).map(|_| ()).map_err(|e| fail(env, e))
}

fn text(env: &mut JNIEnv, o: JObject) -> Result<Option<String>, Fail> {
    if o.is_null() {
        return Ok(None);
    }
    let s = JString::from(o);
    Ok(Some(env.get_string(&s)?.into()))
}

fn string_call(env: &mut JNIEnv, o: &JObject, name: &str) -> Result<Option<String>, Fail> {
    let v = obj(env, o, name, "()Ljava/lang/String;", &[])?;
    text(env, v)
}

/// `EXTRA_TEXT` of a share (a `CharSequence`).
fn shared_text(env: &mut JNIEnv, intent: &JObject) -> Result<Option<String>, Fail> {
    let key = env.new_string("android.intent.extra.TEXT")?;
    let cs = obj(env, intent, "getCharSequenceExtra", "(Ljava/lang/String;)Ljava/lang/CharSequence;", &[JValue::Object(&key)])?;
    if cs.is_null() {
        return Ok(None);
    }
    string_call(env, &cs, "toString")
}

fn read(env: &mut JNIEnv, activity: &JObject) -> Result<Option<Intent>, Fail> {
    let intent = obj(env, activity, "getIntent", "()Landroid/content/Intent;", &[])?;
    if intent.is_null() {
        return Ok(None);
    }
    {
        let mut seen = SEEN.lock().unwrap_or_else(|p| p.into_inner());
        if seen.as_ref().is_some_and(|s| env.is_same_object(s.as_obj(), &intent).unwrap_or(false)) {
            return Ok(None);
        }
        *seen = Some(env.new_global_ref(&intent)?);
    }
    // Reopened from the recent apps after the process died: the system repeats the old intent.
    if int(env, &intent, "getFlags", "()I", &[])? & FLAG_ACTIVITY_LAUNCHED_FROM_HISTORY != 0 {
        return Ok(None);
    }
    let action = string_call(env, &intent, "getAction")?.unwrap_or_default();
    let uri = match action.as_str() {
        "android.intent.action.VIEW" => {
            let data = obj(env, &intent, "getData", "()Landroid/net/Uri;", &[])?;
            if !data.is_null() && matches!(string_call(env, &data, "getScheme")?.as_deref(), Some("http" | "https" | "tmtp")) {
                return Ok(string_call(env, &data, "toString")?.map(Intent::Link));
            }
            data
        }
        "android.intent.action.SEND" => {
            let key = env.new_string("android.intent.extra.STREAM")?;
            let stream = obj(env, &intent, "getParcelableExtra", "(Ljava/lang/String;)Landroid/os/Parcelable;", &[JValue::Object(&key)])?;
            if stream.is_null() {
                return Ok(shared_text(env, &intent)?.map(Intent::Link));
            }
            stream
        }
        _ => return Ok(None),
    };
    if uri.is_null() {
        return Ok(None);
    }
    let uri_text = string_call(env, &uri, "toString")?.unwrap_or_default();
    let resolver = obj(env, activity, "getContentResolver", "()Landroid/content/ContentResolver;", &[])?;
    let name = match display_name(env, &resolver, &uri) {
        Ok(n) => n,
        Err(f) => {
            eprintln!("tmf-android: file name of {uri_text}: {}", f.0);
            None
        }
    };
    let bytes = read_all(env, &resolver, &uri).map_err(|f| f.0);
    Ok(Some(Intent::File(Incoming { uri: uri_text, name, bytes })))
}

/// `OpenableColumns.DISPLAY_NAME` of a content URI (URIs of Drive, MediaStore and most providers carry no file
/// name), else the last path segment.
fn display_name(env: &mut JNIEnv, resolver: &JObject, uri: &JObject) -> Result<Option<String>, Fail> {
    if string_call(env, uri, "getScheme")?.as_deref() == Some("content") {
        let column = env.new_string("_display_name")?;
        let columns = env.new_object_array(1, "java/lang/String", &column)?;
        let null = JObject::null();
        let cursor = obj(
            env,
            resolver,
            "query",
            "(Landroid/net/Uri;[Ljava/lang/String;Ljava/lang/String;[Ljava/lang/String;Ljava/lang/String;)Landroid/database/Cursor;",
            &[JValue::Object(uri), JValue::Object(&columns), JValue::Object(&null), JValue::Object(&null), JValue::Object(&null)],
        )?;
        if !cursor.is_null() {
            let mut name = None;
            if boolean(env, &cursor, "moveToFirst")? {
                let v = obj(env, &cursor, "getString", "(I)Ljava/lang/String;", &[JValue::Int(0)])?;
                name = text(env, v)?;
            }
            let _ = void(env, &cursor, "close");
            if name.as_deref().is_some_and(|n| !n.is_empty()) {
                return Ok(name);
            }
        }
    }
    string_call(env, uri, "getLastPathSegment")
}

fn read_all(env: &mut JNIEnv, resolver: &JObject, uri: &JObject) -> Result<Vec<u8>, Fail> {
    let stream = obj(env, resolver, "openInputStream", "(Landroid/net/Uri;)Ljava/io/InputStream;", &[JValue::Object(uri)])?;
    if stream.is_null() {
        return Err(Fail("openInputStream: null".into()));
    }
    let r = read_stream(env, &stream);
    let _ = void(env, &stream, "close");
    r
}

fn read_stream(env: &mut JNIEnv, stream: &JObject) -> Result<Vec<u8>, Fail> {
    const CHUNK: usize = 1 << 16;
    let buf: JByteArray = env.new_byte_array(CHUNK as i32)?;
    let mut chunk = vec![0i8; CHUNK];
    let mut out = Vec::new();
    loop {
        let n = int(env, stream, "read", "([B)I", &[JValue::Object(&buf)])?;
        if n < 0 {
            return Ok(out);
        }
        let n = n as usize;
        if out.len() + n > MAX_BYTES {
            return Err(Fail(format!("larger than {} MB", MAX_BYTES >> 20)));
        }
        env.get_byte_array_region(&buf, 0, &mut chunk[..n])?;
        out.extend(chunk[..n].iter().map(|&b| b as u8));
    }
}

/// Hands the verified update (`update::APK_FILE`) to the system's package installer (`MainActivity.installUpdate`).
pub fn install_apk(app: &AndroidApp) -> Result<(), String> {
    // SAFETY: as in `take`.
    let vm = unsafe { JavaVM::from_raw(app.vm_as_ptr().cast()) }.map_err(|e| e.to_string())?;
    let mut env = vm.attach_current_thread_permanently().map_err(|e| e.to_string())?;
    let activity = unsafe { JObject::from_raw(app.activity_as_ptr().cast()) };
    void(&mut env, &activity, "installUpdate").map_err(|f| f.0)
}

/// `MainActivity.keepScreenOn`. `AndroidApp::set_window_flags` cannot be used here: it takes the app's state for
/// writing, which the event callback (where the client runs) already holds for reading.
pub fn keep_screen_on(app: &AndroidApp, on: bool) -> Result<(), String> {
    // SAFETY: as in `take`.
    let vm = unsafe { JavaVM::from_raw(app.vm_as_ptr().cast()) }.map_err(|e| e.to_string())?;
    let mut env = vm.attach_current_thread_permanently().map_err(|e| e.to_string())?;
    let activity = unsafe { JObject::from_raw(app.activity_as_ptr().cast()) };
    env.call_method(&activity, "keepScreenOn", "(Z)V", &[JValue::Bool(on.into())]).map(|_| ()).map_err(|e| fail(&mut env, e).0)
}

/// `Activity.finish()`, for ending the app from native code.
pub fn finish(app: &AndroidApp) -> Result<(), String> {
    // SAFETY: as in `take`.
    let vm = unsafe { JavaVM::from_raw(app.vm_as_ptr().cast()) }.map_err(|e| e.to_string())?;
    let mut env = vm.attach_current_thread_permanently().map_err(|e| e.to_string())?;
    let activity = unsafe { JObject::from_raw(app.activity_as_ptr().cast()) };
    void(&mut env, &activity, "finish").map_err(|f| f.0)
}
