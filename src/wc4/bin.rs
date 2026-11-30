//! WC4 世界地形数据（`world.bin`）。

use bincode::{Decode, Encode, config};

use crate::wc4::{Wc4Error, codec::decode_sequence, grid::grid_to_index};

/// WC4 世界地形文件头。
#[derive(Debug, Default, Clone, Copy, Encode, Decode)]
pub(crate) struct BinInfo {
    /// 尚未识别的文件头字节。
    pub(crate) unknown: [u8; 8],
    /// 世界网格列数。
    pub(crate) width: i32,
    /// 世界网格行数。
    pub(crate) height: i32,
}

/// 单个地块的地形信息。
#[derive(Debug, Default, Clone, Copy, Encode, Decode)]
pub(crate) struct Topography {
    /// 地形类型，`1` 表示水域。
    pub(crate) r#type: u8,
    /// 地形编号。
    pub(crate) id: u8,
    /// 基础层像素偏移 X。
    pub(crate) x: i8,
    /// 基础层像素偏移 Y。
    pub(crate) y: i8,
    /// 装饰 A 的地形类型。
    pub(crate) decoration_a: u8,
    /// 装饰 A 的地形编号。
    pub(crate) decoration_a_id: u8,
    /// 装饰 A 的像素偏移 X。
    pub(crate) decoration_a_x: i8,
    /// 装饰 A 的像素偏移 Y。
    pub(crate) decoration_a_y: i8,
    /// 装饰 B 的地形类型。
    pub(crate) decoration_b: u8,
    /// 装饰 B 的地形编号。
    pub(crate) decoration_b_id: u8,
    /// 装饰 B 的像素偏移 X。
    pub(crate) decoration_b_x: i8,
    /// 装饰 B 的像素偏移 Y。
    pub(crate) decoration_b_y: i8,
    /// 额外水陆标记；编辑器以 `type == 1` 判定水域。
    pub(crate) water: u8,
    /// 道路标记。
    pub(crate) road: u8,
    /// 海岸标记。
    pub(crate) coast: u8,
    /// 尚未识别的字段。
    pub(crate) unknown: u8,
}

/// WC4 世界地形数据。
#[derive(Debug, Default)]
pub(crate) struct Bin {
    /// 文件头。
    pub(crate) info: BinInfo,
    /// 全部地块，按行优先排列。
    pub(crate) topographies: Vec<Topography>,
    /// 文件尾部未被当前格式识别的数据，保存时原样保留。
    pub(crate) trailing: Vec<u8>,
}

impl Bin {
    /// 解析世界地形二进制数据。
    pub(crate) fn parse(buffer: &[u8]) -> Result<Self, Wc4Error> {
        let mut buffer = buffer;
        let (info, read) = bincode::decode_from_slice::<BinInfo, _>(
            buffer,
            config::standard().with_fixed_int_encoding(),
        )?;
        buffer = buffer.get(read..).ok_or(Wc4Error::Invalid("地形文件头截断"))?;
        let topographies = decode_sequence(&mut buffer, info.land_count()?)?;

        Ok(Self {
            info,
            topographies,
            trailing: buffer.to_vec(),
        })
    }

    /// 编码世界地形数据。
    pub(crate) fn encode(&self) -> Result<Vec<u8>, Wc4Error> {
        let config = config::standard().with_fixed_int_encoding();
        let mut bytes = bincode::encode_to_vec(self.info, config)?;

        for topography in &self.topographies {
            bytes.extend(bincode::encode_to_vec(topography, config)?);
        }
        bytes.extend_from_slice(&self.trailing);

        Ok(bytes)
    }

    /// 判断当前数据是否可以无损写回。
    pub(crate) fn saveable(&self, original: &[u8]) -> bool {
        self.encode().is_ok_and(|encoded| encoded == original)
    }

    /// 返回指定世界坐标处的地块索引。
    pub(crate) fn index(&self, x: i32, y: i32) -> Option<usize> {
        if x < 0 || y < 0 || x >= self.info.width || y >= self.info.height {
            return None;
        }

        let width = usize::try_from(self.info.width).ok()?;

        Some(grid_to_index(usize::try_from(x).ok()?, usize::try_from(y).ok()?, width))
    }

