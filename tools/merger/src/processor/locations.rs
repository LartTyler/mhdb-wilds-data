use crate::processor::{
    FileObjects, GameId, LanguageMap, PopulateStrings, Processor, ReadFile, SortByGameId, WriteFile,
};
use crate::serde::ordered_map;
use crate::should_run;
use anyhow::Context;
use rslib::config::Config;
use rslib::formats::msg::{LanguageCode, Msg};
use serde::{Deserialize, Deserializer, Serialize};
use serde_repr::Deserialize_repr;
use std::collections::HashMap;
use std::sync::LazyLock;

pub type StageId = isize;
pub type GimmickId = isize;

const STAGE_ID_DATA: &str = "user/locations/Stage.json";
const GIMMICK_ID_DATA: &str = "user/GmID.json";

const DARK_AREA_DATA: &str = "user/locations/DarkAreaSetting.json";
const GIMMICK_DATA: &str = "user/GimmickBasicData.json";
const GIMMICK_TEXT_DATA: &str = "user/GimmickTextData.json";

const CAMP_PATH_PREFIX: &str = "user/locations/camps";

const STAGE_STRINGS: &str = "msg/references/RefEnvironment.json";
const GIMMICK_STRINGS: &str = "msg/Gimmick.json";

pub const OUTPUT: &str = "Stage.json";

static STAGE_NAME_MAP: LazyLock<HashMap<&'static str, &'static str>> = LazyLock::new(|| {
    HashMap::from([
        ("ST101", "53c75773-e1c1-4842-b853-594c064c9dcf"),
        ("ST102", "b05b96d2-3151-447c-911c-9e3d3b9e781c"),
        ("ST103", "53dbc540-c48a-4c3d-bf1a-e7a715db927c"),
        ("ST104", "c19b98a4-c220-4891-ac0e-15e21edf67bc"),
        ("ST105", "2d17ecc9-6c48-4544-91ed-a078e05a4075"),
        ("ST401", "96c9fa8f-0ac2-4351-a636-363fef236722"),
        ("ST402", "bf7c1e0b-41ef-4a42-bbdb-b8cbb56089fa"),
        ("ST403", "e1d6d887-5bb9-4246-b08c-eb540a49947f"),
        ("ST405", "8c000ff9-6104-47c4-a616-af6a7510b6fd"),
    ])
});

