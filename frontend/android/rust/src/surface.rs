use dust_core::gpu::Framebuffer;
#[cfg(target_os = "android")]
use dust_core::gpu::{SCREEN_HEIGHT, SCREEN_WIDTH};
use parking_lot::Mutex;

#[cfg(target_os = "android")]
struct WindowHandle(*mut ndk_sys::ANativeWindow);

#[cfg(target_os = "android")]
unsafe impl Send for WindowHandle {}

#[cfg(target_os = "android")]
impl Drop for WindowHandle {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe { ndk_sys::ANativeWindow_release(self.0) };
            self.0 = std::ptr::null_mut();
        }
    }
}

/// Thread-safe presenter that blits the 256x384 dual-screen RGBA8 framebuffer directly to
/// Android's `ANativeWindow`, letting SurfaceFlinger hardware-scale on the display controller.
pub struct SurfacePresenter {
    #[cfg(target_os = "android")]
    window: Mutex<Option<WindowHandle>>,
    #[cfg(not(target_os = "android"))]
    _marker: Mutex<()>,
}

impl SurfacePresenter {
    pub fn new() -> Self {
        Self {
            #[cfg(target_os = "android")]
            window: Mutex::new(None),
            #[cfg(not(target_os = "android"))]
            _marker: Mutex::new(()),
        }
    }

    #[cfg(target_os = "android")]
    pub unsafe fn set_surface(
        &self,
        env: *mut jni::sys::JNIEnv,
        surface: jni::sys::jobject,
    ) {
        let mut guard = self.window.lock();
        *guard = None;
        if surface.is_null() {
            return;
        }
        let ptr = ndk_sys::ANativeWindow_fromSurface(env as *mut _, surface as *mut _);
        if ptr.is_null() {
            log::warn!("ANativeWindow_fromSurface returned null");
            return;
        }
        // AHARDWAREBUFFER_FORMAT_R8G8B8A8_UNORM == 1
        let rc = ndk_sys::ANativeWindow_setBuffersGeometry(
            ptr,
            SCREEN_WIDTH as i32,
            (SCREEN_HEIGHT * 2) as i32,
            1,
        );
        if rc != 0 {
            log::warn!("ANativeWindow_setBuffersGeometry returned {rc}");
        }
        *guard = Some(WindowHandle(ptr));
    }

    pub fn present(&self, fb: &Framebuffer) {
        #[cfg(target_os = "android")]
        {
            let guard = self.window.lock();
            let Some(ref handle) = *guard else {
                return;
            };
            unsafe {
                let mut buf: ndk_sys::ANativeWindow_Buffer = std::mem::zeroed();
                if ndk_sys::ANativeWindow_lock(handle.0, &mut buf, std::ptr::null_mut()) != 0 {
                    return;
                }
                if !buf.bits.is_null() && buf.stride >= SCREEN_WIDTH as i32 {
                    let dst_base = buf.bits as *mut u32;
                    let stride = buf.stride as usize;
                    for (screen_idx, screen) in fb.iter().enumerate() {
                        let y_offset = screen_idx * SCREEN_HEIGHT;
                        for y in 0..SCREEN_HEIGHT {
                            let src_row = &screen[y * SCREEN_WIDTH..(y + 1) * SCREEN_WIDTH];
                            let dst_row = std::slice::from_raw_parts_mut(
                                dst_base.add((y_offset + y) * stride),
                                SCREEN_WIDTH,
                            );
                            dst_row.copy_from_slice(src_row);
                        }
                    }
                }
                ndk_sys::ANativeWindow_unlockAndPost(handle.0);
            }
        }
        #[cfg(not(target_os = "android"))]
        {
            let _ = fb;
        }
    }
}