    /// 返回指定世界坐标处的地块。
    pub(crate) fn topography(&self, x: i32, y: i32) -> Option<&Topography> {
        self.topographies.get(self.index(x, y)?)
    }
}

impl BinInfo {
    /// 计算地块总数。
    fn land_count(&self) -> Result<usize, Wc4Error> {
        let width =
            usize::try_from(self.width).map_err(|_| Wc4Error::Invalid("世界宽度必须为非负整数"))?;
        let height = usize::try_from(self.height)
            .map_err(|_| Wc4Error::Invalid("世界高度必须为非负整数"))?;

        if width == 0 || height == 0 {
            return Err(Wc4Error::Invalid("世界尺寸不能为零"));
        }

        width.checked_mul(height).ok_or(Wc4Error::Invalid("世界地块总数溢出"))
    }
}

#[cfg(test)]
mod tests {
    use bevy::prelude::*;
    use bincode::config;

    use super::*;

    fn encode_bin(info: BinInfo, topographies: &[Topography]) -> Vec<u8> {
        let config = config::standard().with_fixed_int_encoding();
        let mut bytes = bincode::encode_to_vec(info, config).unwrap();

        for topography in topographies {
            bytes.extend(bincode::encode_to_vec(topography, config).unwrap());
        }

        bytes
    }

    #[test]
    fn parse_reads_the_header_and_all_tiles() {
        let info = BinInfo {
            width: 2,
            height: 2,
            ..default()
        };
        let topographies = [
            Topography {
                r#type: 1,
                id: 7,
                ..default()
            },
            Topography::default(),
            Topography::default(),
            Topography::default(),
        ];

        let parsed = Bin::parse(&encode_bin(info, &topographies)).unwrap();

        assert_eq!(parsed.info.width, 2);
        assert_eq!(parsed.info.height, 2);
        assert_eq!(parsed.topographies.len(), 4);
        assert_eq!(parsed.topographies[0].r#type, 1);
        assert_eq!(parsed.topographies[0].id, 7);
        assert!(parsed.saveable(&encode_bin(info, &topographies)));
    }

    #[test]
    fn parse_rejects_zero_sized_worlds() {
        let info = BinInfo {
            width: 0,
            height: 2,
            ..default()
        };

        assert!(matches!(Bin::parse(&encode_bin(info, &[])), Err(Wc4Error::Invalid(_))));
    }

    #[test]
    fn parse_rejects_truncated_tiles() {
        let info = BinInfo {
            width: 2,
            height: 2,
            ..default()
        };

        assert!(matches!(
            Bin::parse(&encode_bin(info, &[])),
            Err(Wc4Error::Invalid(_)) | Err(Wc4Error::Decode(_))
        ));
    }

    #[test]
    fn topography_returns_none_outside_the_world() {
        let bin = Bin {
            info: BinInfo {
                width: 2,
                height: 2,
                ..default()
            },
            topographies: vec![Topography::default(); 4],
            ..Default::default()
        };

        assert!(bin.topography(0, 0).is_some());
        assert!(bin.topography(1, 1).is_some());
        assert!(bin.topography(-1, 0).is_none());
        assert!(bin.topography(0, -1).is_none());
        assert!(bin.topography(2, 0).is_none());
        assert!(bin.topography(0, 2).is_none());
    }

    #[test]
    fn sample_world_round_trips_when_configured() {
        let Ok(path) = std::env::var("EMODULE_SAMPLE_WORLD") else {
            return;
        };
        let bytes = std::fs::read(path).unwrap();
        let bin = Bin::parse(&bytes).unwrap();

        let encoded = bin.encode().unwrap();
        let diff = bytes.iter().zip(&encoded).position(|(a, b)| a != b);
        eprintln!("world original={} encoded={} diff={diff:?}", bytes.len(), encoded.len());
        assert!(bin.saveable(&bytes), "sample world must round-trip losslessly");
    }
}
