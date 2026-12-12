pub mod audio;
pub mod engine;
pub mod rom;
pub mod rtc;
pub mod soft_renderer_3d;
pub mod surface;
pub mod turbo_skip;

#[cfg(target_os = "android")]
mod jni_bridge {
    use crate::engine::{AndroidEngine, EngineCommand, EngineConfig};
    use crossbeam_channel::bounded;
    use jni::{
        objects::{JClass, JObject, JString},
        sys::{jboolean, jfloatArray, jint, jlong, JNI_FALSE, JNI_TRUE},
        JNIEnv,
    };
    use std::{path::PathBuf, sync::atomic::Ordering};

    fn init_logger() {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            android_logger::init_once(
                android_logger::Config::default()
                    .with_max_level(log::LevelFilter::Info)
                    .with_tag("DustCore"),
            );
        });
    }

    unsafe fn borrow_engine<'a>(handle: jlong) -> Option<&'a mut AndroidEngine> {
        if handle == 0 {
            None
        } else {
            Some(&mut *(handle as *mut AndroidEngine))
        }
    }

    #[no_mangle]
    pub extern "system" fn Java_com_dust_android_NativeCore_nativeCreate(
        mut env: JNIEnv,
        _class: JClass,
        config_json: JString,
    ) -> jlong {
        init_logger();
        let json_str: String = env
            .get_string(&config_json)
            .map(|s| s.into())
            .unwrap_or_default();
        let config: EngineConfig = serde_json::from_str(&json_str).unwrap_or(EngineConfig {
            use_jit: true,
            direct_boot: true,
            ..Default::default()
        });
        let engine = Box::new(AndroidEngine::new(config));
        Box::into_raw(engine) as jlong
    }

    #[no_mangle]
    pub extern "system" fn Java_com_dust_android_NativeCore_nativeLoadRom(
        mut env: JNIEnv,
        _class: JClass,
        handle: jlong,
        rom_fd: jint,
        save_path: JString,
    ) -> jboolean {
        let Some(engine) = (unsafe { borrow_engine(handle) }) else {
            return JNI_FALSE;
        };
        let Ok(save_str) = env.get_string(&save_path) else {
            return JNI_FALSE;
        };
        let save_path_buf = PathBuf::from(String::from(save_str));
        let (tx, rx) = bounded(1);
        if engine
            .cmd_tx
            .send(EngineCommand::LoadRom {
                raw_fd: rom_fd,
                save_path: save_path_buf,
                reply: tx,
            })
            .is_err()
        {
            return JNI_FALSE;
        }
        if rx.recv().unwrap_or(false) {
            JNI_TRUE
        } else {
            JNI_FALSE
        }
    }

    #[no_mangle]
    pub extern "system" fn Java_com_dust_android_NativeCore_nativeSetSurface(
        env: JNIEnv,
        _class: JClass,
        handle: jlong,
        surface: JObject,
    ) {
        let Some(engine) = (unsafe { borrow_engine(handle) }) else {
            return;
        };
        unsafe {
            engine
                .surface
                .set_surface(env.get_raw(), surface.as_raw());
        }
    }

    #[no_mangle]
    pub extern "system" fn Java_com_dust_android_NativeCore_nativeSetInput(
        _env: JNIEnv,
        _class: JClass,
        handle: jlong,
        key_mask: jint,
        touch_x: jint,
        touch_y: jint,
        touching: jboolean,
    ) {
        let Some(engine) = (unsafe { borrow_engine(handle) }) else {
            return;
        };
        engine.set_input(
            key_mask as u32,
            touch_x.clamp(0, 255) as u16,
            touch_y.clamp(0, 191) as u16,
            touching != 0,
        );
    }

    #[no_mangle]
    pub extern "system" fn Java_com_dust_android_NativeCore_nativeSetTurbo(
        _env: JNIEnv,
        _class: JClass,
        handle: jlong,
        mode: jint,
    ) {
        let Some(engine) = (unsafe { borrow_engine(handle) }) else {
            return;
        };
        engine
            .turbo_mode
            .store(mode.clamp(0, 4) as u8, Ordering::Relaxed);
    }

    #[no_mangle]
    pub extern "system" fn Java_com_dust_android_NativeCore_nativeSetThermalStatus(
        _env: JNIEnv,
        _class: JClass,
        handle: jlong,
        status: jint,
    ) {
        let Some(engine) = (unsafe { borrow_engine(handle) }) else {
            return;
        };
        engine
            .thermal_status
            .store(status.clamp(0, 6) as u8, Ordering::Relaxed);
    }

    #[no_mangle]
    pub extern "system" fn Java_com_dust_android_NativeCore_nativeSetPaused(
        _env: JNIEnv,
        _class: JClass,
        handle: jlong,
        paused: jboolean,
    ) {
        let Some(engine) = (unsafe { borrow_engine(handle) }) else {
            return;
        };
        let _ = engine
            .cmd_tx
            .send(EngineCommand::SetPaused(paused != 0));
    }

    #[no_mangle]
    pub extern "system" fn Java_com_dust_android_NativeCore_nativeSaveState(
        mut env: JNIEnv,
        _class: JClass,
        handle: jlong,
        path: JString,
    ) -> jboolean {
        let Some(engine) = (unsafe { borrow_engine(handle) }) else {
            return JNI_FALSE;
        };
        let Ok(path_str) = env.get_string(&path) else {
            return JNI_FALSE;
        };
        let (tx, rx) = bounded(1);
        if engine
            .cmd_tx
            .send(EngineCommand::SaveState {
                path: PathBuf::from(String::from(path_str)),
                reply: tx,
            })
            .is_err()
        {
            return JNI_FALSE;
        }
        if rx.recv().unwrap_or(false) {
            JNI_TRUE
        } else {
            JNI_FALSE
        }
    }

    #[no_mangle]
    pub extern "system" fn Java_com_dust_android_NativeCore_nativeLoadState(
        mut env: JNIEnv,
        _class: JClass,
        handle: jlong,
        path: JString,
    ) -> jboolean {
        let Some(engine) = (unsafe { borrow_engine(handle) }) else {
            return JNI_FALSE;
        };
        let Ok(path_str) = env.get_string(&path) else {
            return JNI_FALSE;
        };
        let (tx, rx) = bounded(1);
        if engine
            .cmd_tx
            .send(EngineCommand::LoadState {
                path: PathBuf::from(String::from(path_str)),
                reply: tx,
            })
            .is_err()
        {
            return JNI_FALSE;
        }
        if rx.recv().unwrap_or(false) {
            JNI_TRUE
        } else {
            JNI_FALSE
        }
    }

    #[no_mangle]
    pub extern "system" fn Java_com_dust_android_NativeCore_nativeGetStats(
        env: JNIEnv,
        _class: JClass,
        handle: jlong,
    ) -> jfloatArray {
        let arr = env.new_float_array(3).expect("alloc float array");
        if let Some(engine) = unsafe { borrow_engine(handle) } {
            let emu_fps = f32::from_bits(engine.stats.emu_fps_bits.load(Ordering::Relaxed));
            let disp_fps = f32::from_bits(engine.stats.display_fps_bits.load(Ordering::Relaxed));
            let jit = if engine.stats.jit_active.load(Ordering::Relaxed) {
                1.0
            } else {
                0.0
            };
            let _ = env.set_float_array_region(&arr, 0, &[emu_fps, disp_fps, jit]);
        }
        arr.into_raw()
    }

    #[no_mangle]
    pub extern "system" fn Java_com_dust_android_NativeCore_nativeDestroy(
        _env: JNIEnv,
        _class: JClass,
        handle: jlong,
    ) {
        if handle != 0 {
            let mut boxed = unsafe { Box::from_raw(handle as *mut AndroidEngine) };
            boxed.shutdown();
        }
    }
}
