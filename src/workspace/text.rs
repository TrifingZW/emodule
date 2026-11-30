//! 游戏文本的解码与 XML 读取。
//!
//! WC4 的资源同时存在 UTF-8 与 GBK 行，部分图集 XML 还包含多个顶层元素。
//! 这里提供统一的容错读取入口，所有游戏文本都必须经过本模块。

use std::path::Path;

use encoding_rs::GB18030;
use quick_xml::de::from_str;
use serde::de::DeserializeOwned;

use crate::workspace::rel_path::RelPath;

/// 解码后的文本及其兼容性提示。
#[derive(Clone, Debug)]
pub(crate) struct DecodedText {
    /// UTF-8 文本。
    pub(crate) text: String,
    /// 解码过程中产生的兼容性提示。
    pub(crate) warnings: Vec<String>,
}

/// 解码游戏文本。
///
/// 纯 ASCII 直接返回；否则逐行选择编码。UTF-8 行包含 CJK 或 Latin-1 字母/符号时
/// 保持原样，仅当 UTF-8 解读呈 GBK 误读特征且 GB18030 能产生 CJK 时才回退，
/// 避免破坏真正的 UTF-8 中文与西文。
pub(crate) fn decode(bytes: &[u8], path: &Path) -> Result<DecodedText, TextError> {
    let bytes = bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(bytes);

    if bytes.is_ascii() {
        return Ok(DecodedText {
            text: String::from_utf8_lossy(bytes).into_owned(),
            warnings: Vec::new(),
        });
    }

    let mut text = String::with_capacity(bytes.len());
    let mut fallback_lines = 0usize;

    for line in bytes.split_inclusive(|byte| *byte == b'\n') {
        let utf8 = std::str::from_utf8(line).ok();
        let (gb, had_errors) = GB18030.decode_without_bom_handling(line);

        let choose_gb = match utf8 {
            Some(utf8) => !had_errors && looks_like_gbk_mojibake(utf8) && has_cjk(&gb),
            None => {
                if had_errors {
                    return Err(TextError {
                        path: path.to_path_buf(),
                        message: "文件包含既非 UTF-8 也非 GB18030 的字节".to_owned(),
                    });
                }
                true
            }
        };

        if choose_gb {
            text.push_str(&gb);
            fallback_lines += 1;
        } else {
            text.push_str(utf8.unwrap_or_default());
        }
    }

    let mut warnings = Vec::new();
    if fallback_lines > 0 {
        warnings
            .push(format!("{} 使用 GB18030 兼容解码了 {fallback_lines} 行文本", path.display()));
    }

    Ok(DecodedText {
        text,
        warnings,
    })
}

/// 解析可能包含多个顶层元素的游戏 XML。
///
/// 部分原版图集文件形如 `<Texture/>` + `<Images/>`，不是合法的单根 XML；
/// 读取时会去掉 XML 声明并包装进统一虚拟根。
pub(crate) fn parse_xml<T: DeserializeOwned>(
    bytes: &[u8],
    path: &Path,
) -> Result<(T, Vec<String>), TextError> {
    let decoded = decode(bytes, path)?;
    let body = strip_xml_declaration(&decoded.text);
    let wrapped = format!("<Wc4Document>{body}</Wc4Document>");
    let value = from_str(&wrapped).map_err(|error| TextError {
        path: path.to_path_buf(),
        message: format!("XML 解析失败: {error}"),
    })?;

    Ok((value, decoded.warnings))
}

/// 读取并解析工作区 XML 文件。
pub(crate) fn read_xml<T: DeserializeOwned>(
    workspace: &crate::workspace::layout::Workspace,
    path: &RelPath,
) -> Result<(T, Vec<String>), TextError> {
    let bytes = workspace.read(path).map_err(|error| TextError {
        path: workspace.resolve(path),
        message: error.to_string(),
    })?;

    parse_xml(&bytes, &workspace.resolve(path))
}

/// 判断文本是否包含 CJK 字符。
fn has_cjk(text: &str) -> bool {
    text.chars().any(has_cjk_char)
}

/// 判断 UTF-8 解读是否像 GBK 文本的误读结果。
///
/// GBK 双字节被当作 UTF-8 时会落在 Latin Extended-B、IPA、Cyrillic 等字母区段；
/// 真正的 Latin-1 字母、标点与符号（如 `ñ`、`–`、`×`）不在此列，应保持 UTF-8。
/// 纯西里尔或纯希腊字母同样是合法文本，GBK 误读通常混用多个字母区段。
fn looks_like_gbk_mojibake(text: &str) -> bool {
    let mut saw_non_ascii = false;
    let mut all_cyrillic = true;
    let mut all_greek = true;

    for character in text.chars().filter(|character| !character.is_ascii()) {
        let code = character as u32;

        if !(0x100..=0xFFFF).contains(&code)
            || !character.is_alphabetic()
            || has_cjk_char(character)
        {
            return false;
        }
        saw_non_ascii = true;
        all_cyrillic &= is_cyrillic_letter(character);
        all_greek &= is_greek_letter(character);
    }

    saw_non_ascii && !all_cyrillic && !all_greek
}

/// 判断字符是否属于西里尔字母区段。
fn is_cyrillic_letter(character: char) -> bool {
    matches!(
        character,
        '\u{0400}'..='\u{052F}' | '\u{2DE0}'..='\u{2DFF}' | '\u{A640}'..='\u{A69F}'
    )
}

