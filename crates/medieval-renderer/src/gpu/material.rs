//! World material IDs: what `fs_main` in `battlefield.wgsl` paints on a world
//! instance. The shader declares the same names and numbers.

macro_rules! materials {
    ($($(#[$attribute:meta])* $name:ident = $id:literal;)*) => {
        $($(#[$attribute])* pub(crate) const $name: f32 = $id;)*

        #[cfg(test)]
        const ALL: &[(&str, f32)] = &[$((stringify!($name), $id)),*];
    };
}

materials! {
    ATTACKER_ZONE_MATERIAL = 3.0;
    DEFENDER_ZONE_MATERIAL = 4.0;
    FOLIAGE_MATERIAL = 5.0;
    WATER_MATERIAL = 6.0;
    FORD_MATERIAL = 7.0;
    WALL_MATERIAL = 8.0;
    CLOSED_GATE_MATERIAL = 9.0;
    /// Siege engine bodies and an opened gate.
    TIMBER_MATERIAL = 10.0;
    /// Siege towers and the catapult arm.
    TOWER_MATERIAL = 11.0;
    NEUTRAL_OBJECTIVE_MATERIAL = 12.0;
    ATTACKER_OBJECTIVE_MATERIAL = 13.0;
    DEFENDER_OBJECTIVE_MATERIAL = 14.0;
    FACING_MATERIAL = 15.0;
    LANDSCAPE_MATERIAL = 16.0;
    /// Tree trunks, ford stakes and banner poles.
    WOOD_MATERIAL = 17.0;
    SHADOW_MATERIAL = 18.0;
    ROAD_MATERIAL = 19.0;
    RAIN_MATERIAL = 20.0;
    ARROW_MATERIAL = 21.0;
    DUST_MATERIAL = 22.0;
    SPARK_MATERIAL = 23.0;
    SMOKE_MATERIAL = 24.0;
    RUBBLE_MATERIAL = 25.0;
    SPLINTER_MATERIAL = 26.0;
    /// IDs from here up are banner flags; the offset is the heraldry code.
    BANNER_MATERIAL_BASE = 32.0;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_shader_declares_the_same_materials() {
        let declared: Vec<_> = super::super::SHADER_SOURCE
            .lines()
            .filter(|line| line.starts_with("const ") && line.contains("_MATERIAL"))
            .map(str::to_owned)
            .collect();
        let expected: Vec<_> = ALL
            .iter()
            .map(|(name, id)| format!("const {name}: f32 = {id:?};"))
            .collect();
        assert_eq!(declared, expected);
    }
}
