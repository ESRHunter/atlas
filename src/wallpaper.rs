use crate::{config::Config, panel::Overlay};
use image::{ImageDecoder, ImageReader, RgbaImage};
use serde::Deserialize;
use smithay::{
    backend::{
        allocator::Fourcc,
        renderer::{
            element::{
                memory::{MemoryRenderBuffer, MemoryRenderBufferRenderElement},
                Kind,
            },
            gles::GlesRenderer,
        },
    },
    output::Output,
    utils::{Logical, Rectangle, Transform},
};
use std::{
    path::{Path, PathBuf},
    sync::mpsc::{self, Receiver, TryRecvError},
};

#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum Mode {
    #[default]
    Cover,
    Fit,
    Stretch,
}

const WAVES: &str = "wallpapers/atlas-waves.png";

fn resolve(base: &Path, name: &str) -> PathBuf {
    if name == "builtin" {
        let local = base.with_file_name(WAVES);
        if local.is_file() {
            return local;
        }
        return Path::new("/usr/local/share/atlas").join(WAVES);
    }
    if let Some(rel) = name.strip_prefix("~/") {
        if let Some(home) = std::env::var_os("HOME") {
            return PathBuf::from(home).join(rel);
        }
    }
    base.with_file_name(name)
}

fn load_file(path: &Path) -> Result<RgbaImage, String> {
    let decode = || -> image::ImageResult<RgbaImage> {
        let mut reader = ImageReader::open(path)?.with_guessed_format()?;
        let mut limits = image::Limits::default();
        limits.max_image_width = Some(16384);
        limits.max_image_height = Some(16384);
        limits.max_alloc = Some(256 * 1024 * 1024);
        reader.limits(limits);
        let mut decoder = reader.into_decoder()?;
        let (w, h) = decoder.dimensions();
        if w == 0 || h == 0 || u64::from(w) * u64::from(h) > 36_000_000 {
            return Err(std::io::Error::other("Недопустимый размер обоев, максимум 36 Мп").into());
        }
        let orientation = decoder.orientation()?;
        let mut image = image::DynamicImage::from_decoder(decoder)?;
        image.apply_orientation(orientation);
        if image.width().max(image.height()) > 4096 {
            image = image.thumbnail(4096, 4096);
        }
        Ok(image.into_rgba8())
    };
    decode().map_err(|e| format!("{} — {e}", path.display()))
}

pub fn validate(cfg: &Config) -> Result<(), String> {
    match cfg.wallpaper.as_str() {
        "" => Ok(()),
        name => load_file(&resolve(&cfg.appearance_path, name)).map(|_| ()),
    }
}

struct Texture {
    buffer: MemoryRenderBuffer,
    width: f64,
    height: f64,
}
#[derive(Default)]
pub struct Wallpaper {
    current: Option<Texture>,
    pending: Option<Receiver<Result<RgbaImage, String>>>,
}
impl Wallpaper {
    pub fn new(cfg: &Config) -> Self {
        let mut wallpaper = Self::default();
        wallpaper.reload(cfg);
        wallpaper
    }
    pub fn reload(&mut self, cfg: &Config) {
        if cfg.wallpaper.is_empty() {
            *self = Self::default();
            return;
        }
        let (tx, rx) = mpsc::channel();
        self.pending = Some(rx);
        let path = resolve(&cfg.appearance_path, &cfg.wallpaper);
        std::thread::spawn(move || {
            let result = load_file(&path);
            let _ = tx.send(result.map(|mut img| {
                for pixel in img.pixels_mut() {
                    let a = pixel[3] as u16;
                    if a != 255 {
                        for c in &mut pixel.0[..3] {
                            *c = ((*c as u16 * a + 127) / 255) as u8;
                        }
                    }
                }
                img
            }));
        });
    }
    fn poll(&mut self) {
        let Some(rx) = &self.pending else { return };
        match rx.try_recv() {
            Ok(Ok(img)) => {
                let (w, h) = img.dimensions();
                let buffer = MemoryRenderBuffer::from_slice(
                    img.as_raw(),
                    Fourcc::Abgr8888,
                    (w as i32, h as i32),
                    1,
                    Transform::Normal,
                    None,
                );
                self.current = Some(Texture {
                    buffer,
                    width: w as f64,
                    height: h as f64,
                });
            }
            Ok(Err(e)) => eprintln!("Обои: {e}"),
            Err(TryRecvError::Empty) => return,
            Err(TryRecvError::Disconnected) => eprintln!("Загрузка обоев прервана"),
        }
        self.pending = None;
    }
    pub fn element(
        &mut self,
        renderer: &mut GlesRenderer,
        output: &Output,
        mode: Mode,
    ) -> Option<Overlay> {
        self.poll();
        let texture = self.current.as_ref()?;
        let size = output.current_mode()?.size;
        let scale = output.current_scale().fractional_scale();
        let (src, dst) = layout(
            mode,
            texture.width,
            texture.height,
            size.w as f64,
            size.h as f64,
        );
        let logical = dst.size.downscale(scale).to_i32_round();
        MemoryRenderBufferRenderElement::from_buffer(
            renderer,
            (dst.loc.x, dst.loc.y),
            &texture.buffer,
            None,
            Some(src),
            Some(logical),
            Kind::Unspecified,
        )
        .ok()
        .map(Overlay::Panel)
    }
}

