//! Background water accounting for fields that share effective state and forcing.

use std::{
    collections::{BTreeMap, BTreeSet},
    error::Error,
    fmt,
};

use super::{RootZone, WaterDay, WaterError};

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FieldRootZone {
    pub field_id: u64,
    /// Fields in this zone receive the same applied water and demand per m².
    pub forcing_zone: u64,
    pub area_m2: u64,
    pub root_zone: RootZone,
}

/// Volumes use 1 mm over 1 m² = 1 L. Storage is above wilting point.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct RegionalWaterBalance {
    pub evaluated_groups: usize,
    pub area_m2: u64,
    pub opening_litres: f64,
    pub infiltrated_litres: f64,
    pub actual_et_litres: f64,
    pub et_shortfall_litres: f64,
    pub drainage_litres: f64,
    pub closing_litres: f64,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RegionalWaterError {
    InvalidFields,
    MissingForcing(u64),
    Model { zone: u64, error: WaterError },
    UnrepresentableVolume,
}

impl fmt::Display for RegionalWaterError {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidFields => out
                .write_str("fields need unique IDs and positive areas with a representable total"),
            Self::MissingForcing(zone) => write!(out, "no water forcing for zone {zone}"),
            Self::Model { zone, error } => write!(out, "water forcing zone {zone}: {error}"),
            Self::UnrepresentableVolume => {
                out.write_str("regional water volume cannot be represented")
            }
        }
    }
}

impl Error for RegionalWaterError {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        match self {
            Self::Model { error, .. } => Some(error),
            _ => None,
        }
    }
}

#[derive(Debug)]
struct Group {
    forcing_zone: u64,
    root_zone: RootZone,
    area_m2: u64,
    /// Retain real field identity and area even while sharing the water state.
    members: Vec<(u64, u64)>,
}

#[derive(Debug)]
pub struct RegionalRootZones {
    area_m2: u64,
    groups: Vec<Group>,
}

impl RegionalRootZones {
    /// Group identical effective root zones at a day boundary. A positive area
    /// is required per field. The total must fit exactly in an f64 area factor.
    /// Distinct opening depletion is retained, even for the same forcing zone.
    pub fn from_fields(
        fields: impl IntoIterator<Item = FieldRootZone>,
    ) -> Result<Self, RegionalWaterError> {
        let mut group_by_state = BTreeMap::new();
        let mut field_ids = BTreeSet::new();
        let mut area_m2 = 0u64;
        for field in fields {
            if field.area_m2 == 0 || !field_ids.insert(field.field_id) {
                return Err(RegionalWaterError::InvalidFields);
            }
            area_m2 = area_m2
                .checked_add(field.area_m2)
                .filter(|&total| total <= 1 << f64::MANTISSA_DIGITS)
                .ok_or(RegionalWaterError::InvalidFields)?;
            let root = field.root_zone;
            let key = (
                field.forcing_zone,
                root.capacity_mm.to_bits(),
                root.readily_available_mm.to_bits(),
                root.depletion_mm.to_bits(),
            );
            let group = group_by_state.entry(key).or_insert_with(|| Group {
                forcing_zone: field.forcing_zone,
                root_zone: root,
                area_m2: 0,
                members: Vec::new(),
            });
            group.area_m2 += field.area_m2;
            group.members.push((field.field_id, field.area_m2));
        }
        Ok(Self {
            area_m2,
            groups: group_by_state.into_values().collect(),
        })
    }

    /// Advance once per compatible group. Validate every group and regional
    /// total before applying any update. The caller budgets actual irrigation
    /// and holds the physical clock. Regroup at a boundary to change forcing zones.
    pub fn advance(
        &mut self,
        forcing: &BTreeMap<u64, WaterDay>,
    ) -> Result<RegionalWaterBalance, RegionalWaterError> {
        let mut balance = RegionalWaterBalance {
            evaluated_groups: self.groups.len(),
            area_m2: self.area_m2,
            ..RegionalWaterBalance::default()
        };
        let mut next = Vec::with_capacity(self.groups.len());
        for group in &self.groups {
            let zone = group.forcing_zone;
            let &day = forcing
                .get(&zone)
                .ok_or(RegionalWaterError::MissingForcing(zone))?;
            let area = group.area_m2 as f64;
            let mut root = group.root_zone;
            balance.opening_litres += root.available_water_mm() * area;
            let daily = root
                .advance(day)
                .map_err(|error| RegionalWaterError::Model { zone, error })?;
            balance.infiltrated_litres += day.inputs().infiltrated_mm() * area;
            balance.actual_et_litres += daily.actual_crop_et_mm * area;
            balance.et_shortfall_litres += daily.crop_et_shortfall_mm * area;
            balance.drainage_litres += daily.deep_drainage_mm * area;
            balance.closing_litres += root.available_water_mm() * area;
            next.push(root);
        }
        if ![
            balance.opening_litres,
            balance.infiltrated_litres,
            balance.actual_et_litres,
            balance.et_shortfall_litres,
            balance.drainage_litres,
            balance.closing_litres,
        ]
        .into_iter()
        .all(f64::is_finite)
        {
            return Err(RegionalWaterError::UnrepresentableVolume);
        }
        for (group, root) in self.groups.iter_mut().zip(next) {
            group.root_zone = root;
        }
        Ok(balance)
    }

    /// Recover original fields in ID order with their current effective states.
    pub fn into_fields(self) -> Vec<FieldRootZone> {
        let mut fields = Vec::new();
        for group in self.groups {
            fields.extend(
                group
                    .members
                    .into_iter()
                    .map(|(field_id, area_m2)| FieldRootZone {
                        field_id,
                        forcing_zone: group.forcing_zone,
                        area_m2,
                        root_zone: group.root_zone,
                    }),
            );
        }
        fields.sort_unstable_by_key(|field| field.field_id);
        fields
    }
}