pub(super) fn process(config: &Config, filters: &[Processor]) -> anyhow::Result<()> {
    should_run!(filters, Processor::Locations);

    let data: Vec<StageIdData> = Vec::read_file(config.io.output.join(STAGE_ID_DATA))?;
    let strings = Msg::read_file(config.io.output.join(STAGE_STRINGS))?;

    let mut stages: FileObjects<Stage> = FileObjects::default();

    for data in data {
        // We have to maintain a mapping of known locations, since the data files don't seem to
        // have that information (that I can find, at least...). For any entry in the stage data
        // file that we don't know about, skip it with a warning.
        if !STAGE_NAME_MAP.contains_key(data.name.as_str()) {
            continue;
        }

        let mut stage = Stage::from(&data);
        strings.populate(data.get_name_guid(), &mut stage.names);

        stages.add(stage);
    }

    let data: Vec<DarkAreaData> = Vec::read_file(config.io.output.join(DARK_AREA_DATA))?;

    for data in data {
        log::debug!("Processing area count for {}", data.stage_id);

        let Some(stage) = stages.get_mut(data.stage_id) else {
            continue;
        };

        // We determine the zone count by filtering the area numbers down to only the initial
        // sequential values. Some stages seem to include camps whose area is much higher than the
        // expected number of camps, e.g. ST101 (Windward Plains) includes areas 50 and 51, which
        // don't actually exist. My best guess is that those areas are for special story missions or
        // something like that.
        let area_count = data
            .areas
            .into_iter()
            .scan(1, |expected, v| {
                if v.number == *expected {
                    *expected = v.number + 1;
                    Some(v.number)
                } else {
                    None
                }
            })
            .max();

        // Some areas (like the Forgotten Machineworks) are just one big zone, and don't have
        // numbered camps in the dark zones file. If we found nothing while trying to derive
        // a correct zone count, just fall back on 1.
        stage.areas = area_count.unwrap_or(1);
    }

    let data: Vec<GimmickIdData> = Vec::read_file(config.io.output.join(GIMMICK_ID_DATA))?;
    let gimmick_ids: HashMap<_, _> = data.into_iter().map(|v| (v.id, v.name)).collect();

    let data: Vec<GimmickTextData> = Vec::read_file(config.io.output.join(GIMMICK_TEXT_DATA))?;
    let gimmick_text: HashMap<_, _> = data.into_iter().map(|v| (v.id, v)).collect();

    let data: Vec<GimmickData> = Vec::read_file(config.io.output.join(GIMMICK_DATA))?;
    let strings = Msg::read_file(config.io.output.join(GIMMICK_STRINGS))?;

    for data in data {
        if !data.is_tent() {
            continue;
        }

        let name = gimmick_ids
            .get(&data.id)
            .unwrap_or_else(|| panic!("Could not find gimmick with ID {}", data.id));

        let name = name.to_owned() + "_AaaUniqueParam.json";
        let path = config.io.output.join(CAMP_PATH_PREFIX).join(name);
        let camp_data = CampData::read_file(path)?;

        let stage = stages
            .get_mut(camp_data.stage_id)
            .with_context(|| format!("Could not find stage with ID {}", camp_data.stage_id))?;

        let mut camp = Camp::from(camp_data);
        camp.game_id = data.id;

        let text = gimmick_text
            .get(&data.id)
            .unwrap_or_else(|| panic!("Could not find gimmick with ID {}", data.id));

        strings.populate(&text.name_guid, &mut camp.names);

        // For some bizarre reason, some camps seem to have an area number that's outside the range
        // of areas in the stage. For example, "Crimson Rivulet" in the Oilwell Basin is in area
        // 12, but the game files say it's in area 27.
        //
        // Best guess (thank you Phy): the camps like this are in little offshoots on the map, which
        // could be different chunks of the map, separate from the actual zone itself. The game
        // sees it as a different area, but the label that the player sees matches what you'd expect
        // the area number to be.
        //
        // In such cases, the english name always follows the pattern "Area <num>: <name>". So, to
        // determine the real area number, all we need to do is parse `<num>` out of the name. It's
        // a bit hacky, but it's the best I think I can do right now.
        if camp.area > stage.areas {
            let en_name = strings
                .get_lang(&text.name_guid, LanguageCode::English)
                .unwrap_or_else(|| {
                    panic!(
                        "No english name found for fallback for gimmick ID {}",
                        data.id
                    )
                });

            let start = en_name.find(' ').unwrap_or_default() + 1;
            let end = en_name.find(':').unwrap_or(en_name.len());
            let fragment = &en_name[start..end];

            camp.area = fragment.parse()?;
        }

        stage.camps.push(camp);
    }

    for stage in stages.items_mut() {
        stage.camps.sort_by_key(|v| v.area);
    }

    let stages = stages.into_items().sorted_by_game_id();
    stages.write_file(config.merged_path(OUTPUT))?;

    Ok(())
}

pub type StageBitmask = u32;

#[derive(Debug, Serialize, Deserialize)]
pub struct Stage {
    pub game_id: StageId,
    #[serde(serialize_with = "ordered_map")]
    pub names: LanguageMap,
    pub areas: u16,
    pub camps: Vec<Camp>,
    pub bitmask_value: StageBitmask,
}

impl GameId for Stage {
    type Id = StageId;

    fn get_game_id(&self) -> Self::Id {
        self.game_id
    }
}

impl From<&StageIdData> for Stage {
    fn from(value: &StageIdData) -> Self {
        Self {
            game_id: value.id,
            areas: 0,
            bitmask_value: value.bitmask(),
            names: LanguageMap::new(),
            camps: Vec::new(),
        }
    }
}

#[derive(Debug, Deserialize)]
struct StageIdData {
    #[serde(rename = "_FixedID")]
    id: StageId,
    #[serde(rename = "_EnumName")]
    name: String,
    #[serde(rename = "_EnumValue")]
    value: i8,
}

impl StageIdData {
    const STAGE_PLAINS: &str = "ST101";
    const STAGE_FOREST: &str = "ST102";
    const STAGE_BASIN: &str = "ST103";
    const STAGE_CLIFFS: &str = "ST104";
    const STAGE_RUINS: &str = "ST105";
    const STAGE_HOLLOW: &str = "ST401";
    const STAGE_PEAK: &str = "ST402";
    const STAGE_SHRINE: &str = "ST403";
    const STAGE_MACHINEWORKS: &str = "ST405";

    fn bitmask(&self) -> StageBitmask {
        1 << (self.value + 1)
    }

