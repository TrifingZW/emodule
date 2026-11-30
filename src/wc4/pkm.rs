//! PKM（ETC1）底图解码。

use texture2ddecoder::decode_etc1;

/// 解码后的 RGBA 图片。
pub(crate) struct PkmImage {
    /// 宽度。
    pub(crate) width: u32,
    /// 高度。
    pub(crate) height: u32,
    /// RGBA 像素。
    pub(crate) rgba: Vec<u8>,
}

/// 解码 PKM 文件。
pub(crate) fn decode(bytes: &[u8]) -> Result<PkmImage, String> {
    if bytes.len() < 16 || &bytes[0..4] != b"PKM " {
        return Err("不是 PKM 文件".to_owned());
    }

    let format = u16::from_be_bytes([bytes[6], bytes[7]]);
    let width = u16::from_be_bytes([bytes[8], bytes[9]]) as usize;
    let height = u16::from_be_bytes([bytes[10], bytes[11]]) as usize;
    let data = &bytes[16..];

    if format != 0 {
        return Err(format!("不支持的 PKM 格式 {format}"));
    }

    const MAX_DIMENSION: usize = 8192;
    if width == 0
        || height == 0
        || width > MAX_DIMENSION
        || height > MAX_DIMENSION
        || !width.is_multiple_of(4)
        || !height.is_multiple_of(4)
    {
        return Err(format!("PKM 尺寸不合法: {width}×{height}"));
    }

    let block_count = width.div_ceil(4) * height.div_ceil(4);
    let expected = block_count * 8;
    if data.len() < expected {
        return Err(format!("PKM 数据不足: 需要 {expected} 字节，实际 {}", data.len()));
    }

    let mut pixels = vec![0_u32; width * height];
    decode_etc1(&data[..expected], width, height, &mut pixels).map_err(|error| error.to_owned())?;

    let mut rgba = Vec::with_capacity(width * height * 4);
    for pixel in pixels {
        let [blue, green, red, alpha] = pixel.to_le_bytes();
        rgba.extend_from_slice(&[red, green, blue, alpha]);
    }

    Ok(PkmImage {
        width: width as u32,
        height: height as u32,
        rgba,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_invalid_headers() {
        assert!(decode(b"nope").is_err());
        assert!(decode(&[0; 16]).is_err());
    }

    #[test]
    fn sample_pkm_decodes_when_configured() {
        let Ok(path) = std::env::var("EMODULE_SAMPLE_PKM") else {
            return;
        };
        let bytes = std::fs::read(path).unwrap();
        let image = decode(&bytes).unwrap();

        assert!(image.width > 0);
        assert_eq!(image.rgba.len(), (image.width * image.height * 4) as usize);
        let (pixels, remainder) = image.rgba.as_chunks::<4>();

        assert!(remainder.is_empty());
        assert!(pixels.iter().all(|pixel| pixel[3] == 255));
    }
}
