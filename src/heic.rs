//! HEIC photos, through the decoder each system has: WIC on Windows, ImageIO on
//! macOS, libheif on Linux (found when it is needed, so Still runs without it).
//! HEIC's video coding is patented, which is why none can be built in; where
//! it is missing, the error names what to install.

use anyhow::Result;

use crate::heif::Found;

pub fn decode(bytes: &[u8]) -> Result<Found> {
    system::decode(bytes)
}

#[cfg(windows)]
mod system {
    use anyhow::{Context as _, Result, anyhow};
    use image::{DynamicImage, RgbaImage};
    use windows::Win32::Graphics::Imaging::*;
    use windows::Win32::System::Com::*;

    use crate::document::Pose;
    use crate::heif::{self, Found};

    const MISSING: &str = "Windows needs two free add-ons to open HEIC photos. Install \"HEIF Image Extension\" and \
                           \"HEVC Video Extensions\" from the Microsoft Store, then open the photo again.";

    pub fn decode(bytes: &[u8]) -> Result<Found> {
        let len = u32::try_from(bytes.len()).context("The file is too large.")?;
        // SAFETY: COM is started on this thread first, and `bytes` outlives the
        // stream over it, which ends with this function.
        let (rgba, w, h) = unsafe {
            // Fails harmlessly where the thread has it started another way.
            let started = CoInitializeEx(None, COINIT_MULTITHREADED).is_ok();
            let decoded = (|| {
                let factory: IWICImagingFactory =
                    CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)?;
                let stream = factory.CreateStream()?;
                stream.InitializeFromMemory(std::slice::from_raw_parts(bytes.as_ptr(), len as usize))?;
                let decoder =
                    factory.CreateDecoderFromStream(&stream, std::ptr::null(), WICDecodeMetadataCacheOnDemand)?;
                let frame = decoder.GetFrame(0)?;
                let rgba = factory.CreateFormatConverter()?;
                rgba.Initialize(
                    &frame,
                    &GUID_WICPixelFormat32bppRGBA,
                    WICBitmapDitherTypeNone,
                    None,
                    0.,
                    WICBitmapPaletteTypeCustom,
                )?;
                let (mut w, mut h) = (0, 0);
                rgba.GetSize(&mut w, &mut h)?;
                let mut pixels = vec![0u8; w as usize * h as usize * 4];
                rgba.CopyPixels(std::ptr::null(), w * 4, &mut pixels)?;
                windows::core::Result::Ok((pixels, w, h))
            })();
            if started {
                CoUninitialize();
            }
            decoded.map_err(|err| describe(&err))?
        };
        let heif::Notes { pose, icc, exif } = heif::notes(bytes);
        // The decoder turns the picture itself: a quarter turn shows in its sides.
        let turned = heif::stored_size(bytes).is_none_or(|stored| pose.size(stored) == (w, h));
        let image = RgbaImage::from_raw(w, h, rgba).context("The photo has the wrong size.")?;
        Ok(Found { image: opaque(image), pose: if turned { Pose::UPRIGHT } else { pose }, icc, exif })
    }

    fn describe(err: &windows::core::Error) -> anyhow::Error {
        // No component for the file, or none for the video coding inside it.
        const MISSING_CODES: [u32; 5] = [0x88982f50, 0x88982f8b, 0xc00d5212, 0xc00d36b4, 0x80040154];
        if MISSING_CODES.contains(&(err.code().0 as u32)) {
            return anyhow!(MISSING);
        }
        anyhow!("Windows can't decode this photo: {}", err.message().trim_end())
    }

    /// Photos have no transparency; without it they save in more formats.
    fn opaque(image: RgbaImage) -> DynamicImage {
        let image = DynamicImage::ImageRgba8(image);
        let solid = image.as_bytes().as_chunks::<4>().0.iter().all(|p| p[3] == 255);
        if solid { DynamicImage::ImageRgb8(image.into_rgb8()) } else { image }
    }
}

