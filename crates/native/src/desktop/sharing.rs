//! Explorer file drops and user-invoked Windows sharing. The phone never gets
//! a Windows path. The Windows share picker always requires a destination.
use super::*;
use std::{
    ffi::OsString,
    os::windows::ffi::OsStringExt,
    path::{Path, PathBuf},
};
use windows::{
    ApplicationModel::DataTransfer::{DataRequest, DataRequestedEventArgs, DataTransferManager},
    Foundation::TypedEventHandler,
    Storage::{IStorageItem, StorageFile},
    Win32::{
        System::{
            Com::{CLSCTX_INPROC_SERVER, CoCreateInstance, CoTaskMemFree, IDataObject},
            Ole::DROPEFFECT_COPY,
        },
        UI::Shell::*,
    },
    core::{Interface, PCWSTR, factory},
};
use windows_collections::IIterable;

pub(super) struct Share(DataTransferManager, i64);
impl Drop for Share {
    fn drop(&mut self) {
        let _ = self.0.RemoveDataRequested(self.1);
    }
}

// A manually picked path and a dropped one share the same trust boundary.
// Reject device namespaces, network paths and relative paths.
fn local_file(path: &Path) -> bool {
    matches!(path.components().next(), Some(std::path::Component::Prefix(p)) if matches!(p.kind(), std::path::Prefix::Disk(_)))
        && path.is_absolute()
        && path.file_name().is_some()
}

struct Files(HDROP);
impl Drop for Files {
    fn drop(&mut self) {
        unsafe { DragFinish(self.0) }
    }
}
impl Files {
    fn paths(&self) -> Option<Vec<PathBuf>> {
        unsafe {
            let n = DragQueryFileW(self.0, u32::MAX, None);
            if !(1..=32).contains(&n) {
                return None;
            }
            let mut paths = Vec::new();
            for i in 0..n {
                let len = DragQueryFileW(self.0, i, None);
                if !(1..32767).contains(&len) {
                    return None;
                }
                let mut name = vec![0; len as usize + 1];
                if DragQueryFileW(self.0, i, Some(&mut name)) != len {
                    return None;
                }
                let path = PathBuf::from(OsString::from_wide(&name[..len as usize]));
                if !local_file(&path) {
                    return None;
                }
                paths.push(path);
            }
            Some(paths)
        }
    }
}

fn fill(request: &DataRequest, paths: &[PathBuf]) -> Result<()> {
    let mut items = Vec::new();
    for path in paths {
        let file = StorageFile::GetFileFromPathAsync(&HSTRING::from(path.as_os_str()))?.join()?;
        items.push(Some(file.cast::<IStorageItem>()?));
    }
    let data = request.Data()?;
    data.Properties()?.SetTitle(&HSTRING::from("DeviceSteer"))?;
    data.SetStorageItems(&IIterable::<IStorageItem>::from(items), true)
}
fn share(hwnd: HWND, paths: Vec<PathBuf>, failure: HSTRING) -> Result<Share> {
    let interop = factory::<DataTransferManager, IDataTransferManagerInterop>()?;
    let manager: DataTransferManager = unsafe { interop.GetForWindow(hwnd)? };
    let paths = std::sync::Mutex::new(Some(paths));
    let token = manager.DataRequested(&TypedEventHandler::<
        DataTransferManager,
        DataRequestedEventArgs,
    >::new(move |_, args| {
        let request = args.ok()?.Request()?;
        let Some(files) = paths.lock().unwrap_or_else(|e| e.into_inner()).take() else {
            return request.FailWithDisplayText(&failure);
        };
        let deferral = request.GetDeferral()?;
        let fail = failure.clone();
        // Never block the window's STA on an asynchronous file operation.
        std::thread::spawn(move || {
            let initialized = unsafe { RoInitialize(RO_INIT_MULTITHREADED) }.is_ok();
            if !initialized || fill(&request, &files).is_err() {
                let _ = request.FailWithDisplayText(&fail);
            }
            let _ = deferral.Complete();
            drop((request, deferral));
            if initialized {
                unsafe {
                    RoUninitialize();
                }
            }
        });
        Ok(())
    }))?;
    let registration = Share(manager, token);
    unsafe {
        interop.ShowShareUIForWindow(hwnd)?;
    }
    Ok(registration)
}

