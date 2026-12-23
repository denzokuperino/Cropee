//! A single WinUI WriteableBitmap per opened video. Only the UI thread touches
//! the bitmap. No URI, image decoder, or Source replacement on frame changes.
use std::{cell::Cell, ffi::c_void, ptr, rc::Rc};
use windows_core::{
    HRESULT, IInspectable_Vtbl, IUnknown, IUnknown_Vtbl, Interface, Result, RuntimeName,
};
use windows_reactor::{ElementRef, Image};

type Raw = *mut c_void;
// Layouts from Microsoft.UI.Xaml.winmd and the Windows SDK's robuffer.h.
windows_core::imp::define_interface!(Factory, FactoryVtbl, 0x26e861d9_b080_512b_96c4_80050e7e08d1);
#[repr(C)]
pub struct FactoryVtbl {
    base: IInspectable_Vtbl,
    create: unsafe extern "system" fn(Raw, i32, i32, *mut Raw) -> HRESULT,
}
windows_core::imp::define_interface!(Bitmap, BitmapVtbl, 0x78c824a9_0e43_5f1e_93bc_d046cca82b7e);
#[repr(C)]
pub struct BitmapVtbl {
    base: IInspectable_Vtbl,
    buffer: unsafe extern "system" fn(Raw, *mut Raw) -> HRESULT,
    invalidate: unsafe extern "system" fn(Raw) -> HRESULT,
}
impl RuntimeName for Bitmap {
    const NAME: &'static str = "Microsoft.UI.Xaml.Media.Imaging.WriteableBitmap";
}
windows_core::imp::define_interface!(Bytes, BytesVtbl, 0x905a0fef_bc53_11df_8c49_001e4fc686da);
#[repr(C)]
pub struct BytesVtbl {
    base: IUnknown_Vtbl,
    data: unsafe extern "system" fn(Raw, *mut *mut u8) -> HRESULT,
}
struct Storage {
    bitmap: Bitmap,
    bytes: Bytes,
    size: [usize; 2],
}
impl Storage {
    fn new(size: [usize; 2]) -> Result<Self> {
        let factory = windows_core::factory::<Bitmap, Factory>()?;
        let mut value = ptr::null_mut();
        unsafe {
            (factory.vtable().create)(factory.as_raw(), size[0] as i32, size[1] as i32, &mut value)
                .ok()?;
            let bitmap = Bitmap::from_raw(value);
            let mut buf = ptr::null_mut();
            (bitmap.vtable().buffer)(bitmap.as_raw(), &mut buf).ok()?;
            let bytes = IUnknown::from_raw(buf).cast::<Bytes>()?;
            Ok(Self {
                bitmap,
                bytes,
                size,
            })
        }
    }
    fn put(&self, frame: &[u8]) -> Result<()> {
        if frame.len() != self.size[0] * self.size[1] * 4 {
            return Err(windows_core::Error::from_hresult(HRESULT(
                0x80070057u32 as i32,
            )));
        }
        let mut dest = ptr::null_mut();
        // A WriteableBitmap's PixelBuffer is exactly width * height * 4 bytes
        // in premultiplied BGRA order. FFmpeg supplies opaque BGRA pixels.
        unsafe {
            (self.bytes.vtable().data)(self.bytes.as_raw(), &mut dest).ok()?;
            if dest.is_null() {
                return Err(windows_core::Error::from_hresult(HRESULT(
                    0x80004003u32 as i32,
                )));
            }
            ptr::copy_nonoverlapping(frame.as_ptr(), dest, frame.len());
            (self.bitmap.vtable().invalidate)(self.bitmap.as_raw()).ok()
        }
    }
}
#[derive(Default)]
pub struct Surface {
    pub target: ElementRef<Image>,
    storage: Option<Storage>,
    attached: Rc<Cell<bool>>,
    #[cfg(test)]
    pub binds: Rc<Cell<usize>>,
}
impl Surface {
    pub fn pending(&self) -> bool {
        self.storage.is_some() && !self.attached.get()
    }
    pub fn bind(&self) {
        if self.pending()
            && let Some(s) = &self.storage
        {
            let state = self.attached.clone();
            if let Ok(value) = s.bitmap.cast::<IUnknown>() {
                self.attached.set(true);
                #[cfg(test)]
                let calls = self.binds.clone();
                if !self
                    .target
                    .request_set_native_source(Some(value), move |result| {
                        if result.is_err() {
                            state.set(false)
                        }
                        #[cfg(test)]
                        if result.is_ok() {
                            calls.set(calls.get() + 1);
                        }
                    })
                {
                    self.attached.set(false);
                }
            }
        }
    }
    pub fn present(&mut self, size: [usize; 2], frame: &[u8]) -> Result<()> {
        if self.storage.as_ref().is_none_or(|s| s.size != size) {
            self.storage = Some(Storage::new(size)?);
            self.attached.set(false);
        }
        self.storage.as_ref().unwrap().put(frame)?;
        self.bind();
        Ok(())
    }
}