#[cfg(target_os = "macos")]
mod system {
    use anyhow::{Context as _, Result};
    use image::{DynamicImage, RgbaImage};
    use objc2_core_foundation::{
        CFBoolean, CFData, CFDictionary, CFRetained, CFString, CFType, CGPoint, CGRect, CGSize,
    };
    use objc2_core_graphics::{
        CGBitmapContextCreate, CGColorSpace, CGColorSpaceModel, CGContext, CGImage, CGImageAlphaInfo, kCGColorSpaceSRGB,
    };
    use objc2_image_io::{
        CGImageSource, kCGImageSourceCreateThumbnailFromImageAlways, kCGImageSourceCreateThumbnailWithTransform,
    };

    use crate::document::Pose;
    use crate::heif::{self, Found};

    pub fn decode(bytes: &[u8]) -> Result<Found> {
        const DAMAGED: &str = "macOS can't decode this photo. The file may be damaged.";
        let data = CFData::from_bytes(bytes);
        // SAFETY: plain calls into ImageIO and Core Graphics with valid objects;
        // the pixel buffer is as large as the context says and outlives it.
        unsafe {
            let source = CGImageSource::with_data(&data, None).context(DAMAGED)?;
            // As large as the photo itself, and turned the right way up.
            let yes: &CFType = CFBoolean::new(true).as_ref();
            let options: CFRetained<CFDictionary<CFString, CFType>> = CFDictionary::from_slices(
                &[kCGImageSourceCreateThumbnailFromImageAlways, kCGImageSourceCreateThumbnailWithTransform],
                &[yes, yes],
            );
            let image = source.thumbnail_at_index(0, Some(options.as_opaque())).context(DAMAGED)?;
            let (w, h) = (CGImage::width(Some(&image)), CGImage::height(Some(&image)));
            // Its own colors, unless they aren't red, green and blue.
            let own =
                CGImage::color_space(Some(&image)).filter(|s| CGColorSpace::model(Some(s)) == CGColorSpaceModel::RGB);
            let space = own.or_else(|| CGColorSpace::with_name(Some(kCGColorSpaceSRGB))).context(DAMAGED)?;
            let mut rgba = vec![0u8; w * h * 4];
            let context = CGBitmapContextCreate(
                rgba.as_mut_ptr().cast(),
                w,
                h,
                8,
                w * 4,
                Some(&space),
                CGImageAlphaInfo::PremultipliedLast.0,
            )
            .context(DAMAGED)?;
            CGContext::draw_image(
                Some(&context),
                CGRect::new(CGPoint::ZERO, CGSize::new(w as f64, h as f64)),
                Some(&image),
            );
            drop(context);
            let solid = rgba.as_chunks::<4>().0.iter().all(|p| p[3] == 255);
            for p in rgba.as_chunks_mut::<4>().0.iter_mut().filter(|p| !matches!(p[3], 0 | 255)) {
                let alpha = p[3] as u32;
                p[..3].iter_mut().for_each(|c| *c = ((*c as u32 * 255 + alpha / 2) / alpha).min(255) as u8);
            }
            let image = DynamicImage::ImageRgba8(RgbaImage::from_raw(w as u32, h as u32, rgba).context(DAMAGED)?);
            Ok(Found {
                image: if solid { DynamicImage::ImageRgb8(image.into_rgb8()) } else { image },
                pose: Pose::UPRIGHT,
                icc: CGColorSpace::icc_data(Some(&space)).map(|icc| icc.to_vec()),
                exif: heif::notes(bytes).exif,
            })
        }
    }
}

#[cfg(not(any(windows, target_os = "macos")))]
mod system {
    use std::ffi::{CStr, c_char, c_int, c_void};
    use std::ptr::null_mut;

    use anyhow::{Context as _, Result, anyhow, bail};
    use image::{DynamicImage, RgbImage, RgbaImage};
    use libloading::Library;

