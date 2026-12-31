//! The object Windows creates first; it hands out the media source.
use crate::source;
use std::ffi::c_void;
use std::sync::Mutex;
use windows::core::{implement, Interface, IUnknown, Ref, Result, BOOL, GUID, PCWSTR, PWSTR};
use windows::Win32::Foundation::E_POINTER;
use windows::Win32::Media::MediaFoundation::*;
use windows::Win32::System::Com::StructuredStorage::PROPVARIANT;

#[implement(IMFActivate)]
pub struct Activate {
    attrs: IMFAttributes,
    source: Mutex<Option<IMFMediaSourceEx>>,
}

impl Activate {
    pub fn create() -> Result<IMFActivate> {
        Ok(Self { attrs: source::new_attributes()?, source: Mutex::new(None) }.into())
    }
}

impl IMFActivate_Impl for Activate_Impl {
    fn ActivateObject(&self, riid: *const GUID, ppv: *mut *mut c_void) -> Result<()> {
        if riid.is_null() || ppv.is_null() {
            return Err(E_POINTER.into());
        }
        unsafe { *ppv = std::ptr::null_mut() };
        let mut held = crate::lock(&self.source);
        if held.is_none() {
            *held = Some(source::create(&self.attrs)?);
        }
        match held.as_ref() {
            Some(s) => unsafe { s.query(riid, ppv).ok() },
            None => Err(E_POINTER.into()),
        }
    }
    fn ShutdownObject(&self) -> Result<()> {
        if let Some(s) = crate::lock(&self.source).take() {
            let _ = unsafe { s.Shutdown() };
        }
        Ok(())
    }
    fn DetachObject(&self) -> Result<()> {
        crate::lock(&self.source).take();
        Ok(())
    }
}

fn raw<T: Interface>(r: &Ref<T>) -> *mut c_void {
    r.as_ref().map_or(std::ptr::null_mut(), |i| i.as_raw())
}