pub(super) fn fail() {
    APP.with(|slot| {
        if let Ok(mut a) = slot.try_borrow_mut()
            && let Some(a) = a.as_mut()
        {
            a.note(a.lang.t("p5.fileError").into());
        }
    });
}
pub(super) fn receive(hwnd: HWND, handle: HDROP) {
    let files = Files(handle);
    let Some(paths) = files.paths() else {
        return fail();
    };
    drop(files);
    let Some((lang, key, direct)) = APP.with(|slot| {
        let mut guard = slot.try_borrow_mut().ok()?;
        let a = guard.as_mut()?;
        if a.covered() || (!a.ui.live() && !a.ui.idle()) || a.finger || a.right {
            return None;
        }
        a.disarm();
        a.cut_wheel();
        let can_copy = a.ui.live()
            && !a.ui.view_only
            && !a.ui.locked
            && !a.ui.paused
            && paths.len() == 1
            && crate::capture::files::eligible(&paths[0]);
        Some((a.lang.clone(), (a.generation, a.epoch), can_copy))
    }) else {
        return;
    };
    // No item goes directly to the iPhone on drop. Ask for the intended action.
    let menu = unsafe { CreatePopupMenu() };
    let Ok(menu) = menu else {
        return fail();
    };
    let mut pos = POINT::default();
    let selected = unsafe {
        let _ = GetCursorPos(&mut pos);
        let name = paths[0]
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .replace('&', "&&");
        let desc = if paths.len() == 1 {
            name
        } else {
            format!("{}  +{}", name, paths.len() - 1)
        };
        let _ = AppendMenuW(menu, MF_STRING | MF_GRAYED, 0, &HSTRING::from(desc));
        if direct {
            let _ = AppendMenuW(menu, MF_STRING, 1, &HSTRING::from(lang.t("p5.toPhone")));
        }
        let _ = AppendMenuW(menu, MF_STRING, 2, &HSTRING::from(lang.t("p5.share")));
        let _ = AppendMenuW(menu, MF_STRING, 3, &HSTRING::from(lang.t("common.cancel")));
        let selected = TrackPopupMenu(
            menu,
            TPM_RETURNCMD | TPM_NONOTIFY,
            pos.x,
            pos.y,
            None,
            hwnd,
            None,
        )
        .0;
        let _ = DestroyMenu(menu);
        selected
    };
    if selected == 1 && direct {
        APP.with(|slot| {
            if let Ok(mut guard) = slot.try_borrow_mut()
                && let Some(a) = guard.as_mut()
                && a.ui.live()
                && !a.covered()
                && !a.ui.view_only
                && !a.ui.locked
                && !a.ui.paused
                && (a.generation, a.epoch) == key
            {
                a.send(Input::Capture(Command::DropFile(paths[0].clone())));
            }
        });
    } else if selected == 2 {
        let ready = APP.with(|slot| {
            let Ok(mut guard) = slot.try_borrow_mut() else {
                return false;
            };
            let Some(app) = guard.as_mut() else {
                return false;
            };
            if app.hwnd != hwnd {
                return false;
            }
            app.share = None;
            true
        });
        if !ready {
            return;
        }
        match share(hwnd, paths, HSTRING::from(lang.t("p5.fileError"))) {
            Ok(subscription) => APP.with(|slot| {
                if let Ok(mut guard) = slot.try_borrow_mut()
                    && let Some(a) = guard.as_mut()
                {
                    a.share = Some(subscription);
                }
            }),
            Err(_) => fail(),
        }
    }
}

pub(super) fn shell(hwnd: HWND, uri: PCWSTR) -> bool {
    unsafe { ShellExecuteW(Some(hwnd), w!("open"), uri, None, None, SW_SHOWNORMAL).0 as isize > 32 }
}

pub(super) fn export(hwnd: HWND, path: &Path) -> Result<()> {
    let file = HSTRING::from(path.as_os_str());
    let mut point = POINT::default();
    unsafe {
        GetCursorPos(&mut point)?;
        if DragDetect(hwnd, point).as_bool() {
            let item: IShellItem = SHCreateItemFromParsingName(&file, None)?;
            let data: IDataObject = item.BindToHandler(None, &BHID_DataObject)?;
            let _ = SHDoDragDrop(Some(hwnd), &data, None, DROPEFFECT_COPY)?;
            Ok(())
        } else {
            // cidl=0 selects the complete path in its parent Explorer window.
            let pidl = ILCreateFromPathW(&file);
            if pidl.is_null() {
                return Err(windows::core::Error::from_hresult(E_FAIL));
            }
            let result = SHOpenFolderAndSelectItems(pidl, None, 0);
            CoTaskMemFree(Some(pidl.cast()));
            result
        }
    }
}

