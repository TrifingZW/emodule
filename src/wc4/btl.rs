//! WC4 场景数据（`stage/*.btl`）。

use bincode::{Encode, config};

use crate::wc4::{
    Wc4Error,
    bin::Topography,
    btl_data::{
        Affair, AirRaid, AirSupport, Army, ArmyPlacement, Capital, City, Country, Master, Pitfall,
        Reinforcement, Scheme, Strategy, Weather,
    },
    codec::{decode, decode_sequence},
};

/// WC4 场景数据。
///
/// 完整保留各类场景数据，当前仅渲染城市，其余字段供后续编辑器功能使用。
#[derive(Debug, Default)]
pub(crate) struct Btl {
    /// 场景主数据。
    pub(crate) master: Master,
    /// 国家列表。
    pub(crate) country_vec: Vec<Country>,
    /// 地图序号为 0 的场景内嵌地形；其他场景为空。
    pub(crate) terrain_vec: Vec<Topography>,
    /// 每个地块所属的省份。
    pub(crate) province_vec: Vec<i16>,
    /// 每个地块所属的国家。
    pub(crate) belong_vec: Vec<u8>,
    /// 城市列表。
    pub(crate) city_vec: Vec<City>,
    /// 军队列表。
    pub(crate) army_vec: Vec<Army>,
    /// 陷阱列表。
    pub(crate) pitfall_vec: Vec<Pitfall>,
    /// 方案列表。
    pub(crate) scheme_vec: Vec<Scheme>,
    /// 天气列表。
    pub(crate) weather_vec: Vec<Weather>,
    /// 事件列表。
    pub(crate) affair_vec: Vec<Affair>,
    /// 援军列表。
    pub(crate) reinforcement_vec: Vec<Reinforcement>,
    /// 空袭列表。
    pub(crate) air_raid_vec: Vec<AirRaid>,
    /// 兵种放置列表。
    pub(crate) army_placement_vec: Vec<ArmyPlacement>,
    /// 首都列表。
    pub(crate) capital_vec: Vec<Capital>,
    /// 策略列表。
    pub(crate) strategy_vec: Vec<Strategy>,
    /// 空中支援列表。
    pub(crate) air_support_vec: Vec<AirSupport>,
    /// 文件尾部未被当前格式识别的数据，保存时原样保留。
    pub(crate) trailing: Vec<u8>,
}

impl Btl {
    /// 解析场景二进制数据。
    pub(crate) fn parse(buffer: &[u8]) -> Result<Self, Wc4Error> {
        let mut buffer = buffer;
        let master: Master = decode(&mut buffer)?;

        if master.map_width <= 0 || master.map_height <= 0 {
            return Err(Wc4Error::Invalid("地图尺寸必须为正数"));
        }

        let placement_count = usize::try_from(
            i64::from(master.placement_unit_a) + i64::from(master.placement_unit_b),
        )
        .map_err(|_| Wc4Error::Invalid("放置单位总数为负"))?;

        // 各段的顺序与数量由场景主数据描述，必须与文件布局严格一致。
        let country_vec = decode_sequence(&mut buffer, count(master.total_legions)?)?;
        let terrain_vec = if master.map_index == 0 {
            decode_sequence(&mut buffer, map_area(&master)?)?
        } else {
            Vec::new()
        };
        let province_vec = decode_sequence(&mut buffer, count(master.total_tiles)?)?;
        let belong_vec = decode_sequence(&mut buffer, count(master.total_tiles)?)?;
        let city_vec = decode_sequence(&mut buffer, count(master.total_buildings)?)?;
        let army_vec = decode_sequence(&mut buffer, count(master.total_armies)?)?;
        let pitfall_vec = decode_sequence(&mut buffer, count(master.total_traps)?)?;
        let scheme_vec = decode_sequence(&mut buffer, count(master.total_actions)?)?;
        let weather_vec = decode_sequence(&mut buffer, count(master.total_weathers)?)?;
        let affair_vec = decode_sequence(&mut buffer, count(master.total_events)?)?;
        let reinforcement_vec = decode_sequence(&mut buffer, count(master.total_reinforcements)?)?;
        let air_raid_vec = decode_sequence(&mut buffer, count(master.total_airstrikes)?)?;
        let army_placement_vec = decode_sequence(&mut buffer, placement_count)?;
        let capital_vec = decode_sequence(&mut buffer, count(master.total_capital)?)?;
        let strategy_vec = decode_sequence(&mut buffer, count(master.total_strategies)?)?;
        let air_support_vec = decode_sequence(&mut buffer, count(master.total_air_support)?)?;

        Ok(Self {
            master,
            country_vec,
            terrain_vec,
            province_vec,
            belong_vec,
            city_vec,
            army_vec,
            pitfall_vec,
            scheme_vec,
            weather_vec,
            affair_vec,
            reinforcement_vec,
            air_raid_vec,
            army_placement_vec,
            capital_vec,
            strategy_vec,
            air_support_vec,
            trailing: buffer.to_vec(),
        })
    }

