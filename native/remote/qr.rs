//! QR payloads are WireGuard client profiles. No private field enters the webview.
use super::{config, Result, Zeroizing};
use image::{io::Reader, ImageFormat};
use std::io::Cursor;

const MAX_SIDE: u32 = 4096;
const MAX_INPUT: u64 = 12 * 1024 * 1024;

fn decode(w: usize, h: usize, pixels: &[u8]) -> Result<config::Import> {
    if w < 21 || h < 21 || w.max(h) > MAX_SIDE as usize || pixels.len() != w * h {
        return Err("qr");
    }
    let mut reader = quircs::Quirc::default();
    let mut codes = reader
        .identify(w, h, pixels)
        .flatten()
        .filter_map(|c| c.decode().ok());
    let payload = Zeroizing::new(codes.next().ok_or("qr")?.payload);
    if codes.next().is_some() {
        return Err("qr-many");
    }
    config::parse(std::str::from_utf8(&payload).map_err(|_| "config")?)
}

fn picture(bytes: &[u8]) -> Result<config::Import> {
    if bytes.len() as u64 > MAX_INPUT {
        return Err("qr");
    }
    let mut reader = Reader::new(Cursor::new(bytes))
        .with_guessed_format()
        .map_err(|_| "qr")?;
    if !matches!(reader.format(), Some(ImageFormat::Png | ImageFormat::Jpeg)) {
        return Err("qr");
    }
    let mut limits = image::io::Limits::default();
    limits.max_image_width = Some(MAX_SIDE);
    limits.max_image_height = Some(MAX_SIDE);
    limits.max_alloc = Some(96 * 1024 * 1024);
    reader.limits(limits);
    let gray = reader.decode().map_err(|_| "qr")?.into_luma8();
    let (w, h) = gray.dimensions();
    decode(w as usize, h as usize, &Zeroizing::new(gray.into_raw()))
}

pub(super) fn read(path: Option<std::path::PathBuf>) -> Result<config::Import> {
    if let Some(path) = path {
        if !path.is_absolute() || path.to_string_lossy().starts_with(r"\\") {
            return Err("qr");
        }
        let bytes = Zeroizing::new(super::read_limited(&path, MAX_INPUT).map_err(|_| "qr")?);
        return picture(&bytes);
    }
    // Clipboard access is only requested by an explicit "Paste QR" click.
    let mut clipboard = arboard::Clipboard::new().map_err(|_| "qr-clipboard")?;
    let image = clipboard.get_image().map_err(|_| "qr-clipboard")?;
    let (w, h) = (image.width, image.height);
    if w.max(h) > MAX_SIDE as usize || image.bytes.len() != w * h * 4 {
        return Err("qr");
    }
    let bytes = Zeroizing::new(image.bytes.into_owned());
    let gray = Zeroizing::new(
        bytes
            .chunks_exact(4)
            .map(|p| {
                ((77 * u32::from(p[0]) + 150 * u32::from(p[1]) + 29 * u32::from(p[2])) >> 8) as u8
            })
            .collect::<Vec<_>>(),
    );
    decode(w, h, &gray)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::remote::{Engine, STANDARD};
    use qrcode::{Color, QrCode};

    fn render(raw: &str) -> image::GrayImage {
        let code = QrCode::new(raw).unwrap();
        let size = (code.width() + 8) * 5;
        image::GrayImage::from_fn(size as u32, size as u32, |x, y| {
            let (x, y) = (x as usize / 5, y as usize / 5);
            let black = x >= 4
                && y >= 4
                && x < code.width() + 4
                && y < code.width() + 4
                && code[(x - 4, y - 4)] == Color::Dark;
            image::Luma([if black { 0 } else { 255 }])
        })
    }

    #[test]
    fn wireguard_qr_is_local_scoped_and_unambiguous() {
        let secret = STANDARD.encode([1; 32]);
        let public = STANDARD.encode([2; 32]);
        let psk = STANDARD.encode([3; 32]);
        let text = format!("[Interface]\nAddress = 10.77.0.2/32\nPrivateKey = {secret}\n[Peer]\nPublicKey = {public}\nEndpoint = vpn.example.test:51820\nPresharedKey = {psk}\nAllowedIPs = 10.77.0.1/32");
        let image = render(&text);
        for fmt in [ImageFormat::Png, ImageFormat::Jpeg] {
            let mut buffer = Cursor::new(Vec::new());
            image.write_to(&mut buffer, fmt).unwrap();
            let found = picture(buffer.get_ref()).unwrap();
            let json = serde_json::to_value(found.fields).unwrap();
            assert_eq!(json["target"], "10.77.0.1");
            assert_eq!(json["peer"], public);
            assert!(!json.to_string().contains(&secret) && !json.to_string().contains(&psk));
        }
        let n = image.width() as usize;
        let mut both = Vec::new();
        for row in image.chunks(n) {
            both.extend(row);
            both.extend(row);
        }
        assert!(matches!(decode(2 * n, n, &both), Err("qr-many")));
        let bad = render(&(text + "\nPostUp = forbidden"));
        assert!(matches!(
            decode(bad.width() as usize, bad.height() as usize, &bad),
            Err("config")
        ));
        assert!(matches!(picture(b"wrong file"), Err("qr")));
        assert!(matches!(decode(4097, 21, &[]), Err("qr")));
    }
}
