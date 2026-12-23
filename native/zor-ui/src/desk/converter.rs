//! The desktop image converter imported by the gallery's `images` widget.
use crate::{
    app::{self, Ctx},
    filedrop::Receiver,
    gfx::{ico, txt, Align, Canvas, Color, R},
    log,
    tokens::{CARD_INSET, CHIP_EDGE_PAD, CHIP_H},
    win::{Btn, Input},
};
use image::{DynamicImage, ImageDecoder, ImageFormat, ImageReader};
use std::{
    ffi::OsString,
    fs::OpenOptions,
    io::{self, Cursor, Write},
    os::windows::ffi::OsStringExt,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};

pub const WIDTH: f32 = 284.0;
pub const HEIGHT: f32 = 260.0;
const DROP_H: f32 = 76.0; // the drop area of the plain card
const FORMAT_FIRST: u32 = 10;
pub const DROP: u32 = 1;
const BROWSE: u32 = 2;
const INPUT_EXTENSIONS: &[&str] = &["png", "jpg", "jpeg", "webp", "avif", "bmp", "gif", "tiff", "tif"];

#[derive(Clone, Copy)]
struct Format { label: &'static str, extension: &'static str, raster: Option<ImageFormat> }

const FORMATS: [Format; 7] = [
    Format { label: "PNG", extension: "png", raster: Some(ImageFormat::Png) },
    Format { label: "JPG", extension: "jpg", raster: Some(ImageFormat::Jpeg) },
    Format { label: "WebP", extension: "webp", raster: Some(ImageFormat::WebP) },
    Format { label: "AVIF", extension: "avif", raster: Some(ImageFormat::Avif) },
    Format { label: "BMP", extension: "bmp", raster: Some(ImageFormat::Bmp) },
    Format { label: "TIFF", extension: "tiff", raster: Some(ImageFormat::Tiff) },
    Format { label: "PDF", extension: "pdf", raster: None },
];

struct State {
    format: usize,
    status: Status,
    revision: u64,
}

enum Status { Ready, Choosing, Converting, Finished(String), Failed(String) }
impl Status {
    fn busy(&self) -> bool { matches!(self, Self::Choosing | Self::Converting) }
}

pub struct Converter(Arc<Mutex<State>>);

impl Converter {
    pub fn new() -> Self {
        log::line("image converter: opened");
        Self(Arc::new(Mutex::new(State { format: 2, status: Status::Ready, revision: 0 })))
    }

    pub fn key(&self) -> String { self.0.lock().unwrap().revision.to_string() }

    pub fn receiver(&self) -> Receiver {
        let state = self.0.clone();
        Box::new(move |files| start(&state, Some(files)))
    }

    pub fn input(&self, event: Input) {
        match event {
            Input::Files(DROP, paths) => start(&self.0, Some(paths)),
            Input::Click(BROWSE | DROP, Btn::Left) => start(&self.0, None),
            Input::Click(id, Btn::Left) if (FORMAT_FIRST..FORMAT_FIRST + FORMATS.len() as u32).contains(&id) => {
                let mut state = self.0.lock().unwrap();
                if !state.status.busy() {
                    state.format = (id - FORMAT_FIRST) as usize;
                    state.status = Status::Ready;
                    state.revision += 1;
                    log::line(&format!("image converter: selected {}", FORMATS[state.format].label));
                }
            }
            _ => {}
        }
    }

    pub fn paint(&self, c: &mut Canvas, cx: &Ctx, card: R) {
        let t = |name| cx.theme.c(name);
        self.draw(c, &Colors { fg: t("onSurface"), muted: t("onSurfaceVariant"), drop: t("surfaceContainerHighest"), hover: t("secondaryContainer"),
            button: t("surfaceContainer"), on: t("secondaryContainer"), on_ink: t("onSecondaryContainer"), error: t("error") }, card);
    }