    /// 编码场景二进制数据。
    pub(crate) fn encode(&self) -> Result<Vec<u8>, Wc4Error> {
        let config = config::standard().with_fixed_int_encoding();
        let mut bytes = bincode::encode_to_vec(&self.master, config)?;

        for section in [
            encode_section(&self.country_vec)?,
            encode_section(&self.terrain_vec)?,
            encode_section(&self.province_vec)?,
            encode_section(&self.belong_vec)?,
            encode_section(&self.city_vec)?,
            encode_section(&self.army_vec)?,
            encode_section(&self.pitfall_vec)?,
            encode_section(&self.scheme_vec)?,
            encode_section(&self.weather_vec)?,
            encode_section(&self.affair_vec)?,
            encode_section(&self.reinforcement_vec)?,
            encode_section(&self.air_raid_vec)?,
            encode_section(&self.army_placement_vec)?,
            encode_section(&self.capital_vec)?,
            encode_section(&self.strategy_vec)?,
            encode_section(&self.air_support_vec)?,
        ] {
            bytes.extend(section);
        }
        bytes.extend_from_slice(&self.trailing);

        Ok(bytes)
    }

    /// 判断当前数据是否可以无损写回。
    pub(crate) fn saveable(&self, original: &[u8]) -> bool {
        self.encode().is_ok_and(|encoded| encoded == original)
    }
}

/// 编码一段连续记录，不写入长度前缀。
fn encode_section<T: Encode>(values: &[T]) -> Result<Vec<u8>, Wc4Error> {
    let config = config::standard().with_fixed_int_encoding();
    let mut bytes = Vec::new();

    for value in values {
        bytes.extend(bincode::encode_to_vec(value, config)?);
    }

    Ok(bytes)
}

/// 将场景数据中的计数字段转换为长度。
fn count(value: i32) -> Result<usize, Wc4Error> {
    usize::try_from(value).map_err(|_| Wc4Error::Invalid("数据计数不能为负"))
}

/// 返回场景矩形的地块数量。
fn map_area(master: &Master) -> Result<usize, Wc4Error> {
    let width =
        usize::try_from(master.map_width).map_err(|_| Wc4Error::Invalid("地图宽度必须为正数"))?;
    let height =
        usize::try_from(master.map_height).map_err(|_| Wc4Error::Invalid("地图高度必须为正数"))?;

    width.checked_mul(height).ok_or(Wc4Error::Invalid("地图尺寸溢出"))
}

#[cfg(test)]
mod tests {
    use bevy::prelude::*;
    use bincode::config;

    use super::*;

    fn bin_config() -> impl bincode::config::Config {
        config::standard().with_fixed_int_encoding()
    }