    use crate::document::Pose;
    use crate::heif::{self, Found};

    /// libheif's error: 0, or what went wrong, more closely, and in words.
    #[repr(C)]
    #[derive(Clone, Copy)]
    struct Fault {
        code: c_int,
        sub: c_int,
        message: *const c_char,
    }

    const NO_CODEC: [c_int; 2] = [3000, 3003];
    const RGB: c_int = 1;
    const PACKED_RGB: c_int = 10;
    const PACKED_RGBA: c_int = 11;
    const PACKED: c_int = 10;

    /// Calls a function of the library by its C signature.
    macro_rules! call {
        ($lib:expr, $name:literal, ($($arg:expr => $kind:ty),*) $(-> $back:ty)?) => {{
            let function: libloading::Symbol<unsafe extern "C" fn($($kind),*) $(-> $back)?> =
                $lib.get(concat!($name, "\0").as_bytes()).context("This libheif is too old.")?;
            function($($arg),*)
        }};
    }

    /// Frees something of the library's when it goes out of use.
    struct Held<'a>(&'a Library, &'static str, *mut c_void);

    impl Drop for Held<'_> {
        fn drop(&mut self) {
            // SAFETY: the name is the function that frees this kind of thing.
            unsafe {
                if let Ok(free) = self.0.get::<unsafe extern "C" fn(*mut c_void)>(self.1.as_bytes()) {
                    free(self.2);
                }
            }
        }
    }

    pub fn decode(bytes: &[u8]) -> Result<Found> {
        // SAFETY: libheif's documented calls with their C signatures. `bytes`
        // outlives the context that reads them, and what the library returns is
        // copied out before it is freed.
        unsafe {
            let lib = Library::new("libheif.so.1").map_err(|_| anyhow!(missing()))?;
            let context = call!(lib, "heif_context_alloc", () -> *mut c_void);
            if context.is_null() {
                bail!("There isn't enough memory for this photo.");
            }
            let context = Held(&lib, "heif_context_free\0", context);
            check(call!(lib, "heif_context_read_from_memory_without_copy",
                (context.2 => *mut c_void, bytes.as_ptr().cast() => *const c_void, bytes.len() => usize, null_mut() => *const c_void) -> Fault))?;
            let mut handle = null_mut();
            check(call!(lib, "heif_context_get_primary_image_handle",
                (context.2 => *mut c_void, &mut handle => *mut *mut c_void) -> Fault))?;
            let handle = Held(&lib, "heif_image_handle_release\0", handle);
            let alpha = call!(lib, "heif_image_handle_has_alpha_channel", (handle.2 => *mut c_void) -> c_int) != 0;
            let mut image = null_mut();
            check(call!(lib, "heif_decode_image",
                (handle.2 => *mut c_void, &mut image => *mut *mut c_void, RGB => c_int,
                 if alpha { PACKED_RGBA } else { PACKED_RGB } => c_int, null_mut() => *const c_void) -> Fault))?;
            let image = Held(&lib, "heif_image_release\0", image);
            let w = call!(lib, "heif_image_get_width", (image.2 => *mut c_void, PACKED => c_int) -> c_int);
            let h = call!(lib, "heif_image_get_height", (image.2 => *mut c_void, PACKED => c_int) -> c_int);
            let mut stride: c_int = 0;
            let plane = call!(lib, "heif_image_get_plane_readonly",
                (image.2 => *mut c_void, PACKED => c_int, &mut stride => *mut c_int) -> *const u8);
            let row = w.max(0) as usize * if alpha { 4 } else { 3 };
            if plane.is_null() || w <= 0 || h <= 0 || (stride as usize) < row {
                bail!("The photo has the wrong size.");
            }
            let pixels: Vec<u8> = (0..h as usize)
                .flat_map(|y| std::slice::from_raw_parts(plane.add(y * stride as usize), row).iter().copied())
                .collect();
            let (w, h) = (w as u32, h as u32);
            let image = if alpha {
                RgbaImage::from_raw(w, h, pixels).map(DynamicImage::ImageRgba8)
            } else {
                RgbImage::from_raw(w, h, pixels).map(DynamicImage::ImageRgb8)
            };
            let heif::Notes { icc, exif, .. } = heif::notes(bytes);
            // It comes out upright.
            Ok(Found { image: image.context("The photo has the wrong size.")?, pose: Pose::UPRIGHT, icc, exif })
        }
    }

    fn check(fault: Fault) -> Result<()> {
        if fault.code == 0 {
            return Ok(());
        }
        if NO_CODEC.contains(&fault.sub) {
            bail!(missing());
        }
        // SAFETY: a text of the library's own that is never freed.
        let why = (!fault.message.is_null()).then(|| unsafe { CStr::from_ptr(fault.message) }.to_string_lossy());
        bail!("The photo looks damaged: {}.", why.as_deref().unwrap_or("it can't be read").trim_end_matches('.'))
    }

    /// What to install, by the names this Linux has for it.
    fn missing() -> String {
        let release = std::fs::read_to_string("/etc/os-release").unwrap_or_default();
        format!("Opening HEIC photos on Linux needs a decoder. {} Then open the photo again.", packages(&release))
    }

    fn packages(release: &str) -> &'static str {
        let is = |name: &str| {
            release
                .lines()
                .filter_map(|line| line.strip_prefix("ID=").or_else(|| line.strip_prefix("ID_LIKE=")))
                .any(|ids| ids.trim_matches('"').split(' ').any(|id| id == name))
        };
        if is("debian") || is("ubuntu") {
            "Install the packages libheif1 and libheif-plugin-libde265 (older versions have the second in the first)."
        } else if is("fedora") || is("rhel") {
            "Install the packages libheif and libheif-freeworld (the second comes from RPM Fusion)."
        } else if is("suse") || is("opensuse") {
            "Install the packages libheif1 and libde265-0 (from the Packman repository)."
        } else if is("arch") || is("alpine") {
            "Install the packages libheif and libde265."
        } else {
            "Install libheif with its libde265 decoder."
        }
    }

    #[test]
    fn names_what_to_install() {
        assert!(packages("NAME=Mint\nID=linuxmint\nID_LIKE=\"ubuntu debian\"\n").contains("libheif-plugin-libde265"));
        assert!(packages("ID=fedora\n").contains("libheif-freeworld"));
        assert!(packages("ID=arch").contains("libde265"));
        assert!(packages("").contains("libheif"));
    }
}