    pub fn draw(&self, c: &mut Canvas, k: &Colors, card: R) {
        let state = self.0.lock().unwrap();
        let x = card.x + CARD_INSET;
        let y = card.y + CARD_INSET;
        let w = card.w - 2.0 * CARD_INSET;
        c.text("Image converter", R::new(x, y, w, 24.0), txt(16.0, 600), k.fg, Align::Left);

        // the drop area takes what the title and the buttons leave
        let drop = R::new(x, y + 24.0 + CHIP_EDGE_PAD, w, card.h - (HEIGHT - 8.0) + DROP_H);
        let (icon, message, color) = match &state.status {
            Status::Ready => ("image", "Drop images here", k.fg),
            Status::Choosing => ("folder_open", "Choose images in the file picker", k.fg),
            Status::Converting => ("sync", "Converting images…", k.fg),
            Status::Finished(s) => ("check_circle", s.as_str(), k.fg),
            Status::Failed(s) => ("error", s.as_str(), k.error),
        };
        let hovered = !state.status.busy() && c.hit(drop, DROP);
        c.rect(drop, 14.0, if hovered { k.hover } else { k.drop });
        c.icon(icon, R::new(drop.x + CARD_INSET, drop.y, 22.0, drop.h), ico(22.0, false), color);
        let text_w = drop.w - 2.0 * CARD_INSET - 22.0 - CHIP_EDGE_PAD;
        let text_h = c.g.measure_wrapped(message, txt(13.0, 500), text_w).min(drop.h - 2.0 * CARD_INSET);
        c.para(message, R::new(drop.x + CARD_INSET + 22.0 + CHIP_EDGE_PAD, drop.y + (drop.h - text_h) / 2.0, text_w, text_h),
            txt(13.0, 500), color, Align::Left);

        let label_y = drop.y + drop.h + CHIP_EDGE_PAD;
        c.text("Convert to", R::new(x, label_y, w, 20.0), txt(12.0, 500), k.muted, Align::Left);
        let row = label_y + 20.0 + CHIP_EDGE_PAD;
        let button_w = (w - 3.0 * CHIP_EDGE_PAD) / 4.0;
        for (index, format) in FORMATS.iter().enumerate() {
            let r = R::new(x + (index % 4) as f32 * (button_w + CHIP_EDGE_PAD),
                row + (index / 4) as f32 * (CHIP_H + CHIP_EDGE_PAD), button_w, CHIP_H);
            button(c, k, r, FORMAT_FIRST + index as u32, format.label, state.format == index, state.status.busy());
        }
        let browse = R::new(x + 3.0 * (button_w + CHIP_EDGE_PAD), row + CHIP_H + CHIP_EDGE_PAD, button_w, CHIP_H);
        button(c, k, browse, BROWSE, "Browse", false, state.status.busy());
    }
}

/// Text, small labels, the drop area, anything under the pointer, a button, the picked format and its text, and an error.
pub struct Colors { pub fg: Color, pub muted: Color, pub drop: Color, pub hover: Color, pub button: Color, pub on: Color, pub on_ink: Color, pub error: Color }

fn button(c: &mut Canvas, k: &Colors, r: R, id: u32, label: &str, selected: bool, busy: bool) {
    let hovered = !busy && c.hit(r, id);
    let (bg, fg) = if selected { (k.on, k.on_ink) } else if hovered { (k.hover, k.fg) } else { (k.button, k.muted) };
    c.rect(r, r.h / 2.0, bg);
    c.text(label, r, txt(12.0, if selected { 600 } else { 500 }), fg, Align::Center);
}

fn set_status(state: &Arc<Mutex<State>>, status: Status) {
    let mut state = state.lock().unwrap();
    state.status = status;
    state.revision += 1;
    drop(state);
    app::post(Box::new(|_| {}));
}

fn start(state: &Arc<Mutex<State>>, files: Option<Vec<PathBuf>>) {
    let format = {
        let mut state = state.lock().unwrap();
        if state.status.busy() {
            log::line("image converter: skipped request while busy");
            return;
        }
        state.status = if files.is_some() { Status::Converting } else { Status::Choosing };
        state.revision += 1;
        FORMATS[state.format]
    };
    app::post(Box::new(|_| {}));
    let worker_state = state.clone();
    if let Err(error) = std::thread::Builder::new().name("image-converter".into()).spawn(move || {
        let files = match files.map_or_else(choose_images, |files| Ok(Some(files))) {
            Ok(Some(files)) => files,
            Ok(None) => {
                log::line("image converter: file picker cancelled");
                return set_status(&worker_state, Status::Ready);
            }
            Err(error) => {
                log::line(&format!("image converter: file picker failed: {error}"));
                return set_status(&worker_state, Status::Failed("Couldn't open the file picker".into()));
            }
        };
        set_status(&worker_state, Status::Converting);
        set_status(&worker_state, convert_batch(files, format));
    }) {
        log::line(&format!("image converter: worker failed to start: {error}"));
        set_status(state, Status::Failed("Couldn't start conversion".into()));
    }
}

