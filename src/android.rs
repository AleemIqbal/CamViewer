//! The calls the Android app and its widget make.
use crate::app::App;
use jni::objects::{JClass, JObject, JString};
use jni::sys::{jboolean, jstring};
use jni::JNIEnv;
use std::sync::{Arc, OnceLock};

/// Before anything else: where to keep the pairing, and the app's context, which finding the network's name servers needs.
#[no_mangle]
pub extern "system" fn Java_com_camviewer_app_Engine_prepare(mut env: JNIEnv, engine: JClass, context: JObject, folder: JString) {
    static ONCE: std::sync::Once = std::sync::Once::new();
    let folder: String = env.get_string(&folder).map(Into::into).unwrap_or_default();
    ONCE.call_once(|| {
        if let (Ok(vm), Ok(engine)) = (env.get_java_vm(), env.new_global_ref(&engine)) { let _ = JAVA.set((vm, engine)); }
        if let (Ok(vm), Ok(context)) = (env.get_java_vm(), env.new_global_ref(&context)) {
            // Both must stay valid for as long as the process runs, so the reference is never dropped.
            unsafe { iroh::dns::install_android_jni_context(vm.get_java_vm_pointer().cast(), context.as_obj().as_raw().cast()) }
            std::mem::forget(context);
        }
        crate::link::open(folder.as_ref());
    });
}

/// The app's own class, kept because the engine's threads cannot look it up.
static JAVA: OnceLock<(jni::JavaVM, jni::objects::GlobalRef)> = OnceLock::new();
pub mod vault {
    use jni::objects::{JByteArray, JClass};
    fn run(what: &str, data: &[u8]) -> Option<Vec<u8>> {
        let (vm, engine) = super::JAVA.get()?;
        let mut env = vm.attach_current_thread().ok()?;
        let class: &JClass = engine.as_obj().into();
        let given = env.byte_array_from_slice(data).ok()?;
        match env.call_static_method(class, what, "([B)[B", &[(&given).into()]).and_then(|v| v.l()) {
            Ok(made) if !made.is_null() => env.convert_byte_array(JByteArray::from(made)).ok(),
            _ => { let _ = env.exception_clear(); None }
        }
    }
    pub fn seal(data: &[u8]) -> Option<Vec<u8>> { run("seal", data) }
    pub fn open(data: &[u8]) -> Option<Vec<u8>> { run("open", data) }
}

static APP: OnceLock<Option<(Arc<App>, String)>> = OnceLock::new();

pub fn drive_wifi()->bool {
    let Some((vm,engine))=JAVA.get() else{return false};
    let Ok(mut env)=vm.attach_current_thread() else{return false};
    let class:&JClass=engine.as_obj().into();
    env.call_static_method(class,"driveWifi","()Z",&[]).and_then(|v|v.z()).unwrap_or_else(|_|{let _=env.exception_clear();false})
}
pub fn drive_token(account:&str,old:&str)->Option<String>{
    let (vm,engine)=JAVA.get()?;
    let mut env=vm.attach_current_thread().ok()?;
    let class:&JClass=engine.as_obj().into();
    let name=env.new_string(account).ok()?;
    let previous=env.new_string(old).ok()?;
    let result=env.call_static_method(class,"driveToken","(Ljava/lang/String;Ljava/lang/String;)Ljava/lang/String;",
        &[(&name).into(),(&previous).into()]).and_then(|v|v.l());
    let Ok(raw)=result else {let _=env.exception_clear();return None};
    if raw.is_null(){return None}
    let token=JString::from(raw);
    let text:String=env.get_string(&token).ok()?.into();
    Some(text)
}
#[no_mangle]
pub extern "system" fn Java_com_camviewer_app_Engine_driveLogin(mut env:JNIEnv,_:JClass,nonce:JString,token:JString){
    let Ok(nonce)=env.get_string(&nonce).map(String::from) else{return};
    let Ok(token)=env.get_string(&token).map(String::from) else{return};
    if let Some(Some((app,_)))=APP.get(){app.drive.android_login(token,&nonce)}
}

pub fn recording_roots() -> Vec<std::path::PathBuf> {
    fn query() -> Option<String> {
        let (vm, engine)=JAVA.get()?;
        let mut env=vm.attach_current_thread().ok()?;
        let class:&JClass=engine.as_obj().into();
        let raw=env.call_static_method(class,"recordingRoots","()Ljava/lang/String;",&[]).and_then(|v|v.l());
        let Ok(raw)=raw else {let _=env.exception_clear();return None};
        let paths=JString::from(raw);
        let text:String=env.get_string(&paths).ok()?.into();
        Some(text)
    }
    query().and_then(|s|serde_json::from_str(&s).ok()).unwrap_or_default()
}

#[no_mangle]
pub extern "system" fn Java_com_camviewer_app_Engine_start(mut env: JNIEnv, _: JClass, folder: JString) -> jstring {
    let folder: String = env.get_string(&folder).map(Into::into).unwrap_or_default();
    match APP.get_or_init(|| App::start(folder.as_ref()).ok()) {
        Some((_, address)) => env.new_string(address).map_or(std::ptr::null_mut(), |s| s.into_raw()),
        None => std::ptr::null_mut(),
    }
}
#[no_mangle]
pub extern "system" fn Java_com_camviewer_app_Engine_active(_: JNIEnv, _: JClass, on: jboolean) {
    if let Some(Some((app, _))) = APP.get() { app.set_active(on != 0) }
}
/// Save one camera picture as `still.mp4` in `out`. Returns null, or what went wrong.
#[no_mangle]
pub extern "system" fn Java_com_camviewer_app_Engine_still(mut env: JNIEnv, _: JClass, folder: JString, out: JString) -> jstring {
    let mut text = |s: &JString| -> String { env.get_string(s).map(Into::into).unwrap_or_default() };
    let (folder, out) = (text(&folder), text(&out));
    let result = crate::app::still(folder.as_ref(), out.as_ref());
    // The widget works while the app is closed: don't stay connected for it.
    if !matches!(APP.get(), Some(Some((app, _))) if app.is_active()) { crate::link::open(folder.as_ref()).rest() }
    match result {
        Ok(_) => std::ptr::null_mut(),
        Err(e) => env.new_string(e.text).map_or(std::ptr::null_mut(), |s| s.into_raw()),
    }
}

pub fn notify(camera:&str,what:&str,picture:&[u8]) {
    let Some((vm,engine))=JAVA.get() else {return};
    let Ok(mut env)=vm.attach_current_thread() else {return};
    let class:&JClass=engine.as_obj().into();
    if let (Ok(a),Ok(b),Ok(c))=(env.new_string(camera),env.new_string(what),env.byte_array_from_slice(picture)) {
        if env.call_static_method(class,"notifyEvent","(Ljava/lang/String;Ljava/lang/String;[B)V",&[(&a).into(),(&b).into(),(&c).into()]).is_err() {let _=env.exception_clear();}
    }
}
