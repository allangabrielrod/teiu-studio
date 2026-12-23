//! The icon of the running app. Installers, shortcuts and Finder keep the bundled one, and
//! quitting brings it back.

use tauri::WebviewWindow;

/// Far above a 512 px icon of flat pixel art.
const MAX_BYTES: usize = 1024 * 1024;

fn check_png(bytes: &[u8]) -> Result<(), String> {
    if bytes.len() <= MAX_BYTES && bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        Ok(())
    } else {
        Err("The app icon must be a PNG image.".into())
    }
}

/// Synchronous, so it runs on the main thread, as AppKit requires.
#[tauri::command]
pub fn set_app_icon(window: WebviewWindow, png: Vec<u8>) -> Result<(), String> {
    check_png(&png)?;
    apply(&window, &png)
}

/// The dock icon belongs to the application: `set_icon` does nothing on macOS.
#[cfg(target_os = "macos")]
fn apply(_window: &WebviewWindow, png: &[u8]) -> Result<(), String> {
    use objc2::{AllocAnyThread, MainThreadMarker};
    use objc2_app_kit::{NSApplication, NSImage};
    use objc2_foundation::NSData;

    let main = MainThreadMarker::new().ok_or("Not on the main thread.")?;
    let image = NSImage::initWithData(NSImage::alloc(), &NSData::with_bytes(png))
        .ok_or("The icon could not be read.")?;
    // SAFETY: the image is valid; only passing none is in doubt.
    unsafe { NSApplication::sharedApplication(main).setApplicationIconImage(Some(&image)) };
    Ok(())
}

#[cfg(not(target_os = "macos"))]
fn apply(window: &WebviewWindow, png: &[u8]) -> Result<(), String> {
    let image = tauri::image::Image::from_bytes(png).map_err(|e| e.to_string())?;
    window.set_icon(image).map_err(|e| e.to_string())?;
    #[cfg(windows)]
    set_taskbar_icon(window, png)?;
    Ok(())
}

/// `set_icon` changes only the small icon; the taskbar and Alt+Tab show the big one.
#[cfg(windows)]
fn set_taskbar_icon(window: &WebviewWindow, png: &[u8]) -> Result<(), String> {
    use std::sync::atomic::{AtomicPtr, Ordering};
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        CreateIconFromResourceEx, DestroyIcon, ICON_BIG, LR_DEFAULTCOLOR, SendMessageW, WM_SETICON,
    };

    /// The icon this function set last, to free it once replaced.
    static CURRENT: AtomicPtr<core::ffi::c_void> = AtomicPtr::new(std::ptr::null_mut());

    let hwnd = window.hwnd().map_err(|e| e.to_string())?.0;
    // SAFETY: `png` outlives the call, which copies it; its length fits, being capped.
    let icon = unsafe {
        CreateIconFromResourceEx(
            png.as_ptr(),
            png.len() as u32,
            1,
            0x0003_0000,
            0,
            0,
            LR_DEFAULTCOLOR,
        )
    };
    if icon.is_null() {
        return Err("The icon could not be read.".into());
    }
    // SAFETY: both handles are valid, and the old icon is no longer on the window.
    unsafe {
        SendMessageW(hwnd, WM_SETICON, ICON_BIG as usize, icon as isize);
        let old = CURRENT.swap(icon, Ordering::Relaxed);
        if !old.is_null() {
            DestroyIcon(old);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const PNG: &[u8] = include_bytes!("../icons/32x32.png");

    #[test]
    fn a_png_is_accepted() {
        // Act
        let checked = check_png(PNG);

        // Assert
        assert_eq!(checked, Ok(()));
    }

    #[test]
    fn another_kind_of_file_is_refused() {
        // Act
        let checked = check_png(b"<svg/>");

        // Assert
        assert!(checked.is_err());
    }

    #[test]
    fn an_oversized_image_is_refused() {
        // Arrange
        let mut bytes = PNG.to_vec();
        bytes.resize(MAX_BYTES + 1, 0);

        // Act
        let checked = check_png(&bytes);

        // Assert
        assert!(checked.is_err());
    }

    #[test]
    fn the_bundled_png_fills_the_tile() {
        // Arrange
        let image = tauri::image::Image::from_bytes(PNG).unwrap();
        // Second column, halfway down: empty if the icon had the macOS margin.
        let pixel = (16 * image.width() + 1) as usize;

        // Act
        let alpha = image.rgba()[pixel * 4 + 3];

        // Assert
        assert_eq!(alpha, 255);
    }
}