fn choose_images() -> windows::core::Result<Option<Vec<PathBuf>>> {
    use windows::{core::{w, HSTRING, PCWSTR}, Win32::{System::Com::{
        CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize, CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED,
    }, UI::{Shell::{Common::COMDLG_FILTERSPEC, FileOpenDialog, IFileOpenDialog, FOS_ALLOWMULTISELECT, FOS_FORCEFILESYSTEM, SIGDN_FILESYSPATH}, WindowsAndMessaging::GetForegroundWindow}}};

    unsafe {
        CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok()?;
        let result = (|| {
            let dialog: IFileOpenDialog = CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER)?;
            dialog.SetTitle(w!("Choose images to convert"))?;
            dialog.SetOptions(dialog.GetOptions()? | FOS_ALLOWMULTISELECT | FOS_FORCEFILESYSTEM)?;
            let patterns = HSTRING::from(INPUT_EXTENSIONS.iter().map(|ext| format!("*.{ext}")).collect::<Vec<_>>().join(";"));
            dialog.SetFileTypes(&[COMDLG_FILTERSPEC { pszName: w!("Images"), pszSpec: PCWSTR(patterns.as_ptr()) }])?;
            match dialog.Show(GetForegroundWindow()) {
                Err(error) if error.code().0 as u32 == 0x8007_04C7 => return Ok(None),
                result => result?,
            }
            let items = dialog.GetResults()?;
            let mut paths = Vec::new();
            for index in 0..items.GetCount()? {
                let path = items.GetItemAt(index)?.GetDisplayName(SIGDN_FILESYSPATH)?;
                paths.push(PathBuf::from(OsString::from_wide(path.as_wide())));
                CoTaskMemFree(Some(path.0.cast()));
            }
            Ok(Some(paths))
        })();
        CoUninitialize();
        result
    }
}

fn convert_batch(mut paths: Vec<PathBuf>, format: Format) -> Status {
    paths.retain(|path| {
        let supported = path.extension().and_then(|s| s.to_str())
            .is_some_and(|s| INPUT_EXTENSIONS.iter().any(|ext| s.eq_ignore_ascii_case(ext)));
        if !supported { log::line(&format!("image converter: skipped unsupported file {}", path.display())); }
        supported
    });
    if paths.is_empty() { return Status::Failed("Choose a supported image file".into()); }
    log::line(&format!("image converter: converting {} files to {}", paths.len(), format.label));
    if let Some(raster) = format.raster {
        let mut converted = 0;
        for path in &paths {
            match convert_image(path, raster, format.extension) {
                Ok(out) => {
                    converted += 1;
                    log::line(&format!("image converter: saved {}", out.display()));
                }
                Err(error) => log::line(&format!("image converter: {} failed: {error}", path.display())),
            }
        }
        return match converted {
            0 => Status::Failed("Conversion failed. Check the app log for details.".into()),
            n if n < paths.len() => Status::Failed(format!("Converted {n} of {} images. Check the app log.", paths.len())),
            1 => Status::Finished("Saved next to the original".into()),
            n => Status::Finished(format!("Saved {n} converted images")),
        };
    }
    match convert_pdf(&paths) {
        Ok(out) => {
            log::line(&format!("image converter: saved {} pages to {}", paths.len(), out.display()));
            Status::Finished(format!("Saved {}-page PDF", paths.len()))
        }
        Err(error) => {
            log::line(&format!("image converter: PDF failed: {error}"));
            Status::Failed("Couldn't save the PDF. Check the app log.".into())
        }
    }
}

