//! Disk cache for the mods' `Modpack.json` files. The server embeds each mod's picture as a
//! base64 PNG (often 1–3 MB per mod), so every visit of the mod browser used to download
//! ~1 MB per mod. Now each manifest is stored without its picture, the picture as a ≤512 px
//! thumbnail, plus the server's ETag / Last-Modified. Later visits only ask "changed?"
//! (`If-None-Match`); an unchanged mod costs a few hundred bytes and is read from disk. Without
//! a connection the cached copy is used.

use crate::mods::GameMod;
use crate::net::{self, Conditional};
use eframe::egui::ColorImage;
use image::DynamicImage;
use md5::{Digest, Md5};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

/// Thumbnail edge length (the browser shows the picture at ~160 px, the detail page larger).
const THUMB: u32 = 512;

#[derive(Serialize, Deserialize, Default)]
struct Meta {
    url: String,
    etag: Option<String>,
    last_modified: Option<String>,
    /// "jpg", "png" or "" (mod without picture).
    thumb: String,
}

fn dir() -> PathBuf {
    if cfg!(test) {
        return std::env::temp_dir().join("pp2test-modcache");
    }
    dirs::data_local_dir().unwrap_or_else(std::env::temp_dir).join("PP2").join("ModCache")
}

fn key(url: &str) -> String {
    Md5::digest(url.as_bytes()).iter().map(|b| format!("{b:02x}")).collect()
}

/// Splits a downloaded manifest into the manifest without its picture (as JSON text) and the
/// decoded picture.
pub(crate) fn split(body: &str) -> Result<(String, GameMod, Option<DynamicImage>), String> {
    let mut value: serde_json::Value = serde_json::from_str(body).map_err(|e| e.to_string())?;
    let full: GameMod = serde_json::from_value(value.clone()).map_err(|e| e.to_string())?;
    let picture = (!full.Modimage.is_empty()).then(|| image::load_from_memory(&full.Modimage).ok()).flatten();
    if let Some(obj) = value.as_object_mut() {
        obj.insert("Modimage".into(), serde_json::Value::String(String::new()));
    }
    let manifest = GameMod { Modimage: Vec::new(), ..full };
    Ok((value.to_string(), manifest, picture))
}

/// ≤512 px thumbnail, encoded as JPEG (photos) or PNG when the picture uses transparency.
pub(crate) fn thumbnail(img: &DynamicImage) -> (DynamicImage, &'static str, Vec<u8>) {
    let small = if img.width() > THUMB || img.height() > THUMB { img.thumbnail(THUMB, THUMB) } else { img.clone() };
    let transparent = small.color().has_alpha() && small.to_rgba8().pixels().any(|p| p[3] < 255);
    let mut out = std::io::Cursor::new(Vec::new());
    let ext = if transparent {
        let _ = small.write_to(&mut out, image::ImageFormat::Png);
        "png"
    } else {
        let _ = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 85).encode_image(&small.to_rgb8());
        "jpg"
    };
    (small, ext, out.into_inner())
}

fn to_color_image(img: &DynamicImage) -> ColorImage {
    let rgba = img.to_rgba8();
    ColorImage::from_rgba_unmultiplied([rgba.width() as usize, rgba.height() as usize], rgba.as_raw())
}

/// Writes atomically (temp file + rename), so parallel loads never see half a file.
fn write(path: &PathBuf, bytes: &[u8]) {
    let tmp = path.with_extension(format!("tmp{}", std::process::id()));
    if std::fs::write(&tmp, bytes).is_ok() && std::fs::rename(&tmp, path).is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
}

fn load_cached(k: &str, meta: &Meta, want_image: bool) -> Option<(GameMod, Option<ColorImage>)> {
    let d = dir();
    let text = std::fs::read_to_string(d.join(format!("{k}.json"))).ok()?;
    let manifest: GameMod = serde_json::from_str(&text).ok()?;
    let image = if want_image && !meta.thumb.is_empty() {
        std::fs::read(d.join(format!("{k}.{}", meta.thumb))).ok().and_then(|b| image::load_from_memory(&b).ok()).map(|i| to_color_image(&i))
    } else {
        None
    };
    Some((manifest, image))
}

fn read_meta(url: &str) -> Option<(String, Meta)> {
    let d = dir();
    let k = key(url);
    let meta: Meta = std::fs::read(d.join(format!("{k}.meta.json"))).ok().and_then(|b| serde_json::from_slice(&b).ok())?;
    (meta.url == url && d.join(format!("{k}.json")).is_file()).then_some((k, meta))
}