/// Shell drag may run a nested message loop. Release the app borrow first.
pub(super) fn try_export(hwnd: HWND, p: LPARAM) -> bool {
    let path = APP.with(|slot| {
        let guard = slot.try_borrow().ok()?;
        let a = guard.as_ref()?;
        if a.covered()
            || !a.ui.live()
            || a.ui.floating
            || a.ui.locked
            || a.ui.paused
            || a.right
            || a.finger
        {
            return None;
        }
        let x = (p.0 as i16) as f32 / a.scale;
        let y = ((p.0 >> 16) as i16) as f32 / a.scale;
        if a.view.hit(x, y) == Some(Action::Export) {
            a.ui.exported.clone()
        } else {
            None
        }
    });
    let Some(path) = path else {
        return false;
    };
    if export(hwnd, &path).is_err() {
        fail();
    }
    true
}

pub(super) const QUICK_SHARE: u32 = WM_APP + 87;
impl App {
    fn may_share(&self) -> bool {
        self.ui.live()
            && !self.covered()
            && !self.ui.audio_only
            && !self.ui.locked
            && !self.ui.paused
            && !self.exiting
            && !self.minimized
            && !self.finger
            && !self.right
    }
    pub(super) fn quick_share(&mut self) {
        if self.may_share() {
            self.disarm();
            self.cut_wheel();
            unsafe {
                let _ = PostMessageW(
                    Some(self.hwnd),
                    QUICK_SHARE,
                    WPARAM(self.generation),
                    LPARAM(self.epoch as isize),
                );
            }
        }
    }
}

fn choose_file(hwnd: HWND) -> Result<Option<PathBuf>> {
    unsafe {
        let dialog: IFileOpenDialog =
            CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER)?;
        dialog.SetOptions(
            dialog.GetOptions()?
                | FOS_FILEMUSTEXIST
                | FOS_FORCEFILESYSTEM
                | FOS_DONTADDTORECENT
                | FOS_NOCHANGEDIR,
        )?;
        dialog.SetFileTypes(&[Common::COMDLG_FILTERSPEC {
            pszName: w!("Images and UTF-8 text"),
            pszSpec: w!("*.png;*.jpg;*.jpeg;*.txt;*.md;*.csv"),
        }])?;
        dialog.SetTitle(w!("Copy file contents to the iPhone clipboard"))?;
        dialog.SetOkButtonLabel(w!("Copy to iPhone"))?;
        if let Err(e) = dialog.Show(Some(hwnd)) {
            if e.code() == windows::core::HRESULT::from_win32(ERROR_CANCELLED.0) {
                return Ok(None);
            }
            return Err(e);
        }
        let name = dialog.GetResult()?.GetDisplayName(SIGDN_FILESYSPATH)?;
        let path = PathBuf::from(name.to_hstring().to_os_string());
        CoTaskMemFree(Some(name.0.cast()));
        if !local_file(&path) || !crate::capture::files::eligible(&path) {
            return Err(windows::core::Error::from_hresult(E_INVALIDARG));
        }
        Ok(Some(path))
    }
}