/// 判断字符是否属于希腊字母区段。
fn is_greek_letter(character: char) -> bool {
    matches!(character, '\u{0370}'..='\u{03FF}' | '\u{1F00}'..='\u{1FFF}')
}

/// 判断单个字符是否属于 CJK 区段。
fn has_cjk_char(character: char) -> bool {
    matches!(
        character,
        '\u{3400}'..='\u{4DBF}'
            | '\u{4E00}'..='\u{9FFF}'
            | '\u{3040}'..='\u{30FF}'
            | '\u{AC00}'..='\u{D7AF}'
    )
}

/// 去除 XML 声明。
fn strip_xml_declaration(text: &str) -> &str {
    let trimmed = text.trim_start();

    if let Some(rest) = trimmed.strip_prefix("<?xml")
        && let Some(end) = rest.find("?>")
    {
        return &rest[end + 2..];
    }

    trimmed
}

/// 文本读取或解析失败。
#[derive(Clone, Debug)]
pub(crate) struct TextError {
    /// 文件路径。
    pub(crate) path: std::path::PathBuf,
    /// 错误原因。
    pub(crate) message: String,
}

impl std::fmt::Display for TextError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(formatter, "{}: {}", self.path.display(), self.message)
    }
}

impl std::error::Error for TextError {}

#[cfg(test)]
mod tests {
    use serde::Deserialize;

    use super::*;

    #[derive(Debug, Deserialize)]
    struct Atlas {
        #[serde(rename = "Texture")]
        texture: Option<Texture>,
        #[serde(rename = "Images")]
        images: Option<Images>,
    }

    #[derive(Debug, Deserialize)]
    struct Texture {
        #[serde(rename = "@name")]
        name: String,
    }

    #[derive(Debug, Deserialize)]
    struct Images {
        #[serde(rename = "Image")]
        images: Vec<Frame>,
    }

    #[derive(Debug, Deserialize)]
    struct Frame {
        #[serde(rename = "@name")]
        name: String,
    }

    #[test]
    fn decodes_mixed_utf8_and_gbk_lines() {
        let mut bytes = Vec::new();
        bytes.extend_from_slice("<terrains>\r\n".as_bytes());
        bytes.extend_from_slice(b"<terrain name=\"");
        bytes.extend_from_slice(&[0xC6, 0xBD, 0xD4, 0xAD]);
        bytes.extend_from_slice(b"\" />\r\n<terrain name=\"");
        bytes.extend_from_slice(&[0xB1, 0xB1, 0xBE, 0xA9]);
        bytes.extend_from_slice(b"\" />\r\n<terrain name=\"");
        bytes.extend_from_slice("鸟".as_bytes());
        bytes.extend_from_slice(b"\" />\r\n</terrains>\r\n");

        let decoded = decode(&bytes, Path::new("def_mapterrain.xml")).unwrap();

        assert!(decoded.text.contains("平原"));
        assert!(decoded.text.contains("北京"));
        assert!(decoded.text.contains("鸟"));
        assert_eq!(decoded.warnings.len(), 1);
    }

    #[test]
    fn recovers_gbk_lines_that_are_valid_utf8() {
        let mut bytes = Vec::new();
        bytes.extend_from_slice(b"<terrain name=\"");
        bytes.extend_from_slice(&[0xC6, 0xBD, 0xD4, 0xAD]);
        bytes.extend_from_slice(b"\" />\r\n<terrain name=\"");
        bytes.extend_from_slice("鵿".as_bytes());
        bytes.extend_from_slice(b"\" />\r\n");

        let decoded = decode(&bytes, Path::new("def_mapterrain.xml")).unwrap();

        assert!(decoded.text.contains("平原"));
        assert!(decoded.text.contains("鵿"));
        assert_eq!(decoded.warnings.len(), 1);
    }

    #[test]
    fn keeps_utf8_symbols_and_accented_text() {
        let bytes = "mul=×%d\r\nlang_es=Español\r\nnote=Molotov–Ribbentrop\r\n".as_bytes();

        let decoded = decode(bytes, Path::new("stringtable_cn.ini")).unwrap();

        assert_eq!(decoded.text, "mul=×%d\r\nlang_es=Español\r\nnote=Molotov–Ribbentrop\r\n");
        assert!(decoded.warnings.is_empty());
    }

    #[test]
    fn keeps_utf8_cyrillic_and_greek_text() {
        let bytes = "city_1=Москва\r\ncity_2=Αθήνα\r\ncity_3=Київ\r\n".as_bytes();

        let decoded = decode(bytes, Path::new("stringtable_ru.ini")).unwrap();

        assert_eq!(decoded.text, "city_1=Москва\r\ncity_2=Αθήνα\r\ncity_3=Київ\r\n");
        assert!(decoded.warnings.is_empty());
    }

    #[test]
    fn parses_multiple_top_level_xml_elements() {
        let xml = b"\xEF\xBB\xBF<Texture name=\"terrain_hd.png\" />\r\n<Images>\r\n<Image name=\"a.png\" />\r\n</Images>\r\n";
        let (atlas, warnings): (Atlas, _) = parse_xml(xml, Path::new("terrain_hd.xml")).unwrap();

        assert_eq!(atlas.texture.unwrap().name, "terrain_hd.png");
        assert_eq!(atlas.images.unwrap().images[0].name, "a.png");
        assert!(warnings.is_empty());
    }
}