/// Removes cached mods that are no longer on the server (called with the complete list).
pub fn prune(keep: &std::collections::HashSet<String>) {
    let d = dir();
    let Ok(rd) = std::fs::read_dir(&d) else { return };
    let mut removed = 0;
    for e in rd.flatten() {
        let name = e.file_name().to_string_lossy().to_string();
        let Some(k) = name.strip_suffix(".meta.json") else { continue };
        let meta: Option<Meta> = std::fs::read(e.path()).ok().and_then(|b| serde_json::from_slice(&b).ok());
        if meta.is_some_and(|m| keep.contains(&m.url)) {
            continue;
        }
        for ext in ["json", "jpg", "png", "meta.json"] {
            let _ = std::fs::remove_file(d.join(format!("{k}.{ext}")));
        }
        removed += 1;
    }
    if removed > 0 {
        crate::info!("Mod cache: removed {removed} mods that are no longer on the server");
    }
}

/// The cached copy only (no network) – for showing the mod list immediately.
pub fn cached(url: &str, want_image: bool) -> Option<(GameMod, Option<ColorImage>)> {
    let (k, meta) = read_meta(url)?;
    load_cached(&k, &meta, want_image)
}

/// Asks the server whether the mod changed since it was cached: `Some` with the new data when
/// it changed (or was not cached yet), `None` when the cached copy is current – or the server
/// is unreachable but a cached copy exists.
pub fn revalidate(url: &str, want_image: bool) -> Result<Option<(GameMod, Option<ColorImage>)>, String> {
    let _ = std::fs::create_dir_all(dir());
    let k = key(url);
    let meta = read_meta(url).map(|(_, m)| m);
    let (etag, lm) = meta.as_ref().map_or((None, None), |m| (m.etag.as_deref(), m.last_modified.as_deref()));
    match net::get_conditional(url, 30, etag, lm) {
        Ok(Conditional::NotModified) if meta.is_some() => Ok(None),
        Ok(Conditional::NotModified) => Err("304 without a cached copy".into()),
        Ok(Conditional::Fresh { body, etag, last_modified }) => store(url, &k, &body, etag, last_modified, want_image).map(Some),
        Err(e) if meta.is_some() => {
            crate::warn!("Mod server not reachable ({e}), keeping the cached manifest: {url}");
            Ok(None)
        }
        Err(e) => Err(e),
    }
}

/// The mod's manifest (without picture) and, if `want_image`, its thumbnail.
pub fn fetch(url: &str, want_image: bool) -> Result<(GameMod, Option<ColorImage>), String> {
    let d = dir();
    let _ = std::fs::create_dir_all(&d);
    let k = key(url);
    let meta: Option<Meta> = std::fs::read(d.join(format!("{k}.meta.json"))).ok().and_then(|b| serde_json::from_slice(&b).ok());
    let cached = meta.as_ref().filter(|m| m.url == url && d.join(format!("{k}.json")).is_file());
    let (etag, lm) = cached.map_or((None, None), |m| (m.etag.as_deref(), m.last_modified.as_deref()));

    match net::get_conditional(url, 30, etag, lm) {
        Ok(Conditional::NotModified) => {
            if let Some(hit) = cached.and_then(|m| load_cached(&k, m, want_image)) {
                return Ok(hit);
            }
            // Cache vanished in between: download without conditions.
            match net::get_conditional(url, 30, None, None)? {
                Conditional::Fresh { body, etag, last_modified } => store(url, &k, &body, etag, last_modified, want_image),
                Conditional::NotModified => Err("unexpected 304".into()),
            }
        }
        Ok(Conditional::Fresh { body, etag, last_modified }) => store(url, &k, &body, etag, last_modified, want_image),
        Err(e) => match cached.and_then(|m| load_cached(&k, m, want_image)) {
            Some(hit) => {
                crate::warn!("Mod server not reachable ({e}), using the cached manifest: {url}");
                Ok(hit)
            }
            None => Err(e),
        },
    }
}

fn store(url: &str, k: &str, body: &str, etag: Option<String>, last_modified: Option<String>, want_image: bool) -> Result<(GameMod, Option<ColorImage>), String> {
    let (stripped, manifest, picture) = split(body)?;
    let d = dir();
    let (thumb_ext, image) = match &picture {
        Some(p) => {
            let (small, ext, bytes) = thumbnail(p);
            write(&d.join(format!("{k}.{ext}")), &bytes);
            (ext, want_image.then(|| to_color_image(&small)))
        }
        None => ("", None),
    };
    write(&d.join(format!("{k}.json")), stripped.as_bytes());
    // Meta last: it marks the entry as complete.
    let meta = Meta { url: url.to_string(), etag, last_modified, thumb: thumb_ext.to_string() };
    write(&d.join(format!("{k}.meta.json")), &serde_json::to_vec(&meta).unwrap_or_default());
    Ok((manifest, image))
}
