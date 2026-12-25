//! macOS: the system's print panel, as a sheet on the window.

use anyhow::{Context as _, Result};
use gpui::Window;
use image::{DynamicImage, ImageFormat};
use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::{AnyThread, MainThreadMarker, MainThreadOnly};
use objc2_app_kit::{
    NSImage, NSImageScaling, NSImageView, NSPaperOrientation, NSPrintInfo, NSPrintOperation, NSPrintingPaginationMode,
    NSView,
};
use objc2_foundation::{NSCopying, NSData, NSPoint, NSRect, NSSize, NSString, NSURL};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};

use super::{Job, Outcome};

/// The window the sheet hangs on, by its content view.
#[derive(Clone, Copy)]
pub struct Owner(*mut AnyObject);

impl Owner {
    pub fn of(window: &Window) -> Owner {
        match HasWindowHandle::window_handle(window).map(|h| h.as_raw()) {
            Ok(RawWindowHandle::AppKit(handle)) => Owner(handle.ns_view.as_ptr().cast()),
            _ => Owner(std::ptr::null_mut()),
        }
    }
}

/// Shows the panel; the system takes it from there, and says itself what goes wrong.
/// Runs on the main thread, where the UI's tasks are.
pub async fn print(job: &Job, owner: Owner) -> Result<Outcome> {
    let main = MainThreadMarker::new().context("Printing has to start from the window.")?;
    // SAFETY: the view belongs to the window that asked, which is still open.
    let view: Option<Retained<NSView>> = unsafe { Retained::retain(owner.0.cast()) };
    let window = view.and_then(|view| view.window()).context("The window is gone.")?;
    let operation = operation(job, &NSPrintInfo::sharedPrintInfo().copy(), main)?;
    // SAFETY: no delegate, so nothing is called back.
    unsafe {
        operation.runOperationModalForWindow_delegate_didRunSelector_contextInfo(
            &window,
            None,
            None,
            std::ptr::null_mut(),
        )
    };
    // It is out of our hands: the panel may still be cancelled.
    Ok(Outcome::Cancelled)
}

/// One page with the picture filling it, on paper held along its longer side.
fn operation(job: &Job, info: &NSPrintInfo, main: MainThreadMarker) -> Result<Retained<NSPrintOperation>> {
    let (w, h) = job.pixels.dimensions();
    let mut png = std::io::Cursor::new(Vec::new());
    DynamicImage::ImageRgb8(job.pixels.clone()).write_to(&mut png, ImageFormat::Png)?;
    let image =
        NSImage::initWithData(NSImage::alloc(), &NSData::with_bytes(png.get_ref())).context("Can't make the page.")?;
    info.setOrientation(if w > h { NSPaperOrientation::Landscape } else { NSPaperOrientation::Portrait });
    info.setHorizontalPagination(NSPrintingPaginationMode::Fit);
    info.setVerticalPagination(NSPrintingPaginationMode::Fit);
    info.setHorizontallyCentered(true);
    info.setVerticallyCentered(true);
    let page = info.imageablePageBounds().size;
    let view = NSImageView::initWithFrame(
        NSImageView::alloc(main),
        NSRect::new(NSPoint::ZERO, NSSize::new(page.width, page.height)),
    );
    view.setImageScaling(NSImageScaling::ScaleProportionallyUpOrDown);
    view.setImage(Some(&image));
    let operation = NSPrintOperation::printOperationWithView_printInfo(&view, info);
    operation.setJobTitle(Some(&NSString::from_str(&job.title)));
    Ok(operation)
}

/// Prints to a file without asking, for the test in tests/print_macos.rs.
#[allow(dead_code)]
pub fn print_to_file(job: &Job, to: &std::path::Path) -> Result<bool> {
    use objc2_app_kit::{NSPrintJobSavingURL, NSPrintSaveJob};
    let main = MainThreadMarker::new().context("Not on the main thread")?;
    let info = NSPrintInfo::new();
    // SAFETY: the key takes a URL.
    unsafe {
        info.setJobDisposition(NSPrintSaveJob);
        let url = NSURL::fileURLWithPath(&NSString::from_str(&to.to_string_lossy()));
        info.dictionary().insert(NSPrintJobSavingURL, &url);
    }
    let operation = operation(job, &info, main)?;
    operation.setShowsPrintPanel(false);
    operation.setShowsProgressPanel(false);
    Ok(operation.runOperation())
}
