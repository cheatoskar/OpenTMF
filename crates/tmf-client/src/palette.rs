//! Fixed colour palette per physics surface id. Assumption: the ids follow the order of the
//! game enumeration (0 Concrete, 1 Pavement, 2 Grass, 3 Ice, 4 Metal, 5 Sand, 6 Dirt, 7 Turbo,
//! 8 DirtRoad, 9 Rubber, 10 SlidingRubber, 11 Test, 12 Rock, 13 Water, 14 Wood, 15 Danger,
//! 16 Asphalt ...). Unknown ids become light grey. If it differs, adjust only this table.

pub const SURF_CONCRETE: u8 = 0;
pub const SURF_GRASS: u8 = 2;
pub const SURF_ICE: u8 = 3;
pub const SURF_DIRT: u8 = 6;
pub const SURF_TURBO: u8 = 7;
pub const SURF_ASPHALT: u8 = 16;
