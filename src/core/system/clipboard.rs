//! What the clipboard holds, as a picture, text or files, and putting such things on it. A build without the desktop has none.

#[cfg(feature = "desktop")]
mod board {
    use std::path::PathBuf;

    fn open() -> Result<arboard::Clipboard, String> {
        arboard::Clipboard::new().map_err(|e| e.to_string())
    }

    pub fn image() -> Result<image::RgbaImage, String> {
        let img = open()?.get_image().map_err(|_| "The clipboard has no image".to_string())?;
        image::RgbaImage::from_raw(img.width as u32, img.height as u32, img.bytes.into_owned()).ok_or("bad clipboard image".into())
    }

    pub fn text() -> Result<String, String> {
        open()?.get_text().map_err(|e| e.to_string())
    }

    pub fn files() -> Result<Vec<PathBuf>, String> {
        open()?.get().file_list().map_err(|e| e.to_string())
    }

    pub fn put_image(img: image::RgbaImage) -> Result<(), String> {
        let (width, height) = (img.width() as usize, img.height() as usize);
        open()?.set_image(arboard::ImageData { width, height, bytes: std::borrow::Cow::Owned(img.into_raw()) }).map_err(|e| e.to_string())
    }

    pub fn put_text(text: String) -> Result<(), String> {
        open()?.set_text(text).map_err(|e| e.to_string())
    }

    pub fn put_files(files: &[PathBuf]) -> Result<(), String> {
        open()?.set().file_list(files).map_err(|e| e.to_string())
    }
}

#[cfg(not(feature = "desktop"))]
mod board {
    use std::path::PathBuf;

    const NONE: &str = "This computer runs Curio without a desktop, so it has no clipboard";

    pub fn image() -> Result<image::RgbaImage, String> {
        Err(NONE.into())
    }

    pub fn text() -> Result<String, String> {
        Err(NONE.into())
    }

    pub fn files() -> Result<Vec<PathBuf>, String> {
        Err(NONE.into())
    }

    pub fn put_image(_: image::RgbaImage) -> Result<(), String> {
        Err(NONE.into())
    }

    pub fn put_text(_: String) -> Result<(), String> {
        Err(NONE.into())
    }

    pub fn put_files(_: &[PathBuf]) -> Result<(), String> {
        Err(NONE.into())
    }
}

pub use board::{put_files, put_image, put_text};

pub fn clipboard_image_png() -> Result<Vec<u8>, String> {
    let mut out = Vec::new();
    image::DynamicImage::ImageRgba8(board::image()?).write_to(&mut std::io::Cursor::new(&mut out), image::ImageFormat::Png).map_err(|e| e.to_string())?;
    Ok(out)
}

pub fn clipboard_text() -> Option<String> {
    board::text().ok()
}

/// Files copied in a file manager (the clipboard's file list).
pub fn clipboard_files() -> Vec<String> {
    board::files().unwrap_or_default().into_iter().map(|p| p.to_string_lossy().to_string()).collect()
}