type Area = Rectangle<f64, Logical>;
fn layout(mode: Mode, iw: f64, ih: f64, w: f64, h: f64) -> (Area, Area) {
    let mut src = Area::from_size((iw, ih).into());
    let mut dst = Area::from_size((w, h).into());
    match mode {
        Mode::Cover => {
            let factor = (w / iw).max(h / ih);
            src.size = (w / factor, h / factor).into();
            src.loc = ((iw - src.size.w) / 2., (ih - src.size.h) / 2.).into();
        }
        Mode::Fit => {
            let factor = (w / iw).min(h / ih);
            dst.size = (iw * factor, ih * factor).into();
            dst.loc = ((w - dst.size.w) / 2., (h - dst.size.h) / 2.).into();
        }
        Mode::Stretch => {}
    }
    (src, dst)
}

// The picker runs outside the compositor. Validate before persisting a selection.
pub fn save(cfg: &Config, name: &str, mode: &str) -> Result<(), Box<dyn std::error::Error>> {
    use std::{fs, io::Write};
    if !matches!(mode, "cover" | "fit" | "stretch") {
        return Err("Режим обоев — cover, fit или stretch".into());
    }
    if !name.is_empty() {
        load_file(&resolve(&cfg.appearance_path, name))?;
    }
    let path = cfg.appearance_path.canonicalize()?;
    let text = fs::read_to_string(&path)?;
    let mut doc = text.parse::<toml_edit::DocumentMut>()?;
    for (key, value) in [("wallpaper", name), ("wallpaper_mode", mode)] {
        let mut updated = toml_edit::Value::from(value);
        if let Some(old) = doc.get(key).and_then(toml_edit::Item::as_value) {
            *updated.decor_mut() = old.decor().clone();
        }
        doc[key] = toml_edit::Item::Value(updated);
    }
    let tmp = path.with_file_name(format!(".atlas-{}.tmp", std::process::id()));
    let mut f = fs::File::create_new(&tmp)?;
    let result = (|| -> std::io::Result<()> {
        f.set_permissions(fs::metadata(&path)?.permissions())?;
        f.write_all(doc.to_string().as_bytes())?;
        f.sync_all()?;
        if fs::read_to_string(&path)? != text {
            return Err(std::io::Error::other(
                "Настройки изменились, повторите выбор",
            ));
        }
        fs::rename(&tmp, path)
    })();
    if result.is_err() {
        let _ = fs::remove_file(tmp);
    }
    result?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn packaged_waves_are_readable() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"));
        let path = resolve(&root.join("appearance.toml"), "builtin");
        assert_eq!(path, root.join(WAVES));
        assert_eq!(load_file(&path).unwrap().dimensions(), (2560, 1440));
    }

    #[test]
    fn installed_waves_for_separate_config() {
        assert_eq!(
            resolve(Path::new("/dev/null/appearance.toml"), "builtin"),
            Path::new("/usr/local/share/atlas/wallpapers/atlas-waves.png")
        );
    }

    #[test]
    fn center_crop_and_fit() {
        let (src, dst) = layout(Mode::Cover, 800., 400., 500., 500.);
        assert_eq!(src, Area::new((200., 0.).into(), (400., 400.).into()));
        assert_eq!(dst.size, (500., 500.).into());
        let (src, dst) = layout(Mode::Fit, 800., 400., 500., 500.);
        assert_eq!(src.size, (800., 400.).into());
        assert_eq!(dst, Area::new((0., 125.).into(), (500., 250.).into()));
    }
}