// IMFActivate inherits IMFAttributes: forward everything to a real attribute store.
impl IMFAttributes_Impl for Activate_Impl {
    fn GetItem(&self, guidkey: *const GUID, pvalue: *mut PROPVARIANT) -> Result<()> {
        unsafe { (self.attrs.vtable().GetItem)(self.attrs.as_raw(), guidkey, pvalue).ok() }
    }
    fn GetItemType(&self, guidkey: *const GUID) -> Result<MF_ATTRIBUTE_TYPE> {
        let mut v = MF_ATTRIBUTE_TYPE::default();
        unsafe { (self.attrs.vtable().GetItemType)(self.attrs.as_raw(), guidkey, &mut v).map(|| v) }
    }
    fn CompareItem(&self, guidkey: *const GUID, value: *const PROPVARIANT) -> Result<BOOL> {
        let mut v = BOOL::default();
        unsafe { (self.attrs.vtable().CompareItem)(self.attrs.as_raw(), guidkey, value, &mut v).map(|| v) }
    }
    fn Compare(&self, ptheirs: Ref<IMFAttributes>, matchtype: MF_ATTRIBUTES_MATCH_TYPE) -> Result<BOOL> {
        let mut v = BOOL::default();
        unsafe { (self.attrs.vtable().Compare)(self.attrs.as_raw(), raw(&ptheirs), matchtype, &mut v).map(|| v) }
    }
    fn GetUINT32(&self, guidkey: *const GUID) -> Result<u32> {
        let mut v = u32::default();
        unsafe { (self.attrs.vtable().GetUINT32)(self.attrs.as_raw(), guidkey, &mut v).map(|| v) }
    }
    fn GetUINT64(&self, guidkey: *const GUID) -> Result<u64> {
        let mut v = u64::default();
        unsafe { (self.attrs.vtable().GetUINT64)(self.attrs.as_raw(), guidkey, &mut v).map(|| v) }
    }
    fn GetDouble(&self, guidkey: *const GUID) -> Result<f64> {
        let mut v = f64::default();
        unsafe { (self.attrs.vtable().GetDouble)(self.attrs.as_raw(), guidkey, &mut v).map(|| v) }
    }
    fn GetGUID(&self, guidkey: *const GUID) -> Result<GUID> {
        let mut v = GUID::default();
        unsafe { (self.attrs.vtable().GetGUID)(self.attrs.as_raw(), guidkey, &mut v).map(|| v) }
    }
    fn GetStringLength(&self, guidkey: *const GUID) -> Result<u32> {
        let mut v = u32::default();
        unsafe { (self.attrs.vtable().GetStringLength)(self.attrs.as_raw(), guidkey, &mut v).map(|| v) }
    }
    fn GetString(&self, guidkey: *const GUID, pwszvalue: PWSTR, cchbufsize: u32, pcchlength: *mut u32) -> Result<()> {
        unsafe { (self.attrs.vtable().GetString)(self.attrs.as_raw(), guidkey, pwszvalue, cchbufsize, pcchlength).ok() }
    }
    fn GetAllocatedString(&self, guidkey: *const GUID, ppwszvalue: *mut PWSTR, pcchlength: *mut u32) -> Result<()> {
        unsafe { (self.attrs.vtable().GetAllocatedString)(self.attrs.as_raw(), guidkey, ppwszvalue, pcchlength).ok() }
    }
    fn GetBlobSize(&self, guidkey: *const GUID) -> Result<u32> {
        let mut v = u32::default();
        unsafe { (self.attrs.vtable().GetBlobSize)(self.attrs.as_raw(), guidkey, &mut v).map(|| v) }
    }
    fn GetBlob(&self, guidkey: *const GUID, pbuf: *mut u8, cbbufsize: u32, pcbblobsize: *mut u32) -> Result<()> {
        unsafe { (self.attrs.vtable().GetBlob)(self.attrs.as_raw(), guidkey, pbuf, cbbufsize, pcbblobsize).ok() }
    }
    fn GetAllocatedBlob(&self, guidkey: *const GUID, ppbuf: *mut *mut u8, pcbsize: *mut u32) -> Result<()> {
        unsafe { (self.attrs.vtable().GetAllocatedBlob)(self.attrs.as_raw(), guidkey, ppbuf, pcbsize).ok() }
    }
    fn GetUnknown(&self, guidkey: *const GUID, riid: *const GUID, ppv: *mut *mut c_void) -> Result<()> {
        unsafe { (self.attrs.vtable().GetUnknown)(self.attrs.as_raw(), guidkey, riid, ppv).ok() }
    }
    fn SetItem(&self, guidkey: *const GUID, value: *const PROPVARIANT) -> Result<()> {
        unsafe { (self.attrs.vtable().SetItem)(self.attrs.as_raw(), guidkey, value).ok() }
    }
    fn DeleteItem(&self, guidkey: *const GUID) -> Result<()> {
        unsafe { (self.attrs.vtable().DeleteItem)(self.attrs.as_raw(), guidkey).ok() }
    }
    fn DeleteAllItems(&self) -> Result<()> {
        unsafe { (self.attrs.vtable().DeleteAllItems)(self.attrs.as_raw()).ok() }
    }
    fn SetUINT32(&self, guidkey: *const GUID, unvalue: u32) -> Result<()> {
        unsafe { (self.attrs.vtable().SetUINT32)(self.attrs.as_raw(), guidkey, unvalue).ok() }
    }
    fn SetUINT64(&self, guidkey: *const GUID, unvalue: u64) -> Result<()> {
        unsafe { (self.attrs.vtable().SetUINT64)(self.attrs.as_raw(), guidkey, unvalue).ok() }
    }
    fn SetDouble(&self, guidkey: *const GUID, fvalue: f64) -> Result<()> {
        unsafe { (self.attrs.vtable().SetDouble)(self.attrs.as_raw(), guidkey, fvalue).ok() }
    }
    fn SetGUID(&self, guidkey: *const GUID, guidvalue: *const GUID) -> Result<()> {
        unsafe { (self.attrs.vtable().SetGUID)(self.attrs.as_raw(), guidkey, guidvalue).ok() }
    }
    fn SetString(&self, guidkey: *const GUID, wszvalue: &PCWSTR) -> Result<()> {
        unsafe { (self.attrs.vtable().SetString)(self.attrs.as_raw(), guidkey, *wszvalue).ok() }
    }
    fn SetBlob(&self, guidkey: *const GUID, pbuf: *const u8, cbbufsize: u32) -> Result<()> {
        unsafe { (self.attrs.vtable().SetBlob)(self.attrs.as_raw(), guidkey, pbuf, cbbufsize).ok() }
    }
    fn SetUnknown(&self, guidkey: *const GUID, punknown: Ref<IUnknown>) -> Result<()> {
        unsafe { (self.attrs.vtable().SetUnknown)(self.attrs.as_raw(), guidkey, raw(&punknown)).ok() }
    }
    fn LockStore(&self) -> Result<()> {
        unsafe { (self.attrs.vtable().LockStore)(self.attrs.as_raw()).ok() }
    }
    fn UnlockStore(&self) -> Result<()> {
        unsafe { (self.attrs.vtable().UnlockStore)(self.attrs.as_raw()).ok() }
    }
    fn GetCount(&self) -> Result<u32> {
        let mut v = u32::default();
        unsafe { (self.attrs.vtable().GetCount)(self.attrs.as_raw(), &mut v).map(|| v) }
    }
    fn GetItemByIndex(&self, unindex: u32, pguidkey: *mut GUID, pvalue: *mut PROPVARIANT) -> Result<()> {
        unsafe { (self.attrs.vtable().GetItemByIndex)(self.attrs.as_raw(), unindex, pguidkey, pvalue).ok() }
    }
    fn CopyAllItems(&self, pdest: Ref<IMFAttributes>) -> Result<()> {
        unsafe { (self.attrs.vtable().CopyAllItems)(self.attrs.as_raw(), raw(&pdest)).ok() }
    }
}