fn decode(path: &Path) -> Result<DynamicImage, String> {
    let result = (|| -> Result<DynamicImage, String> {
        let reader = ImageReader::open(path).and_then(ImageReader::with_guessed_format).map_err(|e| e.to_string())?;
        if reader.format() == Some(ImageFormat::Avif) {
            let bytes = std::fs::read(path).map_err(|e| e.to_string())?;
            let image = imgalifier_avif::decode_avif(&bytes).map_err(|e| e.to_string())?;
            return image::RgbaImage::from_raw(image.width, image.height, image.data)
                .map(DynamicImage::from).ok_or_else(|| "Invalid AVIF pixel buffer".into());
        }
        let mut decoder = reader.into_decoder().map_err(|e| e.to_string())?;
        let orientation = decoder.orientation().map_err(|e| e.to_string())?;
        let mut image = DynamicImage::from_decoder(decoder).map_err(|e| e.to_string())?;
        image.apply_orientation(orientation);
        Ok(image)
    })();
    result.map_err(|error| format!("{}: {error}", path.display()))
}

fn convert_image(path: &Path, format: ImageFormat, extension: &str) -> Result<PathBuf, String> {
    let image = decode(path)?;
    let image = match format {
        ImageFormat::Jpeg => DynamicImage::ImageRgb8(on_white(image)),
        ImageFormat::Avif | ImageFormat::Bmp | ImageFormat::WebP => DynamicImage::ImageRgba8(image.into_rgba8()),
        ImageFormat::Png if matches!(image.color(), image::ColorType::Rgb32F | image::ColorType::Rgba32F) => {
            DynamicImage::ImageRgba16(image.into_rgba16())
        }
        _ => image,
    };
    let mut out = Cursor::new(Vec::new());
    image.write_to(&mut out, format).map_err(|e| e.to_string())?;
    save_output(path, "converted", extension, &out.into_inner()).map_err(|e| e.to_string())
}

fn on_white(image: DynamicImage) -> image::RgbImage {
    let rgba = image.into_rgba8();
    image::RgbImage::from_fn(rgba.width(), rgba.height(), |x, y| {
        let [r, g, b, opacity] = rgba.get_pixel(x, y).0;
        let alpha = u16::from(opacity);
        image::Rgb([r, g, b].map(|c| ((u16::from(c) * alpha + 255 * (255 - alpha) + 127) / 255) as u8))
    })
}

fn save_output(source: &Path, suffix: &str, ext: &str, bytes: &[u8]) -> io::Result<PathBuf> {
    let stem = source.file_stem().ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "missing file name"))?;
    for sequence in 1.. {
        let mut name = stem.to_os_string();
        name.push(if sequence == 1 { format!("_{suffix}.{ext}") } else { format!("_{suffix}_{sequence}.{ext}") });
        let out = source.with_file_name(name);
        match OpenOptions::new().write(true).create_new(true).open(&out) {
            Ok(mut file) => {
                if let Err(error) = file.write_all(bytes) {
                    drop(file);
                    if let Err(cleanup) = std::fs::remove_file(&out) {
                        log::line(&format!("image converter: could not remove partial {}: {cleanup}", out.display()));
                    }
                    return Err(error);
                }
                return Ok(out);
            }
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e),
        }
    }
    unreachable!()
}

