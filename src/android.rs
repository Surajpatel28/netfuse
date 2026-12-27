//! The four calls the Java side makes. See `android/src/app/netfuse/Core.java`.
use crate::links::Link;
use crate::mobile::Manager;
use jni::objects::{JClass, JString};
use jni::sys::{jint, jlong, jstring};
use jni::JNIEnv;
use std::net::Ipv4Addr;
use std::sync::{Arc, OnceLock};

static MANAGER: OnceLock<Arc<Manager>> = OnceLock::new();

fn text(env: &mut JNIEnv, s: &JString) -> String {
    env.get_string(s).map(|s| s.into()).unwrap_or_default()
}

#[no_mangle]
extern "system" fn Java_app_netfuse_Core_start(mut env: JNIEnv, _: JClass, file: JString, dir: JString) {
    let (file, dir) = (text(&mut env, &file), text(&mut env, &dir));
    MANAGER.get_or_init(|| {
        let links = ["Wi-Fi", "Mobile data"].map(|name| Link::new(name, "", Ipv4Addr::UNSPECIFIED, 0));
        let manager = Manager::new(links.into(), file.into(), dir.into());
        (0..2).for_each(|i| manager.set_network(i, 0)); // until Android offers one
        manager
    });
}

#[no_mangle]
extern "system" fn Java_app_netfuse_Core_network(_: JNIEnv, _: JClass, link: jint, handle: jlong) {
    if let Some(m) = MANAGER.get() {
        m.set_network(link as usize, handle as u64);
    }
}

#[no_mangle]
extern "system" fn Java_app_netfuse_Core_command(mut env: JNIEnv, _: JClass, json: JString) {
    let json = text(&mut env, &json);
    if let Some(m) = MANAGER.get() {
        m.command(&json);
    }
}

#[no_mangle]
extern "system" fn Java_app_netfuse_Core_snapshot(env: JNIEnv, _: JClass) -> jstring {
    let json = MANAGER.get().map_or("{}".into(), |m| m.snapshot());
    env.new_string(json).map_or(std::ptr::null_mut(), |s| s.into_raw())
}
