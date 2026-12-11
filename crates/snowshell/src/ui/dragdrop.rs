//! Files dragged onto the main window (OLE drag and drop).
//!
//! Unlike `WM_DROPFILES`, which only reports the drop itself, an OLE drop target
//! hears when a drag enters and leaves, so the drop area can light up while files
//! are held over the window. The shell's drop target helper draws Explorer's drag
//! image over the window, as in Explorer itself.
//!
//! The drop target only records what happens and posts a message: dropped paths
//! are handled after the drag ends, so the program the files come from is not held
//! up while confirmations are shown.

use std::cell::{Cell, RefCell};
use std::ffi::OsString;
use std::os::windows::ffi::OsStringExt;
use std::sync::atomic::{AtomicBool, Ordering};

use windows::Win32::Foundation::{HWND, LPARAM, POINT, POINTL, S_OK, WPARAM};
use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, CoCreateInstance, DVASPECT_CONTENT, FORMATETC, IDataObject, TYMED_HGLOBAL,
};
use windows::Win32::System::Ole::{
    CF_HDROP, DROPEFFECT, DROPEFFECT_COPY, DROPEFFECT_NONE, IDropTarget, IDropTarget_Impl, RegisterDragDrop,
    ReleaseStgMedium, RevokeDragDrop,
};
use windows::Win32::System::SystemServices::MODIFIERKEYS_FLAGS;
use windows::Win32::UI::Input::KeyboardAndMouse::IsWindowEnabled;
use windows::Win32::UI::Shell::{CLSID_DragDropHelper, DragQueryFileW, HDROP, IDropTargetHelper};
use windows::Win32::UI::WindowsAndMessaging::{PostMessageW, SendMessageW};
use windows::core::{Ref, implement};

thread_local! {
    /// Drops waiting for the window to handle them.
    static PENDING: RefCell<Vec<Vec<OsString>>> = const { RefCell::new(Vec::new()) };
    /// While set, drags are refused (a drop is being handled and may show dialogs).
    static BLOCKED: Cell<bool> = const { Cell::new(false) };
    /// The shell helper that draws Explorer's drag image; `None` if unavailable.
    /// Kept here because COM objects must be `Send + Sync` and the helper is not;
    /// OLE calls the drop target only on this (the UI) thread.
    static HELPER: RefCell<Option<IDropTargetHelper>> = const { RefCell::new(None) };
}

fn with_helper(f: impl FnOnce(&IDropTargetHelper)) {
    HELPER.with(|helper| {
        if let Some(helper) = helper.borrow().as_ref() {
            f(helper);
        }
    });
}

/// Messages the drop target sends to the window.
pub struct Messages {
    /// Sent when a drag of files enters (wParam 1) or leaves (wParam 0).
    pub hover: u32,
    /// Posted after files were dropped; read them with [`take_dropped`].
    pub dropped: u32,
}

/// Makes `hwnd` accept dragged files. OLE must be initialized on this thread.
pub fn register(hwnd: HWND, messages: Messages) -> windows::core::Result<()> {
    // SAFETY: creating the shell helper only needs COM on this thread; failing to
    // get it just means no drag image.
    let helper = unsafe { CoCreateInstance(&CLSID_DragDropHelper, None, CLSCTX_INPROC_SERVER) }.ok();
    HELPER.with(|cell| *cell.borrow_mut() = helper);
    let target: IDropTarget = DropTarget {
        hwnd: hwnd.0 as usize,
        messages,
        accepted: AtomicBool::new(false),
    }
    .into();
    // SAFETY: registers our own window; OLE keeps a reference to the target.
    unsafe { RegisterDragDrop(hwnd, &target) }
}

/// Stops accepting drags; call before the window is destroyed.
pub fn revoke(hwnd: HWND) {
    // SAFETY: revokes the registration made by `register`.
    let _ = unsafe { RevokeDragDrop(hwnd) };
    HELPER.with(|helper| helper.borrow_mut().take());
}

/// The oldest drop not handled yet.
pub fn take_dropped() -> Option<Vec<OsString>> {
    PENDING.with(|pending| {
        let mut pending = pending.borrow_mut();
        (!pending.is_empty()).then(|| pending.remove(0))
    })
}

/// Refuses drags until the guard is dropped.
pub struct Block {
    was: bool,
}

pub fn block() -> Block {
    Block {
        was: BLOCKED.with(|blocked| blocked.replace(true)),
    }
}

impl Drop for Block {
    fn drop(&mut self) {
        BLOCKED.with(|blocked| blocked.set(self.was));
    }
}

#[implement(IDropTarget)]
struct DropTarget {
    /// The window, as an integer: COM objects must be `Send + Sync`.
    hwnd: usize,
    messages: Messages,
    /// The current drag carries files and may be dropped.
    accepted: AtomicBool,
}

fn file_format() -> FORMATETC {
    FORMATETC {
        cfFormat: CF_HDROP.0,
        ptd: std::ptr::null_mut(),
        dwAspect: DVASPECT_CONTENT.0,
        lindex: -1,
        tymed: TYMED_HGLOBAL.0 as u32,
    }
}

