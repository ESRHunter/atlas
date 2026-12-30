use crate::Atlas;
use smithay::{
    backend::{
        allocator::Fourcc,
        renderer::{
            gles::{GlesRenderer, GlesTarget},
            ExportMem,
        },
    },
    output::Output,
    utils::{Rectangle, Transform},
};
use std::{
    fs,
    io::BufWriter,
    path::PathBuf,
    time::{SystemTime, UNIX_EPOCH},
};

type Mapping = <GlesRenderer as ExportMem>::TextureMapping;

impl Atlas {
    pub fn capture(
        &mut self,
        output: &Output,
        renderer: &mut GlesRenderer,
        frame: &GlesTarget<'_>,
    ) -> Option<Mapping> {
        if self.screenshot.as_ref() != Some(output) {
            return None;
        }
        self.screenshot = None;
        let size = output.current_mode().unwrap().size;
        let region = Rectangle::from_size((size.w, size.h).into());
        match renderer.copy_framebuffer(frame, region, Fourcc::Abgr8888) {
            Ok(mapping) => Some(mapping),
            Err(e) => {
                eprintln!("Снимок экрана: {e}");
                None
            }
        }
    }
}

// Mapping switches the EGL context to a surfaceless target. Present first.
pub fn finish(output: &Output, renderer: &mut GlesRenderer, capture: Option<Mapping>) {
    if let Some(mapping) = capture {
        if let Err(e) = save(output, renderer, mapping) {
            eprintln!("Снимок экрана: {e}");
        }
    }
}

fn save(
    output: &Output,
    renderer: &mut GlesRenderer,
    mapping: Mapping,
) -> Result<(), Box<dyn std::error::Error>> {
    let size = output.current_mode().unwrap().size;
    let pixels = renderer.map_texture(&mapping)?;
    let stride = size.w as usize * 4;
    let mut image = Vec::with_capacity(pixels.len());
    for row in 0..size.h as usize {
        let y = if output.current_transform() == Transform::Flipped180 {
            size.h as usize - 1 - row
        } else {
            row
        };
        image.extend_from_slice(&pixels[y * stride..(y + 1) * stride]);
    }
    let dir = std::env::var_os("XDG_PICTURES_DIR")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join("Pictures")))
        .ok_or("HOME")?
        .join("Atlas");
    fs::create_dir_all(&dir)?;
    let path = dir.join(format!(
        "Atlas-{}.png",
        SystemTime::now().duration_since(UNIX_EPOCH)?.as_millis()
    ));
    std::thread::spawn(move || {
        let write = || -> Result<(), Box<dyn std::error::Error>> {
            let file = fs::File::create_new(&path)?;
            let mut encoder = png::Encoder::new(BufWriter::new(file), size.w as u32, size.h as u32);
            encoder.set_color(png::ColorType::Rgba);
            let mut writer = encoder.write_header()?;
            writer.write_image_data(&image)?;
            writer.finish()?;
            Ok(())
        };
        match write() {
            Ok(()) => println!("Снимок сохранён в {}", path.display()),
            Err(e) => eprintln!("Ошибка записи снимка: {e}"),
        }
    });
    Ok(())
}