    #[test]
    fn parse_reads_sequential_sections() {
        let master = Master {
            map_index: 1,
            map_width: 4,
            map_height: 3,
            total_tiles: 2,
            ..default()
        };
        let mut bytes = bincode::encode_to_vec(master, bin_config()).unwrap();
        bytes.extend(bincode::encode_to_vec(12_i16, bin_config()).unwrap());
        bytes.extend(bincode::encode_to_vec(34_i16, bin_config()).unwrap());
        bytes.extend(bincode::encode_to_vec(1_u8, bin_config()).unwrap());
        bytes.extend(bincode::encode_to_vec(2_u8, bin_config()).unwrap());

        let btl = Btl::parse(&bytes).unwrap();

        assert_eq!(btl.master.map_width, 4);
        assert_eq!(btl.master.map_height, 3);
        assert_eq!(btl.province_vec, [12, 34]);
        assert_eq!(btl.belong_vec, [1, 2]);
        assert!(btl.saveable(&bytes));
    }

    #[test]
    fn parse_rejects_negative_counts() {
        let master = Master {
            map_index: 1,
            map_width: 4,
            map_height: 3,
            total_legions: -1,
            ..default()
        };
        let bytes = bincode::encode_to_vec(master, bin_config()).unwrap();

        assert!(matches!(Btl::parse(&bytes), Err(Wc4Error::Invalid(_))));
    }

    #[test]
    fn parse_rejects_non_positive_map_size() {
        let master = Master {
            map_index: 1,
            map_width: 0,
            map_height: 3,
            ..default()
        };
        let bytes = bincode::encode_to_vec(master, bin_config()).unwrap();

        assert!(matches!(Btl::parse(&bytes), Err(Wc4Error::Invalid(_))));
    }

    #[test]
    fn count_rejects_negative_values() {
        assert_eq!(count(0).unwrap(), 0);
        assert!(count(-1).is_err());
    }

    #[test]
    fn encode_places_army_fields_at_the_game_offsets() {
        let master = Master {
            map_index: 1,
            map_width: 2,
            map_height: 1,
            total_tiles: 2,
            total_armies: 1,
            ..default()
        };
        let mut btl = Btl {
            master,
            province_vec: vec![0; 2],
            belong_vec: vec![0; 2],
            army_vec: vec![Army {
                coordinate: 0x1122,
                current_health: 0x3344,
                ..default()
            }],
            ..default()
        };
        let army_start = 128 + 2 * 2 + 2;

        let bytes = btl.encode().unwrap();
        assert_eq!(&bytes[army_start..army_start + 2], &0x1122_i16.to_le_bytes());
        assert_eq!(&bytes[army_start + 12..army_start + 14], &0x3344_i16.to_le_bytes());

        btl.army_vec[0].current_health = 7;
        let patched = btl.encode().unwrap();
        assert_eq!(&patched[army_start + 12..army_start + 14], &7_i16.to_le_bytes());
        assert_eq!(&patched[army_start + 60..army_start + 64], &[0; 4]);
    }

    #[test]
    fn parse_reads_embedded_terrain_for_local_maps() {
        let master = Master {
            map_index: 0,
            map_width: 2,
            map_height: 2,
            ..default()
        };
        let mut bytes = bincode::encode_to_vec(master, bin_config()).unwrap();
        for terrain in 0..4_u8 {
            let topography = Topography {
                r#type: terrain,
                ..default()
            };
            bytes.extend(bincode::encode_to_vec(topography, bin_config()).unwrap());
        }

        let btl = Btl::parse(&bytes).unwrap();

        assert_eq!(btl.terrain_vec.len(), 4);
        assert_eq!(btl.terrain_vec[3].r#type, 3);
        assert!(btl.saveable(&bytes));
    }

    #[test]
    fn sample_stage_round_trips_when_configured() {
        let Ok(path) = std::env::var("EMODULE_SAMPLE_STAGE") else {
            return;
        };
        let bytes = std::fs::read(path).unwrap();
        let btl = Btl::parse(&bytes).unwrap();

        let encoded = btl.encode().unwrap();
        let diff = bytes.iter().zip(&encoded).position(|(a, b)| a != b);
        eprintln!("btl original={} encoded={} diff={diff:?}", bytes.len(), encoded.len());
        assert!(btl.saveable(&bytes), "sample stage must round-trip losslessly");
    }
}