fn convert_pdf(paths: &[PathBuf]) -> Result<PathBuf, String> {
    use flate2::{write::ZlibEncoder, Compression};
    use pdf_writer::{Content, Filter, Name, Pdf, Rect, Ref};

    let catalog = Ref::new(1);
    let pages = Ref::new(2);
    let page_id = |index: usize| Ref::new(3 + index as i32 * 3);
    let mut pdf = Pdf::new();
    pdf.catalog(catalog).pages(pages);
    pdf.pages(pages).kids((0..paths.len()).map(page_id)).count(paths.len() as i32);
    for (index, path) in paths.iter().enumerate() {
        let image = on_white(decode(path)?);
        let (width, height) = image.dimensions();
        let (page, stream, contents) = (page_id(index), Ref::new(page_id(index).get() + 1), Ref::new(page_id(index).get() + 2));
        let name = Name(b"Image");
        // Keep the aspect ratio, at 96 pixels/inch up to the PDF page size limit.
        let scale = 0.75_f32.min(14400.0 / width.max(height) as f32);
        let (w, h) = (width as f32 * scale, height as f32 * scale);
        pdf.page(page).parent(pages).media_box(Rect::new(0.0, 0.0, w, h))
            .contents(contents).resources().x_objects().pair(name, stream);
        let mut encoder = ZlibEncoder::new(Vec::new(), Compression::fast());
        encoder.write_all(image.as_raw()).map_err(|e| e.to_string())?;
        let compressed = encoder.finish().map_err(|e| e.to_string())?;
        let mut object = pdf.image_xobject(stream, &compressed);
        object.filter(Filter::FlateDecode);
        object.width(width as i32).height(height as i32).bits_per_component(8).color_space().device_rgb();
        drop(object);
        let mut content = Content::new();
        content.transform([w, 0.0, 0.0, h, 0.0, 0.0]).x_object(name);
        pdf.stream(contents, &content.finish());
    }
    let suffix = if paths.len() > 1 { "merged" } else { "converted" };
    save_output(&paths[0], suffix, "pdf", &pdf.finish()).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Fixtures(PathBuf);
    impl Fixtures {
        fn new() -> Self {
            let nonce = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
            let dir = std::env::temp_dir().join(format!("zorui-converter-{}-{nonce}", std::process::id()));
            std::fs::create_dir(&dir).unwrap();
            Self(dir)
        }

        fn png(&self, name: &str, size: (u32, u32)) -> PathBuf {
            let path = self.0.join(name);
            image::RgbaImage::from_pixel(size.0, size.1, image::Rgba([210, 70, 100, 170])).save(&path).unwrap();
            path
        }
    }
    impl Drop for Fixtures {
        fn drop(&mut self) { std::fs::remove_dir_all(&self.0).unwrap(); }
    }

    #[test]
    fn writes_each_raster_format_and_never_overwrites_existing_files() {
        let fixtures = Fixtures::new();
        let source = fixtures.0.join("gallery source.png");
        image::ImageBuffer::from_pixel(24, 16, image::Rgba([54000u16, 18000, 25700, 43700])).save(&source).unwrap();
        for format in FORMATS.into_iter().filter(|f| f.raster.is_some()) {
            let target = format.raster.unwrap();
            let out = convert_image(&source, target, format.extension).unwrap();
            let bytes = std::fs::read(&out).unwrap();
            assert_eq!(image::guess_format(&bytes).unwrap(), target);
            let decoded = decode(&out).unwrap();
            assert_eq!((decoded.width(), decoded.height()), (24, 16));
            let retry = convert_image(&source, target, format.extension).unwrap();
            assert_ne!(out, retry);
            assert_eq!(std::fs::read(out).unwrap(), bytes);
        }
    }

    #[test]
    fn converter_receives_a_batch_and_saves_a_page_per_image() {
        let fixtures = Fixtures::new();
        let first = fixtures.png("first.png", (24, 16));
        let second = fixtures.png("second.png", (32, 40));
        let tool = Converter::new();
        tool.input(Input::Click(FORMAT_FIRST + 6, Btn::Left));
        tool.receiver()(vec![first, second]);
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while tool.0.lock().unwrap().status.busy() && std::time::Instant::now() < deadline {
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        assert!(matches!(&tool.0.lock().unwrap().status, Status::Finished(message) if message == "Saved 2-page PDF"));
        let pdf = std::fs::read(fixtures.0.join("first_merged.pdf")).unwrap();
        let pdf = String::from_utf8_lossy(&pdf);
        assert!(pdf.starts_with("%PDF-"), "{pdf}");
        assert!(pdf.contains("/Count 2"));
        assert!(pdf.contains("/MediaBox [0 0 18 12]"));
        assert!(pdf.contains("/MediaBox [0 0 24 30]"));
    }

    #[test]
    fn failed_pdf_conversion_leaves_no_partial_output() {
        let fixtures = Fixtures::new();
        let first = fixtures.png("valid.png", (24, 16));
        let bad = fixtures.0.join("invalid.png");
        std::fs::write(&bad, "not a PNG").unwrap();
        assert!(convert_pdf(&[first, bad]).is_err());
        assert!(!fixtures.0.join("valid_merged.pdf").exists());
    }
}
