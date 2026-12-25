//! Windows: the common print dialog, on a thread of its own, then the page drawn
//! onto the printer in strips.

use anyhow::{Context as _, Result, anyhow, bail};
use gpui::Window;
use image::RgbImage;
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use windows::Win32::Foundation::{GlobalFree, HWND};
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::Storage::Xps::{DOCINFOW, EndDoc, EndPage, StartDocW, StartPage};
use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx, CoUninitialize};
use windows::Win32::UI::Controls::Dialogs::*;
use windows::core::PCWSTR;

use super::{Job, Outcome};
use crate::pdf::fitted;

/// Rows of the image handed to the printer at a time; some drivers fail on a whole photo.
const STRIP: usize = 256;

/// The window the dialog belongs to.
#[derive(Clone, Copy)]
pub struct Owner(isize);

impl Owner {
    pub fn of(window: &Window) -> Owner {
        match HasWindowHandle::window_handle(window).map(|h| h.as_raw()) {
            Ok(RawWindowHandle::Win32(handle)) => Owner(handle.hwnd.get()),
            _ => Owner(0),
        }
    }
}

pub async fn print(job: &Job, owner: Owner) -> Result<Outcome> {
    // The dialog runs its own message loop until it is answered.
    let job = Job { title: job.title.clone(), pixels: job.pixels.clone() };
    let (send, done) = flume::bounded(1);
    std::thread::Builder::new().name("print".into()).spawn(move || send.send(run(&job, owner)))?;
    done.recv_async().await.context("Printing stopped.")?
}

fn run(job: &Job, owner: Owner) -> Result<Outcome> {
    // SAFETY: COM is started for this thread and ended with it. The structure
    // is as the dialog wants it, and what it hands back is freed once.
    unsafe {
        let started = CoInitializeEx(None, COINIT_APARTMENTTHREADED).is_ok();
        let mut dialog = PRINTDLGEXW {
            lStructSize: size_of::<PRINTDLGEXW>() as u32,
            hwndOwner: HWND(owner.0 as *mut _),
            Flags: PD_RETURNDC | PD_NOSELECTION | PD_NOPAGENUMS | PD_NOCURRENTPAGE | PD_USEDEVMODECOPIESANDCOLLATE,
            nStartPage: START_PAGE_GENERAL,
            nCopies: 1,
            ..Default::default()
        };
        let asked = PrintDlgExW(&mut dialog);
        for handle in [dialog.hDevMode, dialog.hDevNames] {
            if !handle.is_invalid() {
                let _ = GlobalFree(Some(handle));
            }
        }
        let outcome = match asked {
            Err(err) => Err(anyhow!("Can't open the print dialog: {}", err.message())),
            Ok(()) if dialog.dwResultAction != PD_RESULT_PRINT => Ok(Outcome::Cancelled),
            Ok(()) if dialog.hDC.is_invalid() => Err(anyhow!("The printer didn't answer.")),
            Ok(()) => send(job, dialog.hDC).map(|()| Outcome::Sent),
        };
        if !dialog.hDC.is_invalid() {
            let _ = DeleteDC(dialog.hDC);
        }
        if started {
            CoUninitialize();
        }
        outcome
    }
}

/// SAFETY: `printer` is a printer's device context.
unsafe fn send(job: &Job, printer: HDC) -> Result<()> {
    let title: Vec<u16> = job.title.encode_utf16().chain([0]).collect();
    let document =
        DOCINFOW { cbSize: size_of::<DOCINFOW>() as i32, lpszDocName: PCWSTR(title.as_ptr()), ..Default::default() };
    unsafe {
        let page = (GetDeviceCaps(Some(printer), HORZRES), GetDeviceCaps(Some(printer), VERTRES));
        if StartDocW(printer, &document) <= 0 {
            bail!("The printer didn't take the page.");
        }
        let drawn = StartPage(printer) > 0 && draw(job, printer, page).is_ok() && EndPage(printer) > 0;
        if EndDoc(printer) <= 0 || !drawn {
            bail!("The printer stopped before the page was done.");
        }
    }
    Ok(())
}

/// Draws the image as large as fits a page of this many dots.
fn draw(job: &Job, onto: HDC, page: (i32, i32)) -> Result<()> {
    let area = (page.0 as f64, page.1 as f64);
    let image = job.along(area);
    let image: &RgbImage = image.as_ref();
    let (w, h) = image.dimensions();
    let (x, y, dw, dh) = fitted((w, h), area);
    let row = |line: usize| (y + dh * line as f64 / h as f64).round() as i32;
    let (left, right) = (x.round() as i32, (x + dw).round() as i32);
    // SAFETY: each strip's pixels are as many as its header says.
    unsafe {
        SetStretchBltMode(onto, HALFTONE);
        let _ = SetBrushOrgEx(onto, 0, 0, None);
        for (i, strip) in image.as_raw().chunks(STRIP * w as usize * 3).enumerate() {
            let rows = strip.len() / (w as usize * 3);
            let bgrx: Vec<u8> = strip.as_chunks::<3>().0.iter().flat_map(|&[r, g, b]| [b, g, r, 255]).collect();
            let header = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: w as i32,
                    // From the top down.
                    biHeight: -(rows as i32),
                    biPlanes: 1,
                    biBitCount: 32,
                    biCompression: BI_RGB.0,
                    ..Default::default()
                },
                ..Default::default()
            };
            let (top, bottom) = (row(i * STRIP), row(i * STRIP + rows));
            let done = StretchDIBits(
                onto,
                left,
                top,
                right - left,
                bottom - top,
                0,
                0,
                w as i32,
                rows as i32,
                Some(bgrx.as_ptr().cast()),
                &header,
                DIB_RGB_COLORS,
                SRCCOPY,
            );
            if done == 0 && bottom > top {
                bail!("The printer refused part of the page.");
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::Rgb;

    /// The page on a bitmap in place of a printer.
    #[test]
    fn the_page_has_the_picture_in_the_middle() {
        let pixels = RgbImage::from_fn(40, 600, |_, y| if y < 300 { Rgb([220, 20, 20]) } else { Rgb([20, 20, 220]) });
        let job = Job { title: "a".into(), pixels };
        let (w, h) = (300, 300);
        // SAFETY: a bitmap in memory, selected for as long as it is drawn on.
        unsafe {
            let dc = CreateCompatibleDC(None);
            let header = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: w,
                    biHeight: -h,
                    biPlanes: 1,
                    biBitCount: 32,
                    ..Default::default()
                },
                ..Default::default()
            };
            let mut bits = std::ptr::null_mut();
            let bitmap = CreateDIBSection(Some(dc), &header, DIB_RGB_COLORS, &mut bits, None, 0).unwrap();
            let before = SelectObject(dc, bitmap.into());
            draw(&job, dc, (w, h)).unwrap();
            let _ = GdiFlush();
            let at = |x: usize, y: usize| {
                let p = std::slice::from_raw_parts(bits.cast::<u8>().add((y * w as usize + x) * 4), 3);
                [p[2], p[1], p[0]]
            };
            assert_eq!(at(150, 40), [220, 20, 20]);
            assert_eq!(at(150, 260), [20, 20, 220]);
            assert_eq!(at(100, 150), [0, 0, 0], "beside the picture");
            // No gap where the strips meet.
            assert!((0..300).all(|y| at(150, y) != [0, 0, 0]));
            SelectObject(dc, before);
            let _ = DeleteObject(bitmap.into());
            let _ = DeleteDC(dc);
        }
    }
}