// These actions are single transfers only. Ongoing sync stays opt-in in Settings.
pub(super) fn quick_menu(hwnd: HWND, generation: usize, epoch: usize) {
    let same =
        |a: &App| a.hwnd == hwnd && a.generation == generation && a.epoch == epoch && a.may_share();
    let Some((read_only, revision)) = APP.with(|slot| {
        let g = slot.try_borrow().ok()?;
        let a = g.as_ref().filter(|a| same(a))?;
        Some((a.ui.view_only, a.input_revision))
    }) else {
        return;
    };
    let selected = unsafe {
        let Ok(menu) = CreatePopupMenu() else {
            return fail();
        };
        let mut pos = POINT::default();
        let _ = GetCursorPos(&mut pos);
        let _ = AppendMenuW(menu, MF_STRING | MF_GRAYED, 0, w!("From iPhone"));
        let _ = AppendMenuW(menu, MF_STRING, 1, w!("Copy to PC clipboard"));
        let _ = AppendMenuW(menu, MF_STRING, 2, w!("Save copied item to Downloads"));
        let _ = AppendMenuW(menu, MF_SEPARATOR, 0, None);
        if read_only {
            let _ = AppendMenuW(
                menu,
                MF_STRING | MF_GRAYED,
                0,
                w!("Turn off View only to send to iPhone"),
            );
        } else {
            let _ = AppendMenuW(menu, MF_STRING | MF_GRAYED, 0, w!("To iPhone clipboard"));
            let _ = AppendMenuW(menu, MF_STRING, 3, w!("Copy PC clipboard to iPhone"));
            let _ = AppendMenuW(menu, MF_STRING, 4, w!("Choose an image or text file…"));
        }
        let choice = TrackPopupMenu(
            menu,
            TPM_RETURNCMD | TPM_NONOTIFY,
            pos.x,
            pos.y,
            None,
            hwnd,
            None,
        )
        .0;
        let _ = DestroyMenu(menu);
        choice
    };
    let command = match selected {
        1 => Command::Receive,
        2 => Command::Export,
        3 if !read_only => Command::Send,
        4 if !read_only => match choose_file(hwnd) {
            Ok(Some(path)) => Command::DropFile(path),
            Ok(None) => return,
            Err(_) => return fail(),
        },
        _ => return,
    };
    // A native picker runs a nested message loop. A lock or reconnection
    // invalidates the user's original choice even if the same phone is back.
    APP.with(|slot| {
        if let Ok(mut g) = slot.try_borrow_mut()
            && let Some(a) = g.as_mut()
            && same(a)
            && revision == a.input_revision
            && !(a.ui.view_only && selected >= 3)
        {
            if selected == 2 {
                a.ui.exported = None;
            }
            a.send(Input::Capture(command));
            a.redraw();
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::System::Memory::*;

    // Build the Unicode DROPFILES memory block sent by Explorer. No real files,
    // clipboard or phone are needed to exercise DragQueryFileW and DragFinish.
    fn dropped(names: &[&str]) -> Files {
        let paths: Vec<u16> = names
            .iter()
            .flat_map(|name| name.encode_utf16().chain([0]))
            .chain([0])
            .collect();
        let offset = size_of::<DROPFILES>();
        unsafe {
            let block =
                GlobalAlloc(GMEM_MOVEABLE | GMEM_ZEROINIT, offset + paths.len() * 2).unwrap();
            let ptr = GlobalLock(block).cast::<u8>();
            assert!(!ptr.is_null());
            ptr.cast::<DROPFILES>().write(DROPFILES {
                pFiles: offset as u32,
                fWide: true.into(),
                ..Default::default()
            });
            ptr.add(offset)
                .cast::<u16>()
                .copy_from_nonoverlapping(paths.as_ptr(), paths.len());
            let _ = GlobalUnlock(block);
            Files(HDROP(block.0))
        }
    }

    #[test]
    fn quick_transfers_require_an_active_unlocked_phone_and_no_gesture() {
        let mut a = App::new(
            HWND_MESSAGE,
            Preferences::read(&serde_json::Value::Null),
            1.,
        );
        assert!(!a.may_share());
        a.ui.mode = Mode::Live;
        assert!(a.may_share());
        a.ui.locked = true;
        assert!(!a.may_share());
        a.ui.locked = false;
        a.finger = true;
        assert!(!a.may_share());
        a.finger = false;
        a.ui.paused = true;
        assert!(!a.may_share());
        a.ui.paused = false;
        a.inactive = true;
        a.prefs.privacy = true;
        assert!(!a.may_share());
    }

    #[test]
    fn explorer_keeps_unicode_and_limits_drops_to_local_paths() {
        let names = [r"C:\Photos\🍎 & tea.jpg", r"D:\a b.pdf"];
        assert_eq!(dropped(&names).paths().unwrap(), names.map(PathBuf::from));
        for path in [
            r"\\server\share\example.png",
            r"\\?\C:\note.txt",
            "a.txt",
            r"C:note.txt",
        ] {
            assert!(dropped(&[path]).paths().is_none());
        }
        assert_eq!(dropped(&[r"C:\a.txt"; 32]).paths().unwrap().len(), 32);
        assert!(dropped(&[r"C:\a.txt"; 33]).paths().is_none());
    }
}