fn has_files(data: &IDataObject) -> bool {
    // SAFETY: asks the data object about a format; no data is transferred.
    unsafe { data.QueryGetData(&file_format()) == S_OK }
}

/// Paths of the files in `data`.
fn dropped_paths(data: &IDataObject) -> Vec<OsString> {
    // SAFETY: the medium is released after the paths are copied out. The HDROP is
    // owned by the medium, so DragFinish must not be called on it.
    unsafe {
        let Ok(mut medium) = data.GetData(&file_format()) else {
            return Vec::new();
        };
        let drop = HDROP(medium.u.hGlobal.0);
        let count = DragQueryFileW(drop, u32::MAX, None);
        let mut paths = Vec::with_capacity(count as usize);
        for index in 0..count {
            let length = DragQueryFileW(drop, index, None) as usize;
            let mut buffer = vec![0u16; length + 1];
            let copied = DragQueryFileW(drop, index, Some(&mut buffer)) as usize;
            paths.push(OsString::from_wide(&buffer[..copied]));
        }
        ReleaseStgMedium(&mut medium);
        paths
    }
}

impl DropTarget_Impl {
    fn hwnd(&self) -> HWND {
        HWND(self.hwnd as *mut std::ffi::c_void)
    }

    fn effect(&self) -> DROPEFFECT {
        if self.accepted.load(Ordering::Relaxed) {
            DROPEFFECT_COPY
        } else {
            DROPEFFECT_NONE
        }
    }

    fn hover(&self, on: bool) {
        // SAFETY: a message to our own window, on its thread.
        unsafe { SendMessageW(self.hwnd(), self.messages.hover, Some(WPARAM(usize::from(on))), None) };
    }
}

fn point(pt: &POINTL) -> POINT {
    POINT { x: pt.x, y: pt.y }
}

impl IDropTarget_Impl for DropTarget_Impl {
    fn DragEnter(
        &self,
        data: Ref<IDataObject>,
        _keys: MODIFIERKEYS_FLAGS,
        pt: &POINTL,
        effect: *mut DROPEFFECT,
    ) -> windows::core::Result<()> {
        // A disabled window has a modal dialog open (message or file dialog).
        // SAFETY: queries our own window.
        let enabled = unsafe { IsWindowEnabled(self.hwnd()) }.as_bool();
        let accepted = enabled && !BLOCKED.with(Cell::get) && data.as_ref().is_some_and(has_files);
        self.accepted.store(accepted, Ordering::Relaxed);
        let effect_value = self.effect();
        // SAFETY: OLE passes a valid effect pointer.
        unsafe { *effect = effect_value };
        if let Some(data) = data.as_ref() {
            // SAFETY: the helper gets the same data and position as we do.
            with_helper(|helper| unsafe {
                let _ = helper.DragEnter(self.hwnd(), data, &point(pt), effect_value);
            });
        }
        if accepted {
            self.hover(true);
        }
        Ok(())
    }

    fn DragOver(&self, _keys: MODIFIERKEYS_FLAGS, pt: &POINTL, effect: *mut DROPEFFECT) -> windows::core::Result<()> {
        let effect_value = self.effect();
        // SAFETY: as in DragEnter.
        unsafe { *effect = effect_value };
        // SAFETY: as in DragEnter.
        with_helper(|helper| unsafe {
            let _ = helper.DragOver(&point(pt), effect_value);
        });
        Ok(())
    }

    fn DragLeave(&self) -> windows::core::Result<()> {
        // SAFETY: ends the helper's drag image.
        with_helper(|helper| unsafe {
            let _ = helper.DragLeave();
        });
        if self.accepted.swap(false, Ordering::Relaxed) {
            self.hover(false);
        }
        Ok(())
    }

    fn Drop(
        &self,
        data: Ref<IDataObject>,
        _keys: MODIFIERKEYS_FLAGS,
        pt: &POINTL,
        effect: *mut DROPEFFECT,
    ) -> windows::core::Result<()> {
        let accepted = self.accepted.swap(false, Ordering::Relaxed);
        let effect_value = if accepted { DROPEFFECT_COPY } else { DROPEFFECT_NONE };
        // SAFETY: as in DragEnter.
        unsafe { *effect = effect_value };
        if let Some(data) = data.as_ref() {
            // SAFETY: as in DragEnter.
            with_helper(|helper| unsafe {
                let _ = helper.Drop(data, &point(pt), effect_value);
            });
        }
        if !accepted {
            return Ok(());
        }
        self.hover(false);
        let paths = data.as_ref().map(dropped_paths).unwrap_or_default();
        if !paths.is_empty() {
            PENDING.with(|pending| pending.borrow_mut().push(paths));
            // SAFETY: posts to our own window.
            let _ = unsafe { PostMessageW(Some(self.hwnd()), self.messages.dropped, WPARAM(0), LPARAM(0)) };
        }
        Ok(())
    }
}