#[cfg(test)]
mod tests {
    use crate::source::{Format, Source};

    /// Where the system can decode HEIC, the photo is right; where it can't, the
    /// error says what to do about it.
    #[test]
    fn a_heic_photo_or_what_is_missing() {
        match Source::from_bytes(include_bytes!("../tests/data/turned.heic").to_vec()) {
            Ok(source) => {
                assert_eq!((source.format, source.size), (Format::Heic, (48, 64)));
                let shown = source.whole().unwrap().image().to_rgb8();
                // Red, green, blue, white, turned right: blue, red above white, green.
                for (x, y, high) in [(10, 10, [0, 0, 1]), (40, 10, [1, 0, 0]), (10, 50, [1, 1, 1]), (40, 50, [0, 1, 0])]
                {
                    let found = shown.get_pixel(x, y).0;
                    assert!(
                        found.iter().zip(high).all(|(c, high)| if high == 1 { *c > 200 } else { *c < 90 }),
                        "{x},{y}: {found:?}"
                    );
                }
                assert!(source.exif.is_some());
            }
            Err(err) => {
                // macOS always has one, and the CI machine for Linux.
                let there = cfg!(target_os = "macos") || std::env::var_os("STILL_HAS_HEIC").is_some();
                assert!(!there, "{err}");
                assert!(err.to_string().to_lowercase().contains("install"), "{err}");
            }
        }
    }
}
