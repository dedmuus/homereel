//! Moves a file to the Recycle Bin. Nothing here can delete a file for good.

use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};
use std::rc::Rc;

use windows::Win32::Foundation::E_ABORT;
use windows::Win32::System::Com::{
    CLSCTX_ALL, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx, CoTaskMemFree,
    CoUninitialize,
};
use windows::Win32::UI::Shell::{
    FOF_ALLOWUNDO, FOF_NO_UI, FOFX_EARLYFAILURE, FOFX_RECYCLEONDELETE, FileOperation,
    IFileOperation, IFileOperationProgressSink, IFileOperationProgressSink_Impl, IShellItem,
    SHCreateItemFromParsingName, SIGDN_FILESYSPATH, TSF_DELETE_RECYCLE_IF_POSSIBLE,
};
use windows::core::{HRESULT, HSTRING, PCWSTR, Ref, implement};

use crate::error::{AppError, Result};

/// Moves one file to the Recycle Bin, and returns where it is now. On a drive without a
/// Recycle Bin, Windows would delete the file for good, so there it is left alone.
///
/// Call it on a thread that is not the interface thread.
pub fn recycle(file: &Path) -> Result<PathBuf> {
    if !file.is_file() {
        return Err(AppError::NotRecycled("it was not found".into()));
    }
    // SAFETY: COM is started and ended on this thread, and nothing from it leaves `run`.
    unsafe {
        let started = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let result = run(file);
        if started.is_ok() {
            CoUninitialize();
        }
        result
    }
}

unsafe fn run(file: &Path) -> Result<PathBuf> {
    let watch = Rc::new(Watch::default());
    let sink: IFileOperationProgressSink = Sink(watch.clone()).into();
    // SAFETY: COM is running on this thread, and every value outlives the call it is given to.
    let done = unsafe {
        (|| {
            let work: IFileOperation = CoCreateInstance(&FileOperation, None, CLSCTX_ALL)?;
            work.SetOperationFlags(
                FOF_ALLOWUNDO | FOF_NO_UI | FOFX_RECYCLEONDELETE | FOFX_EARLYFAILURE,
            )?;
            let path = HSTRING::from(file);
            let item: IShellItem = SHCreateItemFromParsingName(&path, None)?;
            work.DeleteItem(&item, &sink)?;
            work.PerformOperations()
        })()
    };
    if watch.no_bin.get() {
        return Err(AppError::NoRecycleBin);
    }
    if let Some(place) = watch.place.take() {
        return Ok(place);
    }
    log::warn!("Recycling failed: {done:?}, {:?}", watch.result.get());
    Err(AppError::NotRecycled(
        "another app may be using it, or it is protected".into(),
    ))
}

#[derive(Default)]
struct Watch {
    no_bin: Cell<bool>,
    result: Cell<HRESULT>,
    place: RefCell<Option<PathBuf>>,
}

#[implement(IFileOperationProgressSink)]
struct Sink(Rc<Watch>);

type Item<'a> = Ref<'a, IShellItem>;
type Done = windows::core::Result<()>;

impl IFileOperationProgressSink_Impl for Sink_Impl {
    /// Windows asks here before each file. Without this flag it would delete the file for good.
    fn PreDeleteItem(&self, flags: u32, _: Item) -> Done {
        if flags & TSF_DELETE_RECYCLE_IF_POSSIBLE.0 as u32 == 0 {
            self.0.no_bin.set(true);
            return Err(E_ABORT.into());
        }
        Ok(())
    }

    /// `now` is the file in the Recycle Bin.
    fn PostDeleteItem(&self, _: u32, _: Item, result: HRESULT, now: Item) -> Done {
        self.0.result.set(result);
        if let Some(now) = now.as_ref()
            && result.is_ok()
        {
            // SAFETY: the name is a string made by Windows, which is freed once, after its use.
            unsafe {
                let name = now.GetDisplayName(SIGDN_FILESYSPATH)?;
                let place = PathBuf::from(name.to_hstring().to_os_string());
                CoTaskMemFree(Some(name.0.cast()));
                self.0.place.replace(Some(place));
            }
        }
        Ok(())
    }

    fn StartOperations(&self) -> Done {
        Ok(())
    }
    fn FinishOperations(&self, _: HRESULT) -> Done {
        Ok(())
    }
    fn PreRenameItem(&self, _: u32, _: Item, _: &PCWSTR) -> Done {
        Ok(())
    }
    fn PostRenameItem(&self, _: u32, _: Item, _: &PCWSTR, _: HRESULT, _: Item) -> Done {
        Ok(())
    }
    fn PreMoveItem(&self, _: u32, _: Item, _: Item, _: &PCWSTR) -> Done {
        Ok(())
    }
    fn PostMoveItem(&self, _: u32, _: Item, _: Item, _: &PCWSTR, _: HRESULT, _: Item) -> Done {
        Ok(())
    }
    fn PreCopyItem(&self, _: u32, _: Item, _: Item, _: &PCWSTR) -> Done {
        Ok(())
    }
    fn PostCopyItem(&self, _: u32, _: Item, _: Item, _: &PCWSTR, _: HRESULT, _: Item) -> Done {
        Ok(())
    }
    fn PreNewItem(&self, _: u32, _: Item, _: &PCWSTR) -> Done {
        Ok(())
    }
    fn PostNewItem(
        &self,
        _: u32,
        _: Item,
        _: &PCWSTR,
        _: &PCWSTR,
        _: u32,
        _: HRESULT,
        _: Item,
    ) -> Done {
        Ok(())
    }
    fn UpdateProgress(&self, _: u32, _: u32) -> Done {
        Ok(())
    }
    fn ResetTimer(&self) -> Done {
        Ok(())
    }
    fn PauseTimer(&self) -> Done {
        Ok(())
    }
    fn ResumeTimer(&self) -> Done {
        Ok(())
    }
}