    fn get_name_guid(&self) -> &str {
        // Mappings current as of 2026-11-20
        match self.name.as_ref() {
            Self::STAGE_PLAINS => "53c75773-e1c1-4842-b853-594c064c9dcf",
            Self::STAGE_FOREST => "b05b96d2-3151-447c-911c-9e3d3b9e781c",
            Self::STAGE_BASIN => "53dbc540-c48a-4c3d-bf1a-e7a715db927c",
            Self::STAGE_CLIFFS => "c19b98a4-c220-4891-ac0e-15e21edf67bc",
            Self::STAGE_RUINS => "2d17ecc9-6c48-4544-91ed-a078e05a4075",
            Self::STAGE_HOLLOW => "96c9fa8f-0ac2-4351-a636-363fef236722",
            Self::STAGE_PEAK => "bf7c1e0b-41ef-4a42-bbdb-b8cbb56089fa",
            Self::STAGE_SHRINE => "e1d6d887-5bb9-4246-b08c-eb540a49947f",
            Self::STAGE_MACHINEWORKS => "8c000ff9-6104-47c4-a616-af6a7510b6fd",
            v => {
                panic!("Unrecognized stage identifier {v}; you probably forgot to add a mapping :(")
            }
        }
    }
}

#[derive(Debug, Serialize, Deserialize)]
pub struct Camp {
    game_id: GimmickId,
    #[serde(serialize_with = "ordered_map")]
    names: LanguageMap,
    area: u16,
    floor: u16,
    risk: Risk,
    position: Position,
}

impl From<CampData> for Camp {
    fn from(value: CampData) -> Self {
        Self {
            game_id: 0,
            names: LanguageMap::new(),
            area: value.area,
            floor: value.floor,
            risk: value.risk.into(),
            position: value.tent.position,
        }
    }
}

#[derive(Debug, Deserialize)]
struct CampData {
    #[serde(rename = "_Stage", skip_serializing)]
    stage_id: StageId,
    #[serde(rename = "_AreaNum", deserialize_with = "negative_as_zero")]
    area: u16,
    #[serde(rename = "_FloorNum", deserialize_with = "negative_as_zero")]
    floor: u16,
    #[serde(rename = "_RiskDegree")]
    risk: RiskData,
    #[serde(rename = "_TentPoint")]
    tent: TentData,
}

#[derive(Debug, Deserialize)]
struct TentData {
    #[serde(rename = "_Position")]
    position: Position,
}

#[derive(Debug, Deserialize_repr)]
#[repr(u8)]
enum RiskData {
    Dangerous,
    Insecure,
    Safe,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Risk {
    Dangerous,
    Insecure,
    Safe,
}

impl From<RiskData> for Risk {
    fn from(value: RiskData) -> Self {
        match value {
            RiskData::Dangerous => Self::Dangerous,
            RiskData::Insecure => Self::Insecure,
            RiskData::Safe => Self::Safe,
        }
    }
}

#[derive(Debug, Deserialize, Serialize)]
pub struct Position {
    x: f32,
    y: f32,
    z: f32,
}

#[derive(Debug, Deserialize)]
struct DarkAreaData {
    #[serde(rename = "_Stage")]
    stage_id: StageId,
    #[serde(rename = "_Area")]
    areas: Vec<AreaData>,
}

#[derive(Debug, Deserialize)]
struct AreaData {
    #[serde(rename = "_AreaNum")]
    number: u16,
}

fn negative_as_zero<'de, D>(deserializer: D) -> Result<u16, D::Error>
where
    D: Deserializer<'de>,
{
    let v: i16 = Deserialize::deserialize(deserializer)?;
    Ok(u16::try_from(v).unwrap_or_default())
}

#[derive(Debug, Deserialize)]
struct GimmickData {
    #[serde(rename = "_GimmickId")]
    id: GimmickId,
    #[serde(rename = "_IconType")]
    icon_type: u16,
}

impl GimmickData {
    const ICON_TENT: u16 = 61;

    fn is_tent(&self) -> bool {
        self.icon_type == Self::ICON_TENT
    }
}

#[derive(Debug, Deserialize)]
struct GimmickTextData {
    #[serde(rename = "_GimmickId")]
    id: GimmickId,
    #[serde(rename = "_Name")]
    name_guid: String,
}

#[derive(Debug, Deserialize)]
struct GimmickIdData {
    #[serde(rename = "_FixedID")]
    id: GimmickId,
    #[serde(rename = "_EnumName")]
    name: String,
}
