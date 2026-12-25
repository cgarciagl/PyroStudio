//! Copies or saves a chart drawn by the interface, as a PNG image.

use base64::Engine;
use std::sync::Mutex;

const PNG_MAGIC: &[u8] = b"\x89PNG\r\n\x1a\n";
/// A 4K chart at double resolution is well below this.
const MAX_BYTES: usize = 40 * 1024 * 1024;

/// On Linux the copied image lives as long as the program that offers it.
static CLIPBOARD: Mutex<Option<arboard::Clipboard>> = Mutex::new(None);

fn decode(png_base64: &str) -> Result<Vec<u8>, String> {
    let invalid = || crate::tr!("chart_image.invalid").to_string();
    if png_base64.len() > MAX_BYTES / 3 * 4 {
        return Err(invalid());
    }
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(png_base64)
        .map_err(|_| invalid())?;
    if bytes.starts_with(PNG_MAGIC) {
        Ok(bytes)
    } else {
        Err(invalid())
    }
}

/// Pixels of the image as RGBA, 8 bits each.
fn pixels(bytes: &[u8]) -> Result<arboard::ImageData<'static>, String> {
    let error = |e: png::DecodingError| crate::tr!("chart_image.copyError", error = e);
    let mut decoder = png::Decoder::new(std::io::Cursor::new(bytes));
    decoder.set_transformations(png::Transformations::ALPHA | png::Transformations::STRIP_16);
    let mut reader = decoder.read_info().map_err(error)?;
    let size = reader
        .output_buffer_size()
        .filter(|size| *size <= MAX_BYTES * 8)
        .ok_or_else(|| crate::tr!("chart_image.invalid").to_string())?;
    let mut buffer = vec![0; size];
    let info = reader.next_frame(&mut buffer).map_err(error)?;
    buffer.truncate(info.buffer_size());
    if info.color_type != png::ColorType::Rgba {
        return Err(crate::tr!("chart_image.invalid").into());
    }
    Ok(arboard::ImageData {
        width: info.width as usize,
        height: info.height as usize,
        bytes: buffer.into(),
    })
}

#[tauri::command]
pub async fn copy_chart_image(png_base64: String) -> Result<(), String> {
    tokio::task::spawn_blocking(move || {
        let image = pixels(&decode(&png_base64)?)?;
        let error = |e: arboard::Error| crate::tr!("chart_image.copyError", error = e);
        let mut guard = CLIPBOARD.lock().map_err(|e| e.to_string())?;
        if guard.is_none() {
            *guard = Some(arboard::Clipboard::new().map_err(error)?);
        }
        match guard.as_mut() {
            Some(clipboard) => clipboard.set_image(image).map_err(error),
            None => Ok(()),
        }
    })
    .await
    .map_err(|e| e.to_string())?
}

/// Asks where to save the image; `None` when the dialog is cancelled.
#[tauri::command]
pub async fn save_chart_image(
    png_base64: String,
    file_name: String,
) -> Result<Option<String>, String> {
    let bytes = decode(&png_base64)?;
    let file = rfd::AsyncFileDialog::new()
        .add_filter("PNG", &["png"])
        .set_file_name(safe_name(&file_name))
        .set_title(crate::tr!("chart_image.saveTitle"))
        .save_file()
        .await;
    let Some(file) = file else {
        return Ok(None);
    };
    let mut path = file.path().to_path_buf();
    if path.extension().is_none() {
        path.set_extension("png");
    }
    tokio::fs::write(&path, bytes)
        .await
        .map_err(|e| crate::tr!("chart_image.saveError", error = e))?;
    Ok(Some(path.to_string_lossy().to_string()))
}

/// Suggested name without characters that Windows rejects.
fn safe_name(name: &str) -> String {
    let clean: String = name
        .chars()
        .map(|c| match c {
            '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*' => '_',
            c if c.is_control() => '_',
            c => c,
        })
        .take(120)
        .collect();
    let stem = clean.trim().trim_end_matches('.');
    format!("{}.png", if stem.is_empty() { "chart" } else { stem })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_png() -> Vec<u8> {
        let mut bytes = Vec::new();
        let mut encoder = png::Encoder::new(&mut bytes, 2, 1);
        encoder.set_color(png::ColorType::Rgb);
        let mut writer = encoder.write_header().unwrap();
        writer.write_image_data(&[255, 0, 0, 0, 0, 255]).unwrap();
        writer.finish().unwrap();
        bytes
    }

    #[test]
    fn only_png_images_are_accepted() {
        let encode = |bytes: &[u8]| base64::engine::general_purpose::STANDARD.encode(bytes);
        assert!(decode(&encode(&sample_png())).is_ok());
        assert!(decode(&encode(b"#!/bin/sh")).is_err());
        assert!(decode("not base64!").is_err());
    }

    #[test]
    fn images_without_transparency_get_an_opaque_alpha() {
        let image = pixels(&sample_png()).unwrap();
        assert_eq!((image.width, image.height), (2, 1));
        assert_eq!(&image.bytes[..], &[255, 0, 0, 255, 0, 0, 255, 255]);
    }

    #[test]
    fn suggested_names_are_valid_everywhere() {
        assert_eq!(safe_name("ventas: total/día"), "ventas_ total_día.png");
        assert_eq!(safe_name(" .. "), "chart.png");
    }
}
